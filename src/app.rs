//! App state and the flows that change it: connecting, Quick Connect, browsing, playing
//! (local copy first), downloading, and falling back to offline mode.
//!
//! Network work runs off the UI thread and lands back through `AppHandle::update`.

use crate::artwork::{Art, Artwork};
use crate::chapters::{self, Chapter, SegmentAction};
use crate::downloads::{self, Job};
use crate::folders::{Folder, Folders};
use crate::jellyfin::audio::{self, AudioTrack};
use crate::jellyfin::browse::{FilterOptions, Library, Sort, View};
use crate::jellyfin::{
    ApiError, BaseItem, Client, ItemsResult, Markers, MediaSegment, MediaSourceInfo, Quality,
    SegmentKind, StreamChoice, Tracks, normalize_server_url,
};
use crate::nav::Nav;
use crate::player::{MediaPlayer, Source, Speed, Status};
use crate::queue;
use crate::store::{
    self, DownloadIndex, DownloadKey, DownloadRecord, HomeLibraries, Paths, PendingDownload,
    Session, Settings, Store,
};
use crate::subtitles::{self, Cues, Preference};
use crate::sync;
use crate::updater::{Phase, Updater};
use crate::updates::{self, Track};
use crate::util::best_effort;
use rune::{AppHandle, FileDialogOptions, ImageCache, TextEdit, Tx, Waker};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

pub const PAGE_SIZE: usize = 200;
/// A random listing's pages are asked for by id, which go in the URL: fewer keep it short.
const RANDOM_PAGE_SIZE: usize = 100;
const SEARCH_LIMIT: usize = 100;
/// How many titles "More like this" shows.
const SIMILAR_LIMIT: usize = 12;
/// How many titles "Continue watching" shows.
pub const RESUME_LIMIT: usize = 16;
const QUICK_CONNECT_OFF: &str = "Quick Connect is turned off on this server. \
    An administrator can enable it in Dashboard → General.";
const PROGRESS_REPORT_SECS: f64 = 10.0;

/// How long quitting waits for the server to hear where playback stopped. Under the five seconds
/// Windows gives an app when the session ends.
pub const QUIT_WAIT: Duration = Duration::from_secs(3);
/// How long quitting takes before the window says why, so a quick quit doesn't flash a message.
const QUIT_NOTICE: Duration = Duration::from_millis(300);

/// Whether the app is quitting, which its window shows while the server is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quitting {
    No,
    Since(Instant),
    /// Past [`QUIT_NOTICE`]: the window says what it's waiting for.
    Slow,
}

/// Something to tell the server about playback, off the UI thread.
type Report = Box<dyn FnOnce() + Send>;

/// Sends playback's starts, progress and stops one at a time, in the order they happened: one
/// overtaking another could leave the server showing something as playing after its stop.
struct Reports {
    queue: Sender<Report>,
    /// How many aren't through yet, the one being sent among them.
    waiting: Arc<AtomicUsize>,
}

impl Reports {
    fn new() -> Self {
        let (queue, reports) = channel::<Report>();
        let waiting = Arc::<AtomicUsize>::default();
        let left = Arc::clone(&waiting);
        spawn("reports", move || {
            for report in reports {
                report();
                left.fetch_sub(1, Ordering::SeqCst);
            }
        });
        Self { queue, waiting }
    }

    fn push(&self, report: Report) {
        self.waiting.fetch_add(1, Ordering::SeqCst);
        if self.queue.send(report).is_err() {
            self.waiting.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// Like [`push`](Self::push), but dropped if another report follows it before its turn.
    fn push_passing(&self, report: impl FnOnce() + Send + 'static) {
        let waiting = Arc::clone(&self.waiting);
        self.push(Box::new(move || {
            if waiting.load(Ordering::SeqCst) == 1 {
                report();
            }
        }));
    }

    fn all_sent(&self) -> bool {
        self.waiting.load(Ordering::SeqCst) == 0
    }
}

/// Shown when the player can't change the speed of what it plays.
const SPEED_REFUSED: &str = "This stream can't change speed.";
/// How long the player's controls stay up with nothing happening, while playing.
pub const CONTROLS_IDLE: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Connection {
    /// No session yet, or reading the stored token.
    Checking,
    Online,
    /// The server can't be reached; downloads still play.
    Offline(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Loadable<T> {
    Loading,
    Ready(T),
    Failed(String),
}

/// Which menu is open.
#[derive(Clone, Debug, PartialEq)]
pub enum Menu {
    StreamQuality,
    DownloadQuality,
    /// The player's options: its audio track, subtitles, speed and streaming quality.
    Player,
    /// The audio track a download keeps.
    DownloadAudio,
    /// The header's server switcher.
    Servers,
    /// A library card's context menu on Home.
    Library {
        id: String,
        point: rune::PointerPress,
    },
    /// The context menu of one of Home's movie, episode or song cards.
    Card {
        /// The card's key, which gets focus back.
        card: String,
        item: Box<BaseItem>,
        /// Whether it's a "Continue watching" card.
        resume: bool,
        point: rune::PointerPress,
    },
    /// The player's chapters.
    Chapters,
    /// How a library is sorted.
    Sort,
    /// What a library is narrowed to.
    Filter,
}

/// The list open beside a library's filter menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterSection {
    Status,
    Genres,
    Years,
    Ratings,
}

/// The list open beside the player's options menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerSection {
    Audio,
    Subtitles,
    Speed,
    Quality,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Page {
    Home,
    Folder(BaseItem),
    Detail(BaseItem),
    Downloads,
    Settings,
    Search,
}

/// The last search run, and what it found.
pub struct Search {
    pub term: String,
    /// Whether it looked only through the downloads (the server couldn't be reached).
    pub offline: bool,
    pub results: Loadable<Vec<BaseItem>>,
}

pub enum SignIn {
    /// Typing the server address.
    Server {
        checking: bool,
        error: Option<String>,
    },
    /// Showing the Quick Connect code while waiting for approval on another device.
    Code {
        server_name: String,
        code: String,
        cancel: Arc<AtomicBool>,
        error: Option<String>,
    },
}

/// The audio tracks of what's playing, and which one plays.
#[derive(Clone, Debug, Default)]
pub struct Audio {
    pub tracks: Vec<AudioTrack>,
    /// The stream index of the track playing, when known.
    pub current: Option<i32>,
    /// Whether what plays holds every track (the file, or a direct stream of it), so a player
    /// that switches within a file can change track without asking the server again.
    pub in_file: bool,
    /// The track last picked while a restart with it is still opening.
    pub requested: Option<i32>,
}

impl Audio {
    /// Whether there's another track to switch to: the server can always send a stream with
    /// it, but a downloaded file only has what it holds.
    pub const fn switchable(&self, local: bool) -> bool {
        self.tracks.len() > 1 && (!local || self.in_file)
    }

    /// The track playing, or the one a restart still opening will play.
    pub fn wanted(&self) -> Option<i32> {
        self.requested.or(self.current)
    }
}

/// Which subtitle track a stream that's opening starts with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SubtitlePick {
    /// The one the saved preference picks.
    Preferred,
    /// This one (`None`: off), as when the stream restarts at another quality.
    Exactly(Option<i32>),
}

/// The subtitles of what's playing.
#[derive(Default)]
pub struct Subtitles {
    /// The tracks on offer (for a download, the ones it saved).
    pub tracks: Vec<subtitles::Track>,
    /// The track chosen, by index; `None` when off.
    pub chosen: Option<i32>,
    /// The bitmap track the server burns into this stream, if any.
    pub burned_in: Option<i32>,
    /// The track last picked: `chosen`, or the one a restart still opening will show.
    pub requested: Option<i32>,
    /// Font attachments available for the source, including saved copies offline.
    fonts: Vec<i32>,
    cues: Option<Cues>,
    pub ass: Option<subtitles::Ass>,
    /// The text on screen now.
    pub line: Option<String>,
}

impl Subtitles {
    fn track(&self, index: Option<i32>) -> Option<&subtitles::Track> {
        index.and_then(|i| self.tracks.iter().find(|t| t.index == i))
    }
}

/// A direct stream is paused while its replacement is requested. Play/pause during
/// this wait changes how playback should resume, without restarting the old audio.
#[derive(Clone, Copy, Debug)]
pub struct SeekRetry {
    pub target: f64,
    pub resume: bool,
}

pub struct NowPlaying {
    pub item: BaseItem,
    pub player: MediaPlayer,
    pub audio: Audio,
    /// Set when streaming (or when a local copy is reported to the server).
    pub choice: Option<StreamChoice>,
    pub local: bool,
    pub scrub: Option<f64>,
    /// Latest destination while Jellyfin prepares a seekable replacement for a direct stream.
    pub retry_seek: Option<SeekRetry>,
    /// How long the old picture has been held across a seek and any stream switch.
    seek_started: Option<Instant>,
    pub seek_loading: bool,
    /// The speed last asked for, until playback runs: the player may yet refuse it (with
    /// `GStreamer`, a stream the server can't seek in), so it's kept for later items only once it
    /// plays at it (see [`settle`]).
    pub asked_speed: Option<Speed>,
    /// None while a replacement stream has yet to report its first confirmed position.
    last_report: Option<f64>,
    pub last_time: f64,
    pub last_status: Option<Status>,
    /// Whether the title band and controls show over the video. They fade out after
    /// [`CONTROLS_IDLE`] without the pointer moving or a key, while playing.
    pub controls: bool,
    /// When the pointer last moved over the player or a key was pressed.
    pub active_at: Instant,
    pub subtitles: Subtitles,
    /// Its intros, credits and the like (its chapters are in `item`).
    pub segments: Vec<MediaSegment>,
    /// The segments (by index) skipped by themselves already, which aren't skipped again.
    pub auto_skipped: Vec<usize>,
    /// The segment the skip button was for at the last poll, to redraw as it comes and goes.
    pub last_segment: Option<usize>,
    /// The series' episodes or the album's tracks in order, once the server has sent them.
    /// Until then (or with no server), the downloads say what comes next.
    pub sequence: Loadable<Vec<BaseItem>>,
    pub onward: Onward,
}

impl NowPlaying {
    /// The clock may run before the first picture after a seek. When paused,
    /// that picture alone must dismiss the indicator, without a clock change.
    fn poll_seek(&mut self, status: &Status, tx: &mut Tx) -> bool {
        const DELAY: Duration = Duration::from_millis(250);
        let waiting = self.retry_seek.is_some()
            || (self.player.waiting_for_frame()
                && !matches!(status, Status::Failed(_) | Status::Ended));
        if waiting && self.player.frame_id().is_some() {
            self.seek_started.get_or_insert_with(Instant::now);
        } else {
            self.seek_started = None;
        }
        // A second drag hides the badge, but the picture and its caption are still held.
        let visible = self.scrub.is_none()
            && self.seek_started.is_some_and(|since| {
                let left = DELAY.saturating_sub(since.elapsed());
                if !left.is_zero() {
                    tx.wake_after(left);
                }
                left.is_zero()
            });
        let changed = self.seek_loading != visible;
        self.seek_loading = visible;
        changed
    }

    /// The position shown on the timeline, including a seek still waiting for the server.
    pub fn timeline_position(&self) -> f64 {
        self.scrub
            .or_else(|| self.retry_seek.map(|seek| seek.target))
            .unwrap_or_else(|| self.player.time())
    }

    /// The item's chapters, in order, as far as its length.
    pub fn chapters(&self) -> Vec<Chapter> {
        let duration = self
            .player
            .duration()
            .or_else(|| self.item.runtime_seconds());
        chapters::chapters(&self.item.chapters, duration)
    }
}

/// Where the playing item stands on moving on to the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Onward {
    /// The "Up next" card shows near the end, and autoplay moves on.
    Pending,
    /// The card was cancelled: this plays to its end and stops there.
    Cancelled,
    /// Another item is starting in its place. `finished` when it was left at the credits,
    /// which counts as watching to the end; `resume` when it was playing, to play on if the
    /// other can't start.
    Leaving { finished: bool, resume: bool },
}

/// The marks (watched or not) being sent to a server for one item. Each is sent from a thread of
/// its own, so a quick change of mind could reach the server before what it corrects.
#[derive(Debug, Default)]
struct Marks {
    latest: AtomicU64,
    sending: Mutex<()>,
}

impl Marks {
    /// The turn of a new mark, which any before it give way to.
    fn next(&self) -> u64 {
        self.latest.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Sends the mark whose `turn` it is once none is on its way; `None` if a later one has been
    /// made, which is then the one to send.
    fn send<T>(&self, turn: u64, send: impl FnOnce() -> T) -> Option<T> {
        let _sending = self.sending.lock().unwrap_or_else(PoisonError::into_inner);
        (self.latest.load(Ordering::SeqCst) == turn).then(send)
    }
}

/// An outstanding episode lookup. A season can be cancelled while its series is loading.
pub struct EpisodeListing {
    request: Arc<()>,
    series_id: Option<String>,
    excluded: Vec<BaseItem>,
    refreshed_seasons: usize,
    cancelled_ids: HashSet<String>,
}

pub struct App {
    pub paths: Paths,
    /// The database every record is written through to.
    pub store: Store,
    pub device_id: String,
    pub handle: AppHandle<Self>,
    pub images: Option<ImageCache>,
    pub waker: Option<Waker>,
    pub artwork: Artwork,
    pub art_rev: u64,

    /// The account in use.
    pub session: Option<Session>,
    /// Every signed-in account, the most recently used first (the one in use among them).
    pub sessions: Vec<Session>,
    /// Every server known here by id, signed in or not, to say where a download came from.
    pub server_names: BTreeMap<String, String>,
    /// Signing in to another server while signed in to one: the sign-in screen shows, with a
    /// way back.
    pub adding_server: bool,
    /// Counts the times the account in use changed: work started for an earlier one checks it
    /// and drops its answer. Shared with threads, which check it before writing to a server.
    pub session_gen: Arc<AtomicU64>,
    /// Counts sign-in attempts, so a cancelled one's late answer is dropped.
    sign_in_attempt: u64,
    /// Servers whose credential is being changed: a sign-out removing its token, or a sign-in
    /// between asking for a code and saving the account. Another sign-in to one waits until
    /// that's done, so the two can't overwrite or delete each other's token.
    busy_servers: BTreeSet<String>,
    /// Why the downloads couldn't be read from the database, when they couldn't. Nothing is
    /// known then about which half-written files are wanted, so none is tidied away.
    downloads_error: Option<String>,
    pub client: Option<Client>,
    pub connection: Connection,

    pub server_input: TextEdit,
    pub search_input: TextEdit,
    pub search: Option<Search>,
    pub sign_in: SignIn,

    pub nav: Nav,
    pub libraries: Loadable<Vec<BaseItem>>,
    /// The current account's selection, if it has customised Home.
    pub home_libraries: Option<HomeLibraries>,
    /// What's started and not finished on the server in use, for Home's "Continue watching".
    /// Offline, Home takes it from the downloads instead (see [`App::continue_watching`]).
    pub resume: Loadable<Vec<BaseItem>>,
    /// How many "Continue watching" lists have been asked for: only the latest one's answer is
    /// kept, so a slow answer from before a watch syncs can't bring back what it changed.
    resume_asked: u64,
    /// Items marked watched or not from here, so that the last mark made is the one that stays.
    marks: HashMap<DownloadKey, Arc<Marks>>,
    pub folders: Folders,
    /// How each library of the server in use is sorted and filtered, by id, as read from or
    /// saved to the database.
    pub views: HashMap<String, View>,
    /// The genres, years and ratings each library can be filtered by, by id.
    pub filter_options: HashMap<String, Loadable<FilterOptions>>,
    /// Libraries whose filter lists are being asked for again, while the old ones show.
    refreshing_filters: HashSet<String>,
    /// Which of a library's filters shows its list, while the filter menu is open.
    pub filter_section: Option<FilterSection>,
    pub details: HashMap<String, BaseItem>,
    /// Items whose details are being fetched, so their pages show placeholders meanwhile.
    pub details_loading: HashSet<String>,
    /// "More like this" for an item's page, by item id.
    pub similar: HashMap<String, Loadable<Vec<BaseItem>>>,
    /// The minute (since the Unix epoch) of the "Ends at" time last drawn.
    clock_minute: i64,

    pub downloads: DownloadIndex,
    /// Downloads running (or failed and waiting for a retry). One keeps going when another
    /// server is switched to.
    pub jobs: BTreeMap<DownloadKey, Job>,
    // Keep the initiating client even if the user switches servers.
    download_clients: HashMap<String, Arc<Client>>,
    download_workers: usize,
    pub loading_episodes: HashMap<DownloadKey, EpisodeListing>,
    /// Cancelled downloads whose thread hasn't stopped yet (it may be waiting on the server).
    /// The same item can't start again until it has, as both would write one file.
    pub stopping: BTreeMap<DownloadKey, (Arc<AtomicBool>, PathBuf)>,

    pub playing: Option<NowPlaying>,
    reports: Reports,
    pub quitting: Quitting,
    /// A starting stream, so a second click doesn't open two.
    pub opening: Option<String>,
    /// How many streams have started opening: one that lands plays only if it's the latest, so a
    /// restart for a later subtitle pick wins over an earlier one for the same item.
    pub opened: u64,
    pub toast: Option<String>,
    /// The server whose sign-out is waiting to be confirmed.
    pub confirm_sign_out: Option<String>,
    /// Signed out but looking at downloads.
    pub browse_offline: bool,
    pub scrub_width: f32,
    /// Playback volume, 0 to 1, kept from one item to the next.
    pub volume: f32,
    pub updater: Updater,
    /// The menu open over the page or player.
    pub menu: Option<Menu>,
    /// Audio tracks picked beside a Download button, by item id, before it's pressed.
    pub download_audio: HashMap<String, i32>,
    /// Which of the player's options shows its list, while the options menu is open.
    pub player_section: Option<PlayerSection>,
    pub settings: Settings,
    pub toast_since: Option<f64>,
    /// The folder existing downloads are moving to, while they move.
    pub moving_downloads: Option<PathBuf>,
    /// Whether the display is being kept awake (while something plays).
    pub keep_awake: bool,
    /// Whether the window was full screen at the last view, for key handlers (`Tx` can't read
    /// it): Escape leaves full screen before it closes the player.
    pub full_screen: Cell<bool>,
    /// What Home's "Continue watching" last drew (see `ui::continue_watching`), to tell when it
    /// changed and moved the rows below it.
    pub home_row: RefCell<String>,
}

impl App {
    pub fn new(paths: Paths, handle: AppHandle<Self>) -> Self {
        let mut toast = None;
        let (store, persistent) = match Store::open(&paths) {
            Ok(store) => (store, true),
            Err(e) => {
                eprintln!("jellocal: couldn't open the database: {e}");
                toast = Some(format!(
                    "Couldn't open Jellocal's database ({e}). Nothing will be kept after quitting."
                ));
                (Store::in_memory(), false)
            }
        };
        let device_id = store
            .device_id()
            .unwrap_or_else(|_| uuid::Uuid::new_v4().to_string());
        let sessions = store.sessions().unwrap_or_else(|e| {
            eprintln!("jellocal: couldn't read the saved sign-ins: {e}");
            Vec::new()
        });
        let active = store.active_server().ok().flatten();
        // Signed in somewhere with none marked in use: the most recently used one.
        let session = sessions
            .iter()
            .find(|s| Some(&s.server_id) == active.as_ref())
            .or_else(|| sessions.first())
            .cloned();
        let (downloads, downloads_error) = match store.downloads(&paths) {
            Ok(downloads) if persistent => (downloads, None),
            Ok(downloads) => (
                downloads,
                Some("the database couldn't be opened".to_owned()),
            ),
            Err(e) => {
                eprintln!("jellocal: couldn't read the downloads: {e}");
                (DownloadIndex::default(), Some(e.to_string()))
            }
        };
        // Waiting transfers remain visible and cancellable before a server connects.
        let jobs = downloads
            .pending
            .iter()
            .filter(|(key, _)| downloads.get(key).is_none())
            .map(|(key, p)| (key.clone(), Job::new(p.item.clone(), p.quality)))
            .collect();
        let server_names = store.server_names().unwrap_or_default();
        let settings = store.settings();
        let server_input = TextEdit::new(session.as_ref().map_or_default(|s| s.server_url.clone()));
        Self {
            device_id,
            sessions,
            server_names,
            adding_server: false,
            session_gen: Arc::new(AtomicU64::new(0)),
            sign_in_attempt: 0,
            busy_servers: BTreeSet::new(),
            downloads_error,
            handle,
            images: None,
            waker: None,
            artwork: Artwork::default(),
            art_rev: 0,
            client: None,
            connection: Connection::Checking,
            server_input,
            search_input: TextEdit::default(),
            search: None,
            sign_in: SignIn::Server {
                checking: false,
                error: None,
            },
            nav: Nav::new(Page::Home),
            libraries: Loadable::Loading,
            home_libraries: session.as_ref().and_then(|s| store.home_libraries(s)),
            resume: Loadable::Loading,
            resume_asked: 0,
            marks: HashMap::new(),
            folders: Folders::default(),
            views: HashMap::new(),
            filter_options: HashMap::new(),
            refreshing_filters: HashSet::new(),
            filter_section: None,
            details: HashMap::new(),
            details_loading: HashSet::new(),
            similar: HashMap::new(),
            clock_minute: 0,
            downloads,
            jobs,
            download_clients: HashMap::new(),
            download_workers: 0,
            loading_episodes: HashMap::new(),
            stopping: BTreeMap::new(),
            playing: None,
            opening: None,
            opened: 0,
            toast,
            confirm_sign_out: None,
            browse_offline: false,
            scrub_width: 1.0,
            volume: 1.0,
            updater: Updater::new(),
            menu: None,
            download_audio: HashMap::new(),
            player_section: None,
            full_screen: Cell::new(false),
            home_row: RefCell::default(),
            settings,
            toast_since: None,
            keep_awake: false,
            reports: Reports::new(),
            quitting: Quitting::No,
            moving_downloads: None,
            session,
            store,
            paths,
        }
    }

    /// Which account-in-use this is (see `session_gen`).
    pub fn generation(&self) -> u64 {
        self.session_gen.load(Ordering::Relaxed)
    }

    /// Saves the settings as they are now.
    pub fn save_settings(&self) {
        best_effort("saving settings", self.store.save_settings(&self.settings));
    }

    /// The server in use's id; empty when signed out.
    pub fn active_server_id(&self) -> &str {
        self.session.as_ref().map_or("", |s| s.server_id.as_str())
    }

    /// Whether `item` is on the server in use (or doesn't say, so is taken to be).
    pub fn is_active_server(&self, item: &BaseItem) -> bool {
        item.server_id.is_empty() || item.server_id == self.active_server_id()
    }

    /// What `item` is downloaded as: its own server's copy, the server in use's when it doesn't
    /// say.
    pub fn key_of(&self, item: &BaseItem) -> DownloadKey {
        let server = if item.server_id.is_empty() {
            self.active_server_id()
        } else {
            &item.server_id
        };
        DownloadKey::new(server, &item.id)
    }

    /// `item`'s download, if it has one.
    pub fn download_of(&self, item: &BaseItem) -> Option<&DownloadRecord> {
        self.downloads.get(&self.key_of(item))
    }

    /// The server in use's client, when it can be reached and `item` is on it: another server's
    /// download plays as if offline.
    fn client_for(&self, item: &BaseItem) -> Option<Client> {
        self.client
            .clone()
            .filter(|_| self.is_online() && self.is_active_server(item))
    }

    /// Writes the download under `key` through to the database, as it is in memory.
    fn save_download(&self, key: &DownloadKey) {
        if let Some(rec) = self.downloads.get(key) {
            best_effort("saving a download", self.store.put_download(rec));
        }
    }

    /// Why `item` can't play now: its download isn't there (or there isn't one), and it can't
    /// stream, its server being unreachable, not the one in use, or signed out of.
    pub fn unavailable_reason(&self, item: &BaseItem) -> String {
        let copy = match self.download_of(item) {
            Some(rec) if rec.unavailable(&self.paths) => "Its download's drive isn't connected",
            Some(_) => "Its downloaded file is missing",
            None => "Not downloaded",
        };
        if self.is_active_server(item) {
            return format!("{copy}, and the server can't be reached.");
        }
        let server = self.server_name(&item.server_id);
        if self.sessions.iter().any(|x| x.server_id == item.server_id) {
            format!("{copy}. Switch to {server} to stream it.")
        } else {
            format!("{copy}. Sign in to {server} again to stream it.")
        }
    }

    /// Whether what's playing is another server's download, played as if offline (it reports
    /// to no server): it carries on through an account change the user didn't make, an expired
    /// sign-in, while anything else was the account in use's, and stops.
    fn playing_unrelated(&self) -> bool {
        self.playing
            .as_ref()
            .is_some_and(|np| np.local && np.choice.is_none())
    }

    /// The name of the server with `id`, for labels.
    pub fn server_name(&self, id: &str) -> &str {
        self.server_names
            .get(id)
            .map_or("another server", String::as_str)
    }

    pub fn page(&self) -> &Page {
        self.nav.page()
    }

    pub fn is_online(&self) -> bool {
        self.connection == Connection::Online
            && self.client.as_ref().is_some_and(|c| c.token.is_some())
    }

    pub fn setup(&mut self, waker: Waker) {
        // A decoded image re-runs the view (not only repaints), so a poster's loading pulse
        // gives way to the picture as soon as it's there.
        let handle = self.handle.clone();
        self.images = Some(ImageCache::new(Arc::new(move || {
            // Animated: a commit from background work lands at once otherwise, and the poster
            // would pop in instead of fading.
            handle.update_if(|_, tx| {
                tx.animated();
                true
            });
        })));
        self.waker = Some(waker);
    }

    /// The update track in use: the one picked in Settings, or the build's own.
    pub fn update_track(&self) -> Track {
        self.settings
            .update_channel
            .unwrap_or_else(crate::updater::default_track)
    }

    /// Checks for a new release after `delay`, then again every few hours.
    pub fn schedule_update_check(&self, delay: Duration) {
        if !Updater::enabled() {
            return;
        }
        let handle = self.handle.clone();
        let spawned = rune::task::spawn_after("update-check", delay, move || {
            handle.update(|s, _| {
                s.check_for_updates(false);
                s.schedule_update_check(updates::CHECK_EVERY);
            });
        });
        best_effort("scheduling an update check", spawned);
    }

    /// Asks GitHub for a newer release on the chosen track. `manual` when the user asked, which
    /// shows the result even when there's nothing new.
    pub fn check_for_updates(&mut self, manual: bool) {
        if !Updater::enabled() || !self.updater.can_check() {
            return;
        }
        let quiet_since = self.updater.phase.clone();
        self.updater.phase = Phase::Checking { manual };
        let handle = self.handle.clone();
        let track = self.update_track();
        spawn("update-check", move || {
            let result = updates::check(updates::current(), track).map_err(|e| e.to_string());
            handle.update(move |s, _| {
                // A check for a track the user has since left says nothing now.
                if track != s.update_track() {
                    return;
                }
                if let Err(e) = &result {
                    eprintln!("jellocal: update check failed: {e}");
                    if !manual && s.updater.available.is_none() {
                        // A background check that failed leaves things as they were.
                        s.updater.phase = quiet_since;
                        return;
                    }
                }
                s.updater.checked(result);
            });
        });
    }

    /// Switches the update track, saves it, and checks the new track straight away.
    pub fn set_update_track(&mut self, track: Track) {
        if track == self.update_track() {
            return;
        }
        self.settings.update_channel = Some(track);
        self.save_settings();
        if self.updater.can_check() {
            self.updater.available = None;
            self.updater.phase = Phase::Idle;
            self.check_for_updates(true);
        }
    }

    /// Sets the quality remote streams play at, and replays the stream on screen at it from
    /// where it is now. A local copy keeps playing as it is.
    pub fn set_stream_quality(&mut self, quality: Quality) {
        self.menu = None;
        if quality == self.settings.stream_quality {
            return;
        }
        self.settings.stream_quality = quality;
        self.save_settings();
        if self.playing.as_ref().is_some_and(|np| !np.local) {
            self.restart_stream();
        }
    }

    /// Streams what's playing afresh from where it is, with the current quality and the tracks
    /// last picked. A restart still opening is replaced, keeping its picks.
    fn restart_stream(&mut self) {
        let Some(np) = self.playing.as_mut() else {
            return;
        };
        // Jellyfin may have answered while the replacement still waits for its first frame.
        // Keep this settings change in the same seek, including a pause during preroll.
        if np.retry_seek.is_none() && np.last_report.is_none() && np.player.waiting_for_frame() {
            np.retry_seek = Some(SeekRetry {
                target: np.player.time(),
                resume: np.player.pause_for_seek(),
            });
        }
        if let Some(seek) = np.retry_seek {
            // Replace the outstanding request with the new tracks or quality,
            // keeping both the latest destination and the play/pause intent.
            self.opening = None;
            self.retry_seek(seek.target);
            return;
        }
        let at = np.player.time();
        let (item, speed) = (np.item.clone(), np.player.speed());
        let tracks = (
            np.audio.wanted(),
            SubtitlePick::Exactly(np.subtitles.requested),
        );
        np.player.pause();
        self.opening = None;
        self.open_stream(item, Some(at), speed, tracks);
    }

    /// Sets the quality new downloads are made at.
    pub fn set_download_quality(&mut self, quality: Quality) {
        self.menu = None;
        self.settings.download_quality = quality;
        self.save_settings();
    }

    pub fn set_download_limit(&mut self, limit: usize) {
        self.settings.download_limit = limit.clamp(1, Settings::MAX_DOWNLOADS);
        self.save_settings();
        // Fill new slots immediately. Lowering the limit lets active transfers finish.
        self.run_downloads();
    }

    /// Opens `menu`, or closes it when it's the one open.
    pub fn toggle_menu(&mut self, menu: Menu) {
        // The options menu opens with every list closed.
        self.player_section = None;
        self.filter_section = None;
        self.menu = if self.menu.as_ref() == Some(&menu) {
            None
        } else {
            Some(menu)
        };
    }

    /// Remembers `language` as the one to play and download first, from now on.
    fn prefer_audio_language(&mut self, language: Option<String>) {
        if language.is_some() && language != self.settings.audio_language {
            self.settings.audio_language = language;
            self.save_settings();
        }
    }

    /// Plays the audio track at stream index `index` from where playback is now: switched within
    /// the file where the player can, else streamed afresh with that track. Its language becomes
    /// the preferred one.
    pub fn set_audio(&mut self, index: i32) {
        self.menu = None;
        let Some(np) = self.playing.as_mut() else {
            return;
        };
        let Some(nth) = np.audio.tracks.iter().position(|t| t.index == index) else {
            return;
        };
        let language = np.audio.tracks[nth].language.clone();
        if np.audio.wanted() == Some(index) || !np.audio.switchable(np.local) {
            // Picking the track already playing still says which language is wanted.
            self.prefer_audio_language(language);
            return;
        }
        // A stream still opening (for another pick) is replaced by one with this track too.
        let restarting = self.opening.as_deref() == Some(np.item.id.as_str());
        if np.audio.in_file && !restarting {
            np.player.select_audio(nth);
            np.audio.current = Some(index);
            if let Some(choice) = np.choice.as_mut() {
                choice.audio = Some(index);
            }
        } else {
            np.audio.requested = Some(index);
            self.restart_stream();
        }
        self.prefer_audio_language(language);
    }

    /// The audio track a download of `item` keeps: the one picked beside its Download button,
    /// else the preferred language's, else the server's default. `None` when its tracks aren't
    /// known (its details haven't loaded).
    pub fn download_audio(&self, item: &BaseItem) -> Option<i32> {
        let source = item.media_sources.first()?;
        self.download_audio
            .get(&item.id)
            .copied()
            .filter(|i| source.audio_streams().iter().any(|s| s.index == *i))
            .or_else(|| audio::pick(source, self.settings.audio_language.as_deref()))
    }

    /// Picks the audio track a download of `item` keeps; its language becomes the preferred one.
    pub fn set_download_audio(&mut self, item: &BaseItem, index: i32) {
        self.menu = None;
        let language = item
            .media_sources
            .first()
            .map(audio::tracks)
            .and_then(|tracks| tracks.into_iter().find(|t| t.index == index))
            .and_then(|t| t.language);
        self.download_audio.insert(item.id.clone(), index);
        self.prefer_audio_language(language);
    }

    /// Shows subtitle track `pick` (`None`: none) and remembers its language for later items. A
    /// bitmap track shows only burned into the video, so a stream restarts, from where it is,
    /// to take one on or off; a text track just loads.
    pub fn choose_subtitle(&mut self, pick: Option<i32>) {
        self.menu = None;
        let Some(np) = self.playing.as_mut() else {
            return;
        };
        let track = np.subtitles.track(pick).cloned();
        if pick.is_some() && track.is_none() {
            return;
        }
        // Remembered even when it's what's showing already (picked for this item by the server).
        if let Some(preference) = Preference::after_picking(track.as_ref()) {
            self.settings.subtitles = preference;
            best_effort("saving settings", self.store.save_settings(&self.settings));
        }
        // A restart that hasn't landed yet (an earlier pick, a quality change) is replaced by one
        // with this pick and the current settings, so neither is lost.
        let restarting = self.opening.as_deref() == Some(np.item.id.as_str());
        let bitmap = track.as_ref().is_some_and(|t| !t.text);
        let changes_stream =
            np.subtitles.chosen != pick && (bitmap || np.subtitles.burned_in.is_some());
        // Text cues can change in place during a seek unless a pending request
        // is changing a burned-in track too.
        let replacing_track = restarting
            && (np.retry_seek.is_none() || np.subtitles.requested != np.subtitles.chosen);
        if !np.local && (replacing_track || changes_stream) {
            np.subtitles.requested = pick;
            self.restart_stream();
            return;
        }
        np.subtitles.requested = pick;
        if np.subtitles.chosen != pick {
            np.subtitles.chosen = pick;
            self.load_cues();
        }
    }

    /// Loads the chosen text track's cues, from the download's file or the server, off the UI
    /// thread. Clears what was showing.
    fn load_cues(&mut self) {
        let Some(key) = self.playing.as_ref().map(|np| self.key_of(&np.item)) else {
            return;
        };
        let Some(np) = self.playing.as_mut() else {
            return;
        };
        np.subtitles.cues = None;
        np.subtitles.ass = None;
        np.subtitles.line = None;
        let Some(track) = np
            .subtitles
            .track(np.subtitles.chosen)
            .filter(|t| t.text)
            .cloned()
        else {
            return;
        };
        let local = np
            .local
            .then(|| self.downloads.get(&key))
            .flatten()
            .map(|r| r.dir(&self.paths));
        let remote = self.client.clone().zip(
            np.choice
                .as_ref()
                .filter(|_| !np.local)
                .map(|choice| choice.media_source_id.clone()),
        );
        let fonts = np.subtitles.fonts.clone();
        let id = np.item.id.clone();
        let handle = self.handle.clone();
        spawn("subtitles", move || {
            let loaded = (|| {
                let (format, text) = if let Some((client, source)) = &remote {
                    client
                        .subtitle(&id, source, &track)
                        .map_err(|e| e.to_string())?
                } else if let Some((dir, file)) = local.as_ref().zip(track.file.as_ref()) {
                    (
                        track.format,
                        std::fs::read_to_string(dir.join(file)).map_err(|e| e.to_string())?,
                    )
                } else {
                    return Err("they aren't available offline".to_owned());
                };
                if format.styled() {
                    let fonts = fonts.into_iter().filter_map(|index| {
                        if let Some((client, source)) = &remote {
                            client.subtitle_font(&id, source, index).ok()
                        } else {
                            std::fs::read(local.as_ref()?.join(Paths::font_file(&key, index))).ok()
                        }
                    });
                    let ass = subtitles::Ass::new(&text, fonts).map_err(|e| e.to_string())?;
                    Ok((None, Some(ass)))
                } else {
                    Ok((Some(Cues::parse(format, &text)), None))
                }
            })();
            handle.update(move |s, _| {
                // Only for what's still playing (from the same server) with that track chosen.
                let playing = s.playing.as_ref().map(|np| s.key_of(&np.item));
                let Some(np) = s.playing.as_mut().filter(|np| {
                    playing.as_ref() == Some(&key)
                        && np.item.id == id
                        && np.subtitles.chosen == Some(track.index)
                }) else {
                    return;
                };
                match loaded {
                    Ok((cues, ass)) => {
                        np.subtitles.cues = cues;
                        np.subtitles.ass = ass;
                    }
                    Err(e) => {
                        s.toast = Some(format!("Couldn't load the subtitles {}: {e}", track.label));
                    }
                }
            });
        });
    }

    pub fn open_settings(&mut self) {
        if self.page() != &Page::Settings {
            self.nav.push(Page::Settings);
        }
    }

    /// Downloads, checks and installs the release on offer; it runs once the app restarts.
    pub fn install_update(&mut self) {
        if !self.updater.can_install() {
            return;
        }
        let Some(available) = self.updater.available.clone() else {
            return;
        };
        let install = self.updater.install.clone();
        self.updater.phase = Phase::Downloading(None);
        let handle = self.handle.clone();
        let spawned = std::thread::Builder::new()
            .name("update-install".into())
            .spawn(move || {
                let progress_handle = handle.clone();
                let result = updates::install(&available, &install, move |percent| {
                    progress_handle.update(move |s, _| {
                        if matches!(s.updater.phase, Phase::Downloading(_)) {
                            s.updater.phase = Phase::Downloading(Some(percent));
                        }
                    });
                });
                handle.update(move |s, _| {
                    s.updater.phase = match result {
                        Ok(()) => Phase::Ready,
                        Err(e) => Phase::InstallFailed(e.to_string()),
                    };
                });
            });
        if let Err(e) = spawned {
            self.updater.phase = Phase::InstallFailed(e.to_string());
        }
    }

    /// Opens the release's page, for copies that can't update themselves.
    pub fn open_release_page(&self, tx: &mut Tx) {
        if let Some(available) = &self.updater.available {
            best_effort(
                "opening the release page",
                tx.open_url(&available.latest.page),
            );
        }
    }

    /// Reopens the app on the installed version and quits this one.
    pub fn restart_for_update(&mut self, tx: &mut Tx) {
        if self.updater.phase == Phase::Ready {
            self.relaunch(tx);
        }
    }

    /// The same installations that can replace themselves can relaunch. Let file transfers
    /// finish first, and leave an installed update to its own restart action.
    pub fn can_restart_for_hdr(&self) -> bool {
        self.settings.hdr_video != crate::player::hdr_video_running()
            && self.store.is_on_disk()
            && self.updater.install.can_install()
            && !matches!(self.updater.phase, Phase::Ready | Phase::Downloading(_))
            && self.moving_downloads.is_none()
            && self.loading_episodes.is_empty()
            && self.download_workers == 0
    }

    pub fn restart_for_hdr(&mut self, tx: &mut Tx) {
        if self.can_restart_for_hdr() {
            self.relaunch(tx);
        }
    }

    fn relaunch(&mut self, tx: &mut Tx) {
        match updates::relaunch(&self.updater.install) {
            // Quitting ends playback (see `on_quit`).
            Ok(()) => tx.quit(),
            Err(e) => {
                self.toast = Some(format!("Couldn't restart: {e}. Quit and reopen Jellocal."));
            }
        }
    }

    /// Connects to the server in use: reads its token off the UI thread and checks the server.
    pub fn resume_session(&mut self) {
        let Some(session) = self.session.clone() else {
            return;
        };
        self.connection = Connection::Checking;
        let handle = self.handle.clone();
        let device_id = self.device_id.clone();
        let generation = self.generation();
        spawn("resume-session", move || {
            let token = session.token();
            handle.update(move |s, _| {
                // Another account was switched to meanwhile.
                if s.generation() != generation {
                    return;
                }
                match token {
                    Ok(Some(token)) => {
                        s.client = Some(
                            Client::new(session.server_url.clone(), device_id)
                                .with_session(session.user_id, token),
                        );
                        s.refresh();
                    }
                    // The token is gone (keychain cleared): sign in again, keeping downloads.
                    Ok(None) => s.drop_session(
                        "Your saved sign-in couldn't be found. Sign in again.".into(),
                    ),
                    // Locked, or the prompt was declined: the account stays, and Retry asks
                    // again.
                    Err(e) => {
                        s.connection =
                            Connection::Offline(format!("Couldn't read the saved sign-in: {e}"));
                        s.libraries = Loadable::Failed("Offline".into());
                    }
                }
            });
        });
    }

    /// Makes `session` the one in use, connected through `client` (`None`: once its token is
    /// read), and shows its home. Downloads from any server keep going.
    fn enter_session(&mut self, session: Session, client: Option<Client>) {
        self.use_session(session, client, false);
    }

    /// [`enter_session`](Self::enter_session); with `keep_add_server`, an Add Server form that's
    /// open stays open, attempt and all (the account in use changed under it, not by it).
    fn use_session(&mut self, session: Session, client: Option<Client>, keep_add_server: bool) {
        if !(keep_add_server && self.playing_unrelated()) {
            self.stop_playback();
        }
        self.session_gen.fetch_add(1, Ordering::Relaxed);
        best_effort(
            "saving the active server",
            self.store.set_active(&session.server_id),
        );
        let keep_add_server = keep_add_server && self.adding_server;
        if !keep_add_server {
            self.server_input = TextEdit::new(session.server_url.clone());
        }
        self.home_libraries = self.store.home_libraries(&session);
        self.session = Some(session);
        self.reload_sessions();
        self.adding_server = keep_add_server;
        self.browse_offline = false;
        self.menu = None;
        self.connection = Connection::Checking;
        self.libraries = Loadable::Loading;
        self.resume = Loadable::Loading;
        self.folders.clear();
        self.views.clear();
        self.filter_options.clear();
        self.refreshing_filters.clear();
        self.details.clear();
        self.details_loading.clear();
        self.similar.clear();
        self.download_audio.clear();
        self.loading_episodes.clear();
        self.search = None;
        self.nav = Nav::new(Page::Home);
        if !keep_add_server {
            // An Add Server attempt still running is over now, code and all.
            self.cancel_quick_connect();
        }
        let connected = client.is_some();
        self.client = client;
        if connected {
            self.refresh();
        } else {
            self.resume_session();
        }
    }

    /// Switches to the account on `server_id`.
    pub fn switch_server(&mut self, server_id: &str) {
        self.menu = None;
        if server_id == self.active_server_id() && !self.adding_server {
            return;
        }
        if let Some(session) = self.sessions.iter().find(|s| s.server_id == server_id) {
            self.enter_session(session.clone(), None);
        }
    }

    /// Shows the sign-in screen to add another server; the current one stays until it's done.
    pub fn add_server(&mut self) {
        self.menu = None;
        // A stream still opening would take the screen over the form when it lands.
        self.opening = None;
        self.cancel_quick_connect();
        self.adding_server = true;
        self.server_input = TextEdit::default();
    }

    /// Leaves the sign-in screen for the server in use.
    pub fn cancel_add_server(&mut self) {
        self.cancel_quick_connect();
        self.adding_server = false;
        if let Some(session) = &self.session {
            self.server_input = TextEdit::new(session.server_url.clone());
        }
    }

    /// Reads the signed-in accounts and known servers back from the database.
    fn reload_sessions(&mut self) {
        match self.store.sessions() {
            Ok(sessions) => self.sessions = sessions,
            Err(e) => eprintln!("jellocal: couldn't read the saved sign-ins: {e}"),
        }
        if let Ok(names) = self.store.server_names() {
            self.server_names = names;
        }
    }

    /// Start with the libraries currently on offer. Once customised, only the chosen ids
    /// show, even if the server adds libraries or changes their order.
    fn change_home_libraries(&mut self, change: impl FnOnce(&mut HomeLibraries)) {
        let (Some(session), Loadable::Ready(libraries)) = (&self.session, &self.libraries) else {
            return;
        };
        let saved = self.store.update_home_libraries(session, |current| {
            let mut home = current.unwrap_or_else(|| HomeLibraries {
                selected: libraries.iter().map(|l| l.id.clone()).collect(),
                show_all: false,
            });
            change(&mut home);
            home
        });
        match saved {
            Ok(home) => self.home_libraries = Some(home),
            Err(e) => self.toast = Some(format!("Couldn't save the Home selection: {e}")),
        }
    }

    pub fn set_show_all_libraries(&mut self, show: bool) {
        self.change_home_libraries(|home| home.show_all = show);
    }

    pub fn set_library_visible(&mut self, id: &str, visible: bool) {
        self.menu = None;
        self.change_home_libraries(|home| {
            if visible {
                home.selected.insert(id.to_owned());
            } else {
                home.selected.remove(id);
                // Hiding a card takes effect even while showing all libraries.
                home.show_all = false;
            }
        });
    }

    /// (Re)loads the libraries; also the "retry" when offline.
    pub fn refresh(&mut self) {
        let Some(client) = self.client.clone() else {
            // The token couldn't be read yet (a locked keychain): try that again.
            self.resume_session();
            return;
        };
        self.connection = Connection::Checking;
        self.libraries = Loadable::Loading;
        self.artwork.retry_failed();
        let handle = self.handle.clone();
        let generation = self.generation();
        spawn("libraries", move || {
            let res = client.views();
            // The admin may have changed the download permission since sign-in.
            let policy = res
                .is_ok()
                .then(|| client.current_user().ok())
                .flatten()
                .and_then(|u| u.policy);
            handle.update(move |s, _| match res {
                // Another account was switched to meanwhile.
                _ if s.generation() != generation => {}
                Ok(views) => {
                    if let (Some(policy), Some(session)) = (policy, s.session.as_mut()) {
                        let can = policy.enable_content_downloading;
                        if session.can_download != can {
                            session.can_download = can;
                            best_effort(
                                "saving the download permission",
                                s.store.set_can_download(&session.server_id, can),
                            );
                            s.reload_sessions();
                        }
                    }
                    s.connection = Connection::Online;
                    s.libraries = Loadable::Ready(views);
                    s.load_resume();
                    s.resume_pending_downloads();
                    s.sync_positions();
                    // Playback that started before the server answered took its order from the
                    // downloads; ask the server now.
                    if let Some(item) = s
                        .playing
                        .as_ref()
                        .filter(|np| matches!(np.sequence, Loadable::Failed(_)))
                        .map(|np| np.item.clone())
                    {
                        let sequence = s.load_sequence(&item);
                        if let Some(np) = s.playing.as_mut() {
                            np.sequence = sequence;
                        }
                    }
                    s.folders.clear();
                    // Reload whatever folder is on screen, and the details of the page shown
                    // (opened while offline, they never loaded).
                    match s.page().clone() {
                        Page::Folder(item) => {
                            s.load_folder(&item);
                            if has_details_page(&item) {
                                s.load_detail(&item);
                            }
                        }
                        Page::Detail(item) => s.load_detail(&item),
                        _ => {}
                    }
                }
                Err(e) => s.on_api_error(e),
            });
        });
    }

    fn on_api_error(&mut self, e: ApiError) {
        match e {
            ApiError::Unauthorized => self.drop_session(e.to_string()),
            ApiError::Unreachable(why) => {
                if matches!(self.menu, Some(Menu::Library { .. })) {
                    self.menu = None;
                }
                self.connection = Connection::Offline(why);
                self.libraries = Loadable::Failed("Offline".into());
            }
            other => {
                // Keep Retry available when a refresh reaches a server that is still starting.
                if self.connection == Connection::Checking {
                    self.connection = Connection::Offline(other.to_string());
                }
                self.toast = Some(other.to_string());
                if matches!(self.libraries, Loadable::Loading) {
                    self.libraries = Loadable::Failed(other.to_string());
                }
            }
        }
    }

    // --- Sign in -------------------------------------------------------------------------------

    pub fn submit_server(&mut self) {
        let Some(url) = normalize_server_url(&self.server_input.text) else {
            self.sign_in = SignIn::Server {
                checking: false,
                error: Some("Enter your server's address".into()),
            };
            return;
        };
        self.sign_in = SignIn::Server {
            checking: true,
            error: None,
        };
        self.sign_in_attempt += 1;
        let attempt = self.sign_in_attempt;
        let client = Client::new(url, self.device_id.clone());
        let handle = self.handle.clone();
        // Servers that mustn't get a new code: signed in already, or busy.
        let known: BTreeSet<String> = self
            .sessions
            .iter()
            .map(|x| x.server_id.clone())
            .chain(self.busy_servers.iter().cloned())
            .collect();
        spawn("connect", move || {
            let res = (|| {
                let info = client.public_info().map_err(|e| match e {
                    ApiError::Unreachable(_) | ApiError::Status(404) => {
                        "No Jellyfin server answered at that address".to_owned()
                    }
                    other => other.to_string(),
                })?;
                if known.contains(&info.id) {
                    return Ok((info, None));
                }
                if !client.quick_connect_enabled().unwrap_or(false) {
                    return Err(QUICK_CONNECT_OFF.to_owned());
                }
                let qc = client.quick_connect_initiate().map_err(|e| e.to_string())?;
                Ok((info, Some(qc)))
            })();
            handle.update(move |s, _| match res {
                // Cancelled (or started again) meanwhile.
                _ if s.sign_in_attempt != attempt => {}
                // Already signed in there: approving a new code would revoke the saved sign-in,
                // so this switches to it instead.
                Ok((info, _)) if s.sessions.iter().any(|x| x.server_id == info.id) => {
                    let saved = s
                        .sessions
                        .iter()
                        .find(|x| x.server_id == info.id)
                        .map_or_default(|x| x.server_url.clone());
                    if saved == client.base {
                        s.toast =
                            Some(format!("You're already signed in to {}.", info.server_name));
                        s.switch_server(&info.id);
                    } else {
                        // The saved sign-in's token only ever goes to the address it was given
                        // for: an unauthenticated answer from another can't redirect it.
                        s.sign_in = SignIn::Server {
                            checking: false,
                            error: Some(format!(
                                "You're signed in to {} at {saved}. To use this address \
                                 instead, sign out of it in Settings (its downloads stay) and \
                                 add it again.",
                                info.server_name
                            )),
                        };
                    }
                }
                Ok((info, _)) if s.busy_servers.contains(&info.id) => {
                    s.sign_in = SignIn::Server {
                        checking: false,
                        error: Some(format!(
                            "Still finishing with {}. Try again in a moment.",
                            info.server_name
                        )),
                    };
                }
                Ok((_, None)) => {
                    // Known when this started, but neither signed in nor busy now: start again.
                    s.submit_server();
                }
                Ok((info, Some(qc))) => {
                    let cancel = Arc::new(AtomicBool::new(false));
                    s.sign_in = SignIn::Code {
                        server_name: info.server_name.clone(),
                        code: qc.code.clone(),
                        cancel: Arc::clone(&cancel),
                        error: None,
                    };
                    // Held until this attempt has saved its account, or given up.
                    s.busy_servers.insert(info.id.clone());
                    let on_disk = s.store.is_on_disk();
                    poll_quick_connect(
                        s.handle.clone(),
                        client,
                        info,
                        (qc.secret, on_disk, attempt),
                        cancel,
                    );
                }
                Err(e) => {
                    s.sign_in = SignIn::Server {
                        checking: false,
                        error: Some(e),
                    }
                }
            });
        });
    }

    pub fn cancel_quick_connect(&mut self) {
        self.sign_in_attempt += 1;
        if let SignIn::Code { cancel, .. } = &self.sign_in {
            cancel.store(true, Ordering::Relaxed);
        }
        self.sign_in = SignIn::Server {
            checking: false,
            error: None,
        };
    }

    /// Asks before signing out of the account on `server_id`.
    pub fn request_sign_out(&mut self, server_id: &str) {
        self.menu = None;
        self.confirm_sign_out = Some(server_id.to_owned());
    }

    /// Signs out of the account whose sign-out was confirmed, on the server too when it can be
    /// reached. Its downloads stay.
    pub fn sign_out(&mut self) {
        let Some(server_id) = self.confirm_sign_out.take() else {
            return;
        };
        let Some(session) = self
            .sessions
            .iter()
            .find(|s| s.server_id == server_id)
            .cloned()
        else {
            return;
        };
        // Forgotten here first: a token left behind is overwritten by the next sign-in, while
        // an account left behind would keep coming back.
        if let Err(e) = self.store.forget_session(&server_id) {
            self.toast = Some(format!("Couldn't sign out: {e}"));
            return;
        }
        let active = server_id == self.active_server_id();
        let client = self.client.clone().filter(|_| active && self.is_online());
        let device_id = self.device_id.clone();
        let handle = self.handle.clone();
        self.download_clients.remove(&server_id);
        self.busy_servers.insert(server_id);
        spawn("logout", move || {
            // Another server's session is signed out with its own token.
            let client = client.or_else(|| {
                let token = session.token().ok()??;
                Some(
                    Client::new(session.server_url.clone(), device_id)
                        .with_session(session.user_id.clone(), token),
                )
            });
            // Before the server's answer, which can take a while. A token kept in the database
            // (no credential store, or the in-memory fallback) has nothing there: what is there
            // may be a saved account's.
            let removed = if session.token_fallback.is_some() {
                Ok(())
            } else {
                Session::delete_token(&session.server_id)
            };
            let server_id = session.server_id.clone();
            handle.update(move |s, _| {
                s.busy_servers.remove(&server_id);
                if let Err(e) = removed {
                    s.toast = Some(format!("Signed out, but the saved token stayed: {e}"));
                }
            });
            if let Some(client) = client {
                best_effort("signing out on the server", client.logout());
            }
        });
        self.reload_sessions();
        if active {
            self.leave_session(None);
        }
    }

    /// Forgets the account in use, whose sign-in no longer works, saying why.
    fn drop_session(&mut self, why: String) {
        let Some(server_id) = self.session.as_ref().map(|s| s.server_id.clone()) else {
            return;
        };
        best_effort(
            "forgetting the sign-in",
            self.store.forget_session(&server_id),
        );
        self.download_clients.remove(&server_id);
        self.busy_servers.insert(server_id.clone());
        let handle = self.handle.clone();
        let forgotten = server_id.clone();
        // As in `sign_out`: only a token that's in the credential store.
        let in_store = self
            .session
            .as_ref()
            .is_some_and(|x| x.token_fallback.is_none());
        spawn("forget-token", move || {
            if in_store {
                best_effort(
                    "removing the saved token",
                    Session::delete_token(&forgotten),
                );
            }
            handle.update(move |s, _| {
                s.busy_servers.remove(&forgotten);
            });
        });
        self.reload_sessions();
        // Even if the database couldn't forget it, it isn't the one to move on to.
        self.sessions.retain(|x| x.server_id != server_id);
        self.leave_session(Some(why));
    }

    /// Leaves the account in use, which is already forgotten: on to the most recently used one
    /// left, else the sign-in screen (saying `why`, when it says anything). Downloads stay.
    /// An Add Server form that's open stays open.
    fn leave_session(&mut self, why: Option<String>) {
        if let Some(next) = self.sessions.first().cloned() {
            if let Some(why) = why {
                self.toast = Some(why);
            }
            self.use_session(next, None, true);
            return;
        }
        if !self.playing_unrelated() {
            self.stop_playback();
        }
        self.session_gen.fetch_add(1, Ordering::Relaxed);
        self.loading_episodes.clear();
        self.session = None;
        self.home_libraries = None;
        self.menu = None;
        self.client = None;
        self.connection = Connection::Checking;
        self.libraries = Loadable::Loading;
        self.resume = Loadable::Loading;
        self.folders.clear();
        self.views.clear();
        self.filter_options.clear();
        self.refreshing_filters.clear();
        self.details.clear();
        self.details_loading.clear();
        self.similar.clear();
        self.search = None;
        self.nav = Nav::new(Page::Home);
        if self.adding_server {
            // The form carries on, now as the sign-in screen.
            self.adding_server = false;
            if let Some(why) = why {
                self.toast = Some(why);
            }
        } else {
            self.cancel_quick_connect();
            self.sign_in = SignIn::Server {
                checking: false,
                error: why,
            };
        }
    }

    // --- Browsing ------------------------------------------------------------------------------

    pub fn open(&mut self, item: &BaseItem) {
        if item.is_playable() {
            self.nav.push(Page::Detail(item.clone()));
            self.load_detail(item);
        } else {
            self.nav.push(Page::Folder(item.clone()));
            if !matches!(self.folders.get(&item.id), Some(Loadable::Ready(_))) {
                self.load_folder(item);
            }
            // A series, season, album or artist heads its list with a page of its own.
            if has_details_page(item) {
                self.load_detail(item);
            }
        }
    }

    pub fn open_downloads(&mut self) {
        if self.page() != &Page::Downloads {
            self.nav.push(Page::Downloads);
        }
    }

    pub fn open_search(&mut self, tx: &mut Tx) {
        self.menu = None;
        if self.page() != &Page::Search {
            self.nav.push(Page::Search);
        }
        tx.focus_when_shown("search-field", false);
    }

    /// Searches the server for what's in the search field, or the downloads when offline.
    pub fn run_search(&mut self) {
        let term = self.search_input.text.trim().to_owned();
        if term.is_empty() {
            self.search = None;
            return;
        }
        let Some(client) = self.client.clone().filter(|_| self.is_online()) else {
            let needle = term.to_lowercase();
            let mut found: Vec<BaseItem> = self
                .downloads
                .items
                .values()
                .map(|r| &r.item)
                .filter(|i| {
                    [Some(&i.name), i.series_name.as_ref(), i.album.as_ref()]
                        .into_iter()
                        .flatten()
                        .any(|n| n.to_lowercase().contains(&needle))
                })
                .cloned()
                .collect();
            found.sort_by(|a, b| a.name.cmp(&b.name));
            self.search = Some(Search {
                term,
                offline: true,
                results: Loadable::Ready(found),
            });
            return;
        };
        self.search = Some(Search {
            term: term.clone(),
            offline: false,
            results: Loadable::Loading,
        });
        let handle = self.handle.clone();
        let generation = self.generation();
        spawn("search", move || {
            let res = client.search(&term, SEARCH_LIMIT);
            handle.update(move |s, _| {
                if s.generation() != generation {
                    return;
                }
                // A newer search has started since: this one's answer is stale.
                let Some(search) = s.search.as_mut().filter(|x| x.term == term && !x.offline)
                else {
                    return;
                };
                search.results = match res {
                    Ok(items) => Loadable::Ready(items),
                    Err(ApiError::Unreachable(why)) => {
                        s.connection = Connection::Offline(why);
                        Loadable::Failed("The server can't be reached.".into())
                    }
                    Err(e) => Loadable::Failed(e.to_string()),
                };
            });
        });
    }

    pub fn go_home(&mut self) {
        self.nav.home();
    }

    pub fn back(&mut self) {
        self.nav.back();
        // A library listed again since it was left (see `refresh_played_listings`).
        if let Page::Folder(item) = self.page().clone()
            && self.folders.get(&item.id).is_none()
        {
            self.load_folder(&item);
        }
        // A page first opened offline gets its details once the server is back.
        let item = match self.page() {
            Page::Detail(item) => item.clone(),
            Page::Folder(item) if has_details_page(item) => item.clone(),
            _ => return,
        };
        // A series' or season's are fetched again: what's left of it may have changed since
        // (an episode watched). What it shows meanwhile stays.
        let current = self.details.contains_key(&item.id) && item.is_playable();
        if self.is_online() && !current && !self.details_loading.contains(&item.id) {
            self.load_detail(&item);
        }
    }

    /// Lists again the libraries whose view changes as things are played (a watched-state
    /// filter, or by date played), now that something has: the one on screen at once, the
    /// others when they're next shown.
    fn refresh_played_listings(&mut self) {
        self.load_resume();
        let stale: Vec<String> = self
            .views
            .iter()
            .filter(|(_, view)| view.follows_playback())
            .map(|(id, _)| id.clone())
            .collect();
        for id in &stale {
            self.folders.forget(id);
        }
        if let Page::Folder(item) = self.page().clone()
            && stale.contains(&item.id)
        {
            self.load_folder(&item);
        }
    }

    /// (Re)loads "Continue watching" from the server in use. A list already showing stays until
    /// the new one arrives, so finishing something doesn't blank the row meanwhile.
    fn load_resume(&mut self) {
        let Some(client) = self.client.clone().filter(|_| self.is_online()) else {
            return;
        };
        if !matches!(self.resume, Loadable::Ready(_)) {
            self.resume = Loadable::Loading;
        }
        self.resume_asked += 1;
        let asked = self.resume_asked;
        let handle = self.handle.clone();
        let generation = self.generation();
        spawn("resume", move || {
            let res = client.resume(RESUME_LIMIT);
            handle.update(move |s, _| {
                if s.generation() != generation || s.resume_asked != asked {
                    return;
                }
                match res {
                    Ok(items) => s.resume = Loadable::Ready(items),
                    // A refresh that fails keeps the list it had.
                    Err(e) if matches!(s.resume, Loadable::Ready(_)) => {
                        eprintln!("jellocal: couldn't refresh Continue watching: {e}");
                    }
                    Err(e) => s.resume = Loadable::Failed(e.to_string()),
                }
            });
        });
    }

    /// Home's "Continue watching": the server's list while it can be reached; otherwise the
    /// downloads left partway, the most recently watched first. `None` while the server's list
    /// is on its way, the server being checked included (so the downloads' list doesn't flash
    /// first at start-up).
    pub fn continue_watching(&self) -> Option<Vec<BaseItem>> {
        if self.session.is_some() && self.connection == Connection::Checking {
            return None;
        }
        if self.is_online() {
            return match &self.resume {
                Loadable::Ready(items) => Some(items.clone()),
                Loadable::Loading => None,
                // The page is complete without it.
                Loadable::Failed(_) => Some(Vec::new()),
            };
        }
        // Only those that can play: a download on a drive that's unplugged can't.
        let here = self
            .downloads
            .items
            .values()
            .filter(|r| self.downloads.local_path(&self.paths, &r.key()).is_some());
        Some(
            crate::details::in_progress(here, RESUME_LIMIT)
                .into_iter()
                .map(|r| r.item.clone())
                .collect(),
        )
    }

    /// Whether `item` was last watched (or listened) to the end: as its download has it, which
    /// is kept in step with the server, else as the server said.
    pub fn is_watched(&self, item: &BaseItem) -> bool {
        self.download_of(item)
            .map_or_else(|| item.played(), |r| r.played)
    }

    /// Whether `item` can be marked watched now: on its server, or on its download, which tells
    /// the server when it's next in reach.
    pub fn can_mark(&self, item: &BaseItem) -> bool {
        self.client_for(item).is_some() || self.download_of(item).is_some()
    }

    /// Marks `item` watched or not. Either way it starts over next time and leaves "Continue
    /// watching": at once here, then on its server.
    pub fn set_watched(&mut self, item: &BaseItem, played: bool) {
        let at = store::now_secs();
        // Only newly watched counts as played now: clearing progress mustn't move an old film to
        // the top of what's sorted by date played.
        let played_at = (played && !self.is_watched(item)).then_some(at);
        let key = self.key_of(item);
        let recorded = if let Some(rec) = self.downloads.items.get_mut(&key) {
            rec.position = 0.0;
            rec.played = played;
            rec.position_at = at;
            // Until the server has heard, below or at the next sync.
            rec.pending_sync = true;
            start_over(&mut rec.item, played);
            self.save_download(&key);
            true
        } else {
            false
        };
        if self.is_active_server(item) {
            if let Some(d) = self.details.get_mut(&item.id) {
                start_over(d, played);
            }
            if let Loadable::Ready(items) = &mut self.resume {
                items.retain(|i| i.id != item.id);
            }
        }
        let Some(client) = self.client_for(item) else {
            return;
        };
        // A list asked for before this would bring the card back.
        self.resume_asked += 1;
        let handle = self.handle.clone();
        let generation = self.generation();
        let item = item.clone();
        let marks = Arc::clone(self.marks.entry(key.clone()).or_default());
        let turn = marks.next();
        spawn("set-watched", move || {
            let send = || client.set_user_data(&item.id, 0.0, played, played_at);
            let Some(res) = marks.send(turn, send) else {
                return;
            };
            handle.update(move |s, _| {
                if res.is_ok()
                    && let Some(rec) = s
                        .downloads
                        .items
                        .get_mut(&key)
                        // Unless it changed again meanwhile.
                        .filter(|r| r.position_at == at && r.played == played)
                {
                    rec.pending_sync = false;
                    s.save_download(&key);
                }
                if s.generation() != generation {
                    return;
                }
                if let Err(e) = res {
                    eprintln!("jellocal: couldn't mark {} watched or not: {e}", item.id);
                    // A download keeps the change for the next sync; anything else goes back to
                    // what the server says.
                    if !recorded {
                        s.toast = Some(format!("Couldn't update {}. {e}", item.name));
                        s.details.remove(&item.id);
                        s.load_detail(&item);
                    }
                }
                s.refresh_played_listings();
            });
        });
    }

    pub fn load_folder(&mut self, parent: &BaseItem) {
        let view = self.view_of(parent);
        let Some(client) = self.client.clone().filter(|_| self.is_online()) else {
            return;
        };
        let page = self.folders.start(&parent.id);
        let handle = self.handle.clone();
        let parent = parent.clone();
        let generation = self.generation();
        spawn("folder", move || {
            let res = if parent.kind == "Season" && parent.series_id.is_some() {
                // Use the same placement of specials even if the series download started elsewhere.
                client.episodes_of(&parent).map(|items| {
                    let total = items.len();
                    Folder::new(items, total)
                })
            } else if view.sort == Sort::Random {
                // One order for every page, drawn now; the cards come a page at a time.
                client.shuffled_ids(&parent, &view).and_then(|order| {
                    let asked = order.len().min(RANDOM_PAGE_SIZE);
                    let items = client.items_in_order(&order[..asked])?;
                    Ok(Folder::shuffled(order, items, asked))
                })
            } else {
                client
                    .children(&parent, &view, 0, PAGE_SIZE)
                    .map(|r| Folder::new(r.items, r.total_record_count))
            };
            handle.update(move |s, _| {
                // Another account was switched to meanwhile, or the folder was sorted or
                // filtered again: the answer is for a listing no longer shown.
                if s.generation() != generation || !s.folders.is_current(&page) {
                    return;
                }
                let res = res.map_err(|e| match e {
                    ApiError::Unreachable(why) => {
                        s.connection = Connection::Offline(why);
                        "Offline".to_owned()
                    }
                    e => e.to_string(),
                });
                if parent.kind == "Season"
                    && parent.series_id.is_some()
                    && let Ok(folder) = &res
                {
                    s.remember_collection(s.key_of(&parent), &folder.items);
                }
                s.folders.finish(&page, res);
            });
        });
    }

    pub fn load_more(&mut self, parent: &BaseItem) {
        let Some(client) = self.client.clone().filter(|_| self.is_online()) else {
            return;
        };
        let view = self.view_of(parent);
        let generation = self.generation();
        let size = if view.sort == Sort::Random {
            RANDOM_PAGE_SIZE
        } else {
            PAGE_SIZE
        };
        let Some(page) = self.folders.start_more(&parent.id, size) else {
            return;
        };
        let handle = self.handle.clone();
        let parent = parent.clone();
        spawn("folder-more", move || {
            let res = match page.ids() {
                Some(ids) => client.items_in_order(ids).map(|items| ItemsResult {
                    items,
                    total_record_count: 0,
                }),
                None => client.children(&parent, &view, page.start, PAGE_SIZE),
            };
            handle.update(move |s, _| {
                if s.generation() != generation {
                    return;
                }
                let (res, error) = match res {
                    Ok(r) => (Some(r), None),
                    Err(e) => (None, Some(e)),
                };
                // A page for a listing sorted or filtered differently since is dropped.
                if s.folders.finish_more(&page, res)
                    && let Some(e) = error
                {
                    s.toast = Some(e.to_string());
                }
            });
        });
    }

    /// How `folder` is sorted and filtered: the way it was left, for a library, read from the
    /// database the first time it's asked for. Other folders keep their own order.
    pub fn view_of(&mut self, folder: &BaseItem) -> View {
        let Some(library) = Library::of(folder) else {
            return View::default();
        };
        if let Some(view) = self.views.get(&folder.id) {
            return view.clone();
        }
        let server = self.active_server_id().to_owned();
        let view = if server.is_empty() {
            None
        } else {
            self.store
                .library_view(&server, &folder.id)
                .unwrap_or_else(|e| {
                    eprintln!("jellocal: couldn't read how a library was sorted: {e}");
                    None
                })
        }
        .unwrap_or_default()
        .fitted(library);
        self.views.insert(folder.id.clone(), view.clone());
        view
    }

    /// Sorts or filters `library` the way `change` says, remembers it, and lists it again from
    /// the top.
    pub fn change_view(&mut self, library: &BaseItem, change: impl FnOnce(&mut View)) {
        let Some(kind) = Library::of(library) else {
            return;
        };
        let before = self.view_of(library);
        let mut view = before.clone();
        change(&mut view);
        let view = view.fitted(kind);
        if view == before {
            return;
        }
        let server = self.active_server_id().to_owned();
        if !server.is_empty() {
            best_effort(
                "saving how a library is sorted",
                self.store.save_library_view(&server, &library.id, &view),
            );
        }
        self.views.insert(library.id.clone(), view);
        // Pages of the old listing still on their way are dropped when they land.
        self.folders.forget(&library.id);
        self.load_folder(library);
    }

    /// Opens or closes `library`'s filter menu, asking the server what it can be filtered by
    /// the first time.
    pub fn toggle_filter_menu(&mut self, library: &BaseItem) {
        self.toggle_menu(Menu::Filter);
        if self.menu == Some(Menu::Filter) && Library::of(library).is_some_and(Library::has_lists) {
            self.load_filter_options(library);
        }
    }

    /// Asks the server what `library` can be filtered by. Lists already here stay up while
    /// they're asked for again, so genres and years added since show without a flicker.
    fn load_filter_options(&mut self, library: &BaseItem) {
        let shown = match self.filter_options.get(&library.id) {
            Some(Loadable::Loading) => return,
            Some(Loadable::Ready(_)) if self.refreshing_filters.contains(&library.id) => return,
            Some(Loadable::Ready(_)) => true,
            _ => false,
        };
        let Some(client) = self.client.clone().filter(|_| self.is_online()) else {
            return;
        };
        if shown {
            self.refreshing_filters.insert(library.id.clone());
        } else {
            self.filter_options
                .insert(library.id.clone(), Loadable::Loading);
        }
        let handle = self.handle.clone();
        let library = library.clone();
        let generation = self.generation();
        spawn("filter-options", move || {
            let res = client.filter_options(&library);
            handle.update(move |s, _| {
                if s.generation() != generation {
                    return;
                }
                s.refreshing_filters.remove(&library.id);
                match res {
                    Ok(options) => {
                        s.filter_options
                            .insert(library.id, Loadable::Ready(options));
                    }
                    // A refresh that fails keeps the lists already shown.
                    Err(_) if shown => {}
                    Err(e) => {
                        s.filter_options
                            .insert(library.id, Loadable::Failed(e.to_string()));
                    }
                }
            });
        });
    }

    /// Refreshes an item's details (overview, cast, its files, resume position) and what's like
    /// it, when its server is the one in use and reachable.
    fn load_detail(&mut self, item: &BaseItem) {
        let Some(client) = self.client_for(item) else {
            return;
        };
        let handle = self.handle.clone();
        let id = item.id.clone();
        let generation = self.generation();
        self.details_loading.insert(id.clone());
        {
            let client = client.clone();
            let handle = handle.clone();
            let id = id.clone();
            spawn("detail", move || {
                let res = client.item(&id);
                handle.update(move |s, _| {
                    if s.generation() != generation {
                        return;
                    }
                    s.details_loading.remove(&id);
                    match res {
                        Ok(full) => {
                            s.details.insert(id, full);
                        }
                        // The page keeps what the listing (or a download) said of it.
                        Err(e) => eprintln!("jellocal: couldn't load the details of {id}: {e}"),
                    }
                });
            });
        }
        if !shows_similar(item) || matches!(self.similar.get(&id), Some(Loadable::Ready(_))) {
            return;
        }
        self.similar.insert(id.clone(), Loadable::Loading);
        spawn("similar", move || {
            let res = client.similar(&id, SIMILAR_LIMIT);
            handle.update(move |s, _| {
                if s.generation() == generation {
                    let loaded =
                        res.map_or_else(|e| Loadable::Failed(e.to_string()), Loadable::Ready);
                    s.similar.insert(id, loaded);
                }
            });
        });
    }

    /// Whether `item`'s details are on their way for the first time (its page shows placeholders
    /// meanwhile; a refresh keeps showing the ones it has).
    pub fn details_pending(&self, item: &BaseItem) -> bool {
        self.is_active_server(item)
            && self.details_loading.contains(&item.id)
            && !self.details.contains_key(&item.id)
    }

    /// "More like this" for `item`'s page: asked of the server in use, so only for its items.
    pub fn similar_to(&self, item: &BaseItem) -> Option<&Loadable<Vec<BaseItem>>> {
        self.similar
            .get(&item.id)
            .filter(|_| self.is_active_server(item))
    }

    /// `item`'s download, when its file is there to play (its drive plugged in): what playing it
    /// starts from. Otherwise it streams.
    pub fn playable_download(&self, item: &BaseItem) -> Option<&DownloadRecord> {
        let key = self.key_of(item);
        self.downloads
            .local_path(&self.paths, &key)
            .and_then(|_| self.downloads.get(&key))
    }

    /// The freshest copy of `item` known: server details, then the download's saved metadata.
    pub fn best_item(&self, item: &BaseItem) -> BaseItem {
        self.details
            .get(&item.id)
            .filter(|_| self.is_active_server(item))
            .cloned()
            .or_else(|| self.download_of(item).map(|r| r.item.clone()))
            .unwrap_or_else(|| item.clone())
    }

    /// Whether `item`'s poster is still on its way: it has one, it isn't cached, and it can
    /// still arrive (the server is reachable and fetching it hasn't failed).
    pub fn poster_pending(&self, item: &BaseItem) -> bool {
        item.primary_image_tag()
            .is_some_and(|tag| self.art_pending(item, Art::primary(&item.id, tag)))
    }

    /// The poster for an item, fetched in the background if not cached yet.
    pub fn poster_path(&self, item: &BaseItem) -> Option<PathBuf> {
        if let Some(name) = self.download_of(item).and_then(|r| r.image.clone()) {
            let path = self.paths.images_dir().join(name);
            if self.artwork.is_here(&path) {
                return Some(path);
            }
        }
        let tag = item.primary_image_tag()?;
        self.art_path(item, Art::primary(&item.id, tag))
    }

    /// The cached file of `art`, an image shown on `owner`'s page (its backdrop, a cast member's
    /// photo), fetched from `owner`'s server in the background if not cached yet.
    pub fn art_path(&self, owner: &BaseItem, art: Art<'_>) -> Option<PathBuf> {
        let handle = self.handle.clone();
        let client = self.client_for(owner);
        self.artwork
            .get(&self.paths, client.as_ref(), art, move || {
                handle.update(|s, _| s.art_rev += 1);
            })
    }

    /// Whether `art` (on `owner`'s page) can still arrive: its server is reachable and fetching it
    /// hasn't failed.
    pub fn art_pending(&self, owner: &BaseItem, art: Art<'_>) -> bool {
        self.client_for(owner).is_some() && !self.artwork.failed(&self.paths, art)
    }

    /// Redraws a page that shows when it would end ("Ends at") as that time turns a minute.
    fn tick_clock(&mut self, tx: &mut Tx) -> bool {
        let Page::Detail(item) = self.page() else {
            return false;
        };
        let item = self.best_item(item);
        let now = i64::try_from(store::now_secs()).unwrap_or(i64::MAX) * 1000;
        let Some(end) = crate::details::end_time(&item, self.playable_download(&item), now) else {
            return false;
        };
        let ms_left_in_minute = 60_000 - end.rem_euclid(60_000);
        tx.wake_after(Duration::from_millis(ms_left_in_minute.unsigned_abs()));
        let minute = end.div_euclid(60_000);
        let turned = self.clock_minute != minute;
        self.clock_minute = minute;
        turned
    }

    // --- Playback ------------------------------------------------------------------------------

    /// Plays `item`, preferring the downloaded copy, so it plays with or without the server.
    pub fn play(&mut self, item: &BaseItem) {
        self.play_at(item, None);
    }

    /// [`play`](Self::play) from `at` seconds (`Some(0.0)`: from the start), or from where it
    /// was left. Where it gets to is saved when it stops, as for any playback.
    pub fn play_at(&mut self, item: &BaseItem, at: Option<f64>) {
        // The player covers the page showing.
        self.nav.left();
        let item = self.best_item(item);
        let waker = self.waker.clone();
        let speed = self.starting_speed(&item);
        let key = self.key_of(&item);
        if let Some(path) = self.downloads.local_path(&self.paths, &key) {
            let record = self.downloads.get(&key);
            let start = at
                .or_else(|| crate::details::resume_position(&item, record))
                .unwrap_or(0.0);
            // The tracks the file holds, as the download recorded them.
            let kept = record
                .and_then(|r| r.item.media_sources.first())
                .cloned()
                .unwrap_or_default();
            let player = MediaPlayer::open(&Source::File(path), item.is_audio(), start, waker);
            let current = audio::pick(&kept, self.settings.audio_language.as_deref());
            select_in_file(&player, &kept, current);
            // Reported to the server when it's the one in use and reachable.
            let choice = self.client_for(&item).map(|_| StreamChoice {
                url: String::new(),
                media_source_id: item.id.clone(),
                play_session_id: String::new(),
                method: "DirectPlay",
                audio: current,
            });
            let audio = Audio {
                tracks: audio::tracks(&kept),
                current,
                in_file: true,
                requested: None,
            };
            let tracks = record.map_or_default(|r| r.subtitles.clone());
            let subtitles = Subtitles {
                fonts: kept.font_indices().collect(),
                chosen: self.settings.subtitles.choose(&tracks),
                tracks,
                ..Subtitles::default()
            };
            self.start_playing(
                item,
                player,
                choice,
                true,
                (start, speed),
                (audio, subtitles),
            );
            return;
        }
        self.open_stream(item, at, speed, (None, SubtitlePick::Preferred));
    }

    /// The speed `item` starts at (see `Settings::starting_speed`).
    fn starting_speed(&self, item: &BaseItem) -> Speed {
        self.settings.starting_speed(item.is_audio())
    }

    /// Streams `item` at the chosen quality and `speed` from `start` (or where the server says
    /// it was left), with the audio track at stream index `track` (else the preferred
    /// language's, else the server's default) and the subtitles `subtitle` picks: a bitmap
    /// subtitle track is burned in by the server.
    fn open_stream(
        &mut self,
        item: BaseItem,
        start: Option<f64>,
        speed: Speed,
        (track, subtitle): (Option<i32>, SubtitlePick),
    ) {
        let Some(client) = self.client_for(&item) else {
            self.toast = Some(self.unavailable_reason(&item));
            return;
        };
        if self.opening.as_deref() == Some(&item.id) {
            return;
        }
        self.opening = Some(item.id.clone());
        self.opened += 1;
        let request = self.opened;
        let quality = self.settings.stream_quality;
        let preferred = self.settings.audio_language.clone();
        let preference = self.settings.subtitles.clone();
        let handle = self.handle.clone();
        spawn("open-stream", move || {
            let res = (|| {
                let mut info = client.playback_info(&item.id, quality)?;
                let source = info.media_sources.first().cloned().unwrap_or_default();
                let chosen = track.or_else(|| audio::pick(&source, preferred.as_deref()));
                // That answer plays the file's default track directly, or transcodes the
                // server's; ask again for any other.
                let other = |c: &i32| {
                    Some(*c) != source.file_default_audio()
                        || Some(*c) != source.default_audio_stream_index
                };
                let tracks = subtitles::tracks(&source);
                let shown = match subtitle {
                    SubtitlePick::Preferred => preference.choose(&tracks),
                    SubtitlePick::Exactly(pick) => {
                        pick.filter(|i| tracks.iter().any(|t| t.index == *i))
                    }
                };
                let burned_in = shown.filter(|i| tracks.iter().any(|t| t.index == *i && !t.text));
                // The answer also burns in the server's own subtitle default when that's a
                // bitmap track, so it's asked again for exactly the track wanted (or none).
                let ask = Tracks {
                    audio: chosen.filter(other),
                    subtitle: subtitles::burn_in_request(&tracks, shown),
                };
                if ask != Tracks::default() {
                    info = client.playback_info_with_tracks(&item.id, quality, &source, ask)?;
                }
                let choice = client.stream_url(&item, &info, quality, chosen)?;
                let subtitles = Subtitles {
                    tracks,
                    fonts: source.font_indices().collect(),
                    chosen: shown,
                    burned_in,
                    ..Subtitles::default()
                };
                Ok((choice, source, subtitles))
            })();
            handle.update(move |s, _| {
                if s.opening.as_deref() != Some(&item.id) || s.opened != request {
                    return;
                }
                s.opening = None;
                match res {
                    Ok((choice, source, subtitles)) => {
                        let start = start.or_else(|| item.resume_seconds()).unwrap_or(0.0);
                        // Reopening what plays (at another quality or track): at the speed it has now,
                        // which may have changed while this stream was found.
                        // A speed still waiting to be confirmed carries over, to be confirmed by
                        // the new stream.
                        let same = s.playing.as_ref().filter(|np| np.item.id == item.id);
                        let (speed, asked) =
                            same.map_or((speed, None), |np| (np.player.speed(), np.asked_speed));
                        let player = MediaPlayer::open(
                            &Source::Url(choice.url.clone()),
                            item.is_audio(),
                            start,
                            s.waker.clone(),
                        );
                        // A direct stream is the whole file; a transcode holds only the track
                        // asked for.
                        let in_file = choice.method == "DirectPlay";
                        if in_file {
                            select_in_file(&player, &source, choice.audio);
                        }
                        let audio = Audio {
                            tracks: audio::tracks(&source),
                            current: choice.audio,
                            in_file,
                            requested: None,
                        };
                        let tracks = (audio, subtitles);
                        s.start_playing(item, player, Some(choice), false, (start, speed), tracks);
                        if let Some(np) = s.playing.as_mut() {
                            np.asked_speed = asked;
                        }
                    }
                    Err(e) => {
                        // Moving on failed: the item plays on. Without the server, what comes next
                        // is worked out again from the downloads; any other error leaves it be.
                        if let Some(np) = s.playing.as_mut()
                            && let Onward::Leaving { resume, .. } = np.onward
                        {
                            np.onward = if matches!(e, ApiError::Unreachable(_)) {
                                Onward::Pending
                            } else {
                                Onward::Cancelled
                            };
                            if resume {
                                np.player.play();
                            }
                        }
                        s.on_api_error(e);
                    }
                }
            });
        });
    }

    fn start_playing(
        &mut self,
        item: BaseItem,
        player: MediaPlayer,
        choice: Option<StreamChoice>,
        local: bool,
        (start, speed): (f64, Speed),
        (audio, mut subtitles): (Audio, Subtitles),
    ) {
        subtitles.requested = subtitles.chosen;
        // The same item again (at another quality) keeps a cancelled "Up next".
        let onward = match &self.playing {
            Some(np) if np.item.id == item.id && np.onward == Onward::Cancelled => {
                Onward::Cancelled
            }
            _ => Onward::Pending,
        };
        let stopped = self.end_playback();
        player.set_volume(self.volume);
        if speed != Speed::NORMAL {
            player.set_speed(speed);
        }
        // A download's segments play straight away; the server's (and its chapters) follow.
        let segments = if local {
            self.download_of(&item)
                .map_or_else(Vec::new, |r| r.segments.clone())
        } else {
            Vec::new()
        };
        self.load_markers(&item);
        let started = self
            .client
            .clone()
            .filter(|_| self.is_online())
            .zip(choice.clone());
        // In order: the server forgets the session's item on a stop, so the stop of the one before
        // must land first.
        if let Some(stopped) = stopped {
            self.reports.push(stopped);
        }
        if let Some((client, choice)) = started {
            let id = item.id.clone();
            self.reports.push(Box::new(move || {
                best_effort(
                    "reporting playback start",
                    client.report_start(&id, &choice, start),
                );
            }));
        }
        let sequence = self.load_sequence(&item);
        self.playing = Some(NowPlaying {
            item,
            player,
            audio,
            choice,
            local,
            scrub: None,
            retry_seek: None,
            seek_started: None,
            seek_loading: false,
            asked_speed: None,
            last_report: Some(start),
            last_time: start,
            last_status: None,
            controls: true,
            active_at: Instant::now(),
            subtitles,
            segments,
            auto_skipped: Vec::new(),
            last_segment: None,
            sequence,
            onward,
        });
        self.load_cues();
    }

    /// Fetches the chapters and segments of `item_id` for the player, when online, and keeps them
    /// with its download (one from before they were saved, or since changed on the server).
    fn load_markers(&self, item: &BaseItem) {
        let Some(client) = self.client_for(item) else {
            return;
        };
        let handle = self.handle.clone();
        let key = self.key_of(item);
        spawn("markers", move || {
            let markers = client.markers(&key.item_id);
            handle.update(move |s, _| s.on_markers(&key, markers));
        });
    }

    /// Takes what the server answered; what it couldn't say keeps what was known.
    fn on_markers(&mut self, key: &DownloadKey, markers: Markers) {
        let Markers { chapters, segments } = markers;
        let playing = self.playing.as_ref().map(|np| self.key_of(&np.item));
        if let Some(np) = self
            .playing
            .as_mut()
            .filter(|_| playing.as_ref() == Some(key))
        {
            if let Some(segments) = segments.as_ref().filter(|s| **s != np.segments) {
                // Indices into the old list mean nothing in the new one.
                np.auto_skipped.clear();
                np.last_segment = None;
                np.segments.clone_from(segments);
            }
            if let Some(chapters) = &chapters {
                np.item.chapters.clone_from(chapters);
            }
        }
        if let Some(rec) = self.downloads.items.get_mut(key) {
            let chapters = chapters.filter(|c| *c != rec.item.chapters);
            let segments = segments.filter(|s| *s != rec.segments);
            let changed = chapters.is_some() || segments.is_some();
            if let Some(chapters) = chapters {
                rec.item.chapters = chapters;
            }
            if let Some(segments) = segments {
                rec.segments = segments;
            }
            if changed {
                self.save_download(key);
            }
        }
    }

    /// Jumps past the intro, credits or other segment the skip button is showing for.
    pub fn skip_segment(&mut self) {
        let Some(np) = self.playing.as_ref() else {
            return;
        };
        if let Some(segment) = chapters::button(&np.segments, self.settings.skip, np.player.time())
        {
            self.jump_to(segment.end_seconds());
        }
    }

    /// Goes to the next chapter, or back to this one's start (the one before's, near it).
    pub fn step_chapter(&mut self, forward: bool) {
        let Some(np) = self.playing.as_ref() else {
            return;
        };
        let list = np.chapters();
        let time = np.timeline_position();
        let target = if forward {
            chapters::next_start(&list, time)
        } else {
            chapters::previous_start(&list, time)
        };
        if let Some(target) = target {
            self.jump_to(target);
        }
    }

    /// Commit a seek immediately on release. A seek queued before preroll can still
    /// be refused later, in which case the poll handles it.
    pub fn jump_to(&mut self, seconds: f64) {
        self.menu = None;
        let Some(np) = &mut self.playing else { return };
        if let Some(seek) = &mut np.retry_seek {
            let end = np
                .player
                .duration()
                .or_else(|| np.item.runtime_seconds())
                .unwrap_or(f64::MAX);
            seek.target = seconds.clamp(0.0, end);
            return;
        }
        np.player.seek(seconds);
        if let Some(at) = np.player.take_refused_seek() {
            self.retry_seek(at);
        }
    }

    pub fn set_segment_action(&mut self, kind: SegmentKind, action: SegmentAction) {
        self.settings.skip.set(kind, action);
        self.save_settings();
    }

    /// Asks the server for the series' episodes or the album's tracks around `item`. Without an
    /// answer, the downloads say what comes next.
    fn load_sequence(&self, item: &BaseItem) -> Loadable<Vec<BaseItem>> {
        let Some(client) = self.client_for(item) else {
            return Loadable::Failed("Offline".into());
        };
        if !matches!(item.kind.as_str(), "Episode" | "Audio") {
            return Loadable::Failed("Plays on its own".into());
        }
        let handle = self.handle.clone();
        let item = item.clone();
        let key = self.key_of(&item);
        let generation = self.generation();
        spawn("up-next", move || {
            let sequence = client.sequence(&item);
            let sequence_err = sequence.as_ref().err().cloned();
            handle.update(move |s, _| {
                if s.generation() != generation {
                    return;
                }
                let playing = s.playing.as_ref().map(|np| s.key_of(&np.item));
                let Some(np) = s
                    .playing
                    .as_mut()
                    .filter(|_| playing.as_ref() == Some(&key))
                else {
                    return;
                };
                match sequence {
                    Ok(list) if !list.is_empty() => np.sequence = Loadable::Ready(list),
                    Ok(_) => np.sequence = Loadable::Failed("Not in a series".into()),
                    Err(e) => {
                        eprintln!("jellocal: couldn't look up what plays next: {e}");
                        np.sequence = Loadable::Failed(e.to_string());
                    }
                }
                // Unreachable: only downloads can play next.
                if let Some(ApiError::Unreachable(why)) = sequence_err {
                    s.connection = Connection::Offline(why);
                }
            });
        });
        Loadable::Loading
    }

    /// Whether `item` can start now: downloaded (and its drive plugged in), or the server is
    /// reachable to stream it.
    pub fn can_play_now(&self, item: &BaseItem) -> bool {
        self.client_for(item).is_some()
            || self
                .downloads
                .local_path(&self.paths, &self.key_of(item))
                .is_some()
    }

    /// What plays before and after the item playing, among what can play now.
    pub fn neighbours(&self) -> (Option<BaseItem>, Option<BaseItem>) {
        let Some(np) = &self.playing else {
            return (None, None);
        };
        let list: Cow<'_, [BaseItem]> = match &np.sequence {
            Loadable::Ready(list) => Cow::Borrowed(list),
            // The server's order is on its way: the downloads alone could skip what streams.
            Loadable::Loading if self.client_for(&np.item).is_some() => return (None, None),
            Loadable::Loading | Loadable::Failed(_) => Cow::Owned(queue::downloaded_sequence(
                &self.downloads,
                &self.key_of(&np.item).server_id,
                &np.item,
            )),
        };
        let (previous, next) = queue::adjacent(&list, &np.item.id, |i| self.can_play_now(i));
        (previous.cloned(), next.cloned())
    }

    /// When the "Up next" card shows and the next item starts, for the video playing.
    fn up_next_times(np: &NowPlaying) -> Option<queue::UpNext> {
        if np.player.is_audio() {
            return None;
        }
        let duration = np.player.duration().or_else(|| np.item.runtime_seconds())?;
        queue::up_next(duration, queue::credits_start(&np.segments))
    }

    /// The "Up next" card, while it shows: the next item, and the seconds left before it starts.
    pub fn up_next_card(&self) -> Option<(BaseItem, f64)> {
        let np = self
            .playing
            .as_ref()
            .filter(|np| self.settings.autoplay && np.onward == Onward::Pending)?;
        if self.opening.is_some() || matches!(np.player.status(), Status::Failed(_)) {
            return None;
        }
        let times = Self::up_next_times(np)?;
        let time = np.player.time();
        let ended = np.player.status() == Status::Ended;
        if time < times.show_at && !ended {
            return None;
        }
        let next = self.neighbours().1?;
        Some((next, (times.advance_at - time).max(0.0)))
    }

    /// Whether the countdown has run out (or the item ended) and autoplay should move on.
    fn should_advance(&self) -> bool {
        let Some(np) = self.playing.as_ref().filter(|np| {
            self.settings.autoplay && np.onward == Onward::Pending && np.scrub.is_none()
        }) else {
            return false;
        };
        if self.opening.is_some() {
            return false;
        }
        let due = match np.player.status() {
            Status::Ended => true,
            // Not while paused: a seek past the countdown waits for play.
            Status::Playing => {
                Self::up_next_times(np).is_some_and(|t| np.player.time() >= t.advance_at)
            }
            Status::Paused | Status::Loading | Status::Failed(_) => false,
        };
        due && self.neighbours().1.is_some()
    }

    /// Plays the next episode or track. Moving on from the credits counts as watching to the
    /// end, so the one playing is marked played.
    pub fn play_next(&mut self) {
        let Some(next) = self.neighbours().1 else {
            return;
        };
        let credits = self.playing.as_ref().is_some_and(|np| {
            Self::up_next_times(np).is_some_and(|t| np.player.time() >= t.show_at)
        });
        self.switch_to(&next, credits);
    }

    pub fn play_previous(&mut self) {
        if let Some(previous) = self.neighbours().0 {
            self.switch_to(&previous, false);
        }
    }

    /// Plays `item` in place of the one playing, which pauses until it's ready (a stream takes
    /// a moment to open) and is then closed, `finished` or not.
    fn switch_to(&mut self, item: &BaseItem, finished: bool) {
        if let Some(np) = self.playing.as_mut() {
            // A second press while the first hand-off is still opening keeps whether the item
            // was playing before either, so a failed hand-off resumes it.
            let resume = match np.onward {
                Onward::Leaving { resume, .. } => resume,
                _ => np
                    .retry_seek
                    .take()
                    .map_or_else(|| np.player.is_playing(), |seek| seek.resume),
            };
            np.onward = Onward::Leaving { finished, resume };
            np.player.pause();
        }
        self.play(item);
    }

    /// Hides the "Up next" card; the item plays to its end and stops there.
    pub const fn cancel_up_next(&mut self) {
        if let Some(np) = self.playing.as_mut() {
            np.onward = Onward::Cancelled;
        }
    }

    /// Shows HDR video at full brightness from the next start on (see `Settings::hdr_video`).
    pub fn set_hdr_video(&mut self, on: bool) {
        // This preference only takes effect on the next launch. An in-memory change
        // would offer to quit without ever applying it.
        if !self.store.is_on_disk() {
            self.toast =
                Some("Can't change HDR while the settings database is unavailable.".into());
            return;
        }
        let previous = self.settings.hdr_video;
        self.settings.hdr_video = on;
        if let Err(e) = self.store.save_settings(&self.settings) {
            self.settings.hdr_video = previous;
            self.toast = Some(format!("Couldn't save the HDR setting: {e}"));
        }
    }

    pub fn set_autoplay(&mut self, on: bool) {
        self.settings.autoplay = on;
        self.save_settings();
    }

    /// Brings the player's controls back (pointer moved, key pressed) and restarts their timer.
    pub fn show_player_controls(&mut self) {
        if let Some(np) = self.playing.as_mut() {
            np.active_at = Instant::now();
            np.controls = true;
        }
    }

    /// Sets the volume (0 to 1) for this and later items. Raising it above zero unmutes, as
    /// dragging a volume slider does in other players.
    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
        if let Some(np) = &self.playing {
            np.player.set_volume(self.volume);
            if self.volume > 0.0 && np.player.muted() {
                np.player.set_muted(false);
            }
        }
    }

    /// Plays at `speed`. For audio it's kept for later items too (see `starting_speed`).
    pub fn set_speed(&mut self, speed: Speed) {
        self.menu = None;
        let Some(np) = self.playing.as_mut() else {
            return;
        };
        if speed == np.player.speed() {
            return;
        }
        if np.player.set_speed(speed) {
            // Confirmed (and kept, for audio) once playback runs at it; this replaces any
            // earlier request still waiting.
            np.asked_speed = Some(speed);
        } else {
            self.toast = Some(SPEED_REFUSED.into());
        }
    }

    /// Confirms the speed last asked for once playback runs (see [`settle`]).
    fn settle_asked_speed(&mut self) {
        let Some(np) = self.playing.as_mut() else {
            return;
        };
        let Some(asked) = np.asked_speed else {
            return;
        };
        let outcome = settle(asked, &np.player.status(), np.player.speed());
        if outcome != Settled::Waiting {
            np.asked_speed = None;
        }
        match outcome {
            Settled::Kept if np.player.is_audio() => self.keep_audio_speed(asked),
            Settled::Refused => self.toast = Some(SPEED_REFUSED.into()),
            _ => {}
        }
    }

    fn keep_audio_speed(&mut self, speed: Speed) {
        if self.settings.audio_speed != speed {
            self.settings.audio_speed = speed;
            self.save_settings();
        }
    }

    /// One step faster (`up`) or slower than now.
    pub fn step_speed(&mut self, up: bool) {
        if let Some(np) = &self.playing {
            let now = np.player.speed();
            self.set_speed(if up { now.faster() } else { now.slower() });
        }
    }

    pub fn toggle_playback(&mut self) {
        let Some(np) = &mut self.playing else { return };
        if let Some(seek) = &mut np.retry_seek {
            seek.resume = !seek.resume;
        } else {
            np.player.toggle();
        }
    }

    pub fn toggle_mute(&self) {
        if let Some(np) = &self.playing {
            np.player.set_muted(!np.player.muted());
        }
    }

    pub fn stop_playback(&mut self) {
        if let Some(report) = self.end_playback() {
            self.reports.push(report);
        }
    }

    /// The app is quitting, whatever asked it to: saves where playback got to. The server hears
    /// while [`report_quit`](Self::report_quit), which Rune calls next, holds the app open,
    /// except when the system is ending the session: then this is all that runs, so it waits here.
    pub fn on_quit(&mut self) {
        self.stop_playback();
        if rune::session_ending() && !self.reports.all_sent() {
            let (done, heard) = channel();
            self.reports.push(Box::new(move || {
                best_effort("ending the wait to quit", done.send(()));
            }));
            best_effort(
                "telling the server before the session ends",
                heard.recv_timeout(QUIT_WAIT),
            );
        }
    }

    /// Lets the server hear the last of the reports, while the window says so if it takes a
    /// moment. The app exits once `cleanup` is dropped, or after [`QUIT_WAIT`].
    pub fn report_quit(&mut self, cleanup: rune::QuitCleanup, tx: &mut Tx) {
        if !self.reports.all_sent() {
            self.quitting = Quitting::Since(Instant::now());
            tx.wake_after(QUIT_NOTICE);
            self.reports.push(Box::new(move || cleanup.finish()));
        }
    }

    /// Closes what's playing (and any stream still opening), saving where it got to. Returns
    /// what's left to tell the server, to send before anything that follows.
    fn end_playback(&mut self) -> Option<Report> {
        // A stream still opening (a restart for a subtitle or quality change) mustn't reopen the
        // player once it's closed.
        self.opening = None;
        let np = self.playing.take()?;
        let position = np.player.time();
        let finished = matches!(np.onward, Onward::Leaving { finished: true, .. })
            || np.player.status() == Status::Ended
            || np.player.duration().is_some_and(|d| position > d * 0.95);
        let saved = if finished { 0.0 } else { position };
        // Only a playback that got going says where the user is: a file that failed to open, or
        // one closed before it started, must not reset the position (and sync that).
        let watched = !matches!(np.player.status(), Status::Failed(_) | Status::Loading)
            && (position > 0.5 || finished);
        let key = self.key_of(&np.item);
        if let Some(rec) = self.downloads.items.get_mut(&key).filter(|_| watched) {
            rec.position = saved;
            rec.played = finished;
            // Recorded here and flagged for the server, which may not have heard (offline).
            rec.position_at = store::now_secs();
            rec.pending_sync = true;
            if let Some(ud) = rec.item.user_data.as_mut() {
                ud.playback_position_ticks = (saved * crate::jellyfin::TICKS_PER_SECOND) as i64;
            }
            self.save_download(&key);
        }
        let active = self.is_active_server(&np.item);
        if let Some(d) = self
            .details
            .get_mut(&np.item.id)
            .filter(|_| watched && active)
        {
            let ud = d.user_data.get_or_insert_with(Default::default);
            ud.playback_position_ticks = (saved * crate::jellyfin::TICKS_PER_SECOND) as i64;
            ud.played |= finished;
        }
        let report = self
            .client
            .clone()
            .filter(|_| self.is_online())
            .zip(np.choice)
            .map(|(client, choice)| {
                let id = np.item.id.clone();
                let mark_played = finished && watched;
                let handle = self.handle.clone();
                let generation = self.generation();
                Box::new(move || {
                    best_effort(
                        "reporting playback stop",
                        client.report_stopped(&id, &choice, position),
                    );
                    // The server marks an item played only past its own threshold (90% unless
                    // changed), which leaving at the credits may not reach. After the stop, so the
                    // stop can't undo it.
                    if mark_played {
                        best_effort(
                            "marking it played",
                            client.set_user_data(&id, 0.0, true, store::now_secs()),
                        );
                    }
                    handle.update(move |s, _| {
                        if s.generation() == generation {
                            s.refresh_played_listings();
                        }
                    });
                }) as Report
            });
        drop(np.player);
        if np.local {
            // With no stop to report (it started offline, say), its sync is what tells the
            // server. Only its own: the others synced on reconnecting, and would hold it up.
            if report.is_none() {
                return self.position_sync(Some(&key));
            }
            self.sync_positions();
        }
        report
    }

    /// When a direct stream refuses a seek, ask for HLS once. A second click while the
    /// request is in flight changes the destination without opening another session.
    fn retry_seek(&mut self, at: f64) {
        let Some(np) = self.playing.as_ref() else {
            return;
        };
        if self.opening.is_some() {
            return;
        }
        let Some(choice) = np.choice.as_ref().filter(|choice| {
            !np.local
                && (choice.method == "DirectPlay" || np.retry_seek.is_some())
                && crate::player::formats::installed().hls
        }) else {
            self.toast = Some("Couldn't seek in this media.".into());
            return;
        };
        let item = np.item.clone();
        let source_id = choice.media_source_id.clone();
        let Some(client) = self.client_for(&item) else {
            if let Some(np) = self.playing.as_mut() {
                np.audio.requested = None;
                np.subtitles.requested = np.subtitles.chosen;
                if np.retry_seek.take().is_some_and(|seek| seek.resume)
                    && !matches!(np.player.status(), Status::Failed(_))
                {
                    np.player.play();
                }
            }
            self.toast = Some(self.unavailable_reason(&item));
            return;
        };
        let quality = self.settings.stream_quality;
        let handle = self.handle.clone();
        self.opening = Some(item.id.clone());
        self.opened += 1;
        let request = self.opened;
        let Some(np) = self.playing.as_mut() else {
            return;
        };
        if np.retry_seek.is_none() {
            np.retry_seek = Some(SeekRetry {
                target: at,
                resume: np.player.pause_for_seek(),
            });
        }
        let burned_in = np
            .subtitles
            .track(np.subtitles.requested)
            .filter(|t| !t.text)
            .map(|t| t.index);
        let tracks = Tracks {
            audio: np.audio.wanted(),
            subtitle: Some(burned_in.unwrap_or(-1)),
        };
        spawn("seek-stream", move || {
            let result = client.stream_for_seek(&item, quality, &source_id, tracks);
            handle.update(move |s, _| {
                if s.opened != request || s.opening.as_deref() != Some(&item.id) {
                    return;
                }
                s.opening = None;
                let Some(np) = s.playing.as_mut() else { return };
                let Some(seek) = np.retry_seek.take() else {
                    return;
                };
                let choice = match result {
                    Ok(choice) => choice,
                    Err(error) => {
                        np.audio.requested = None;
                        np.subtitles.requested = np.subtitles.chosen;
                        if seek.resume && !matches!(np.player.status(), Status::Failed(_)) {
                            np.player.play();
                        }
                        s.on_api_error(error);
                        return;
                    }
                };
                // This is the same viewing. Another start would increment Jellyfin's
                // play count. Report progress with the new session once the seek lands.
                let source = Source::Url(choice.url.clone());
                let player = np.player.reopen_for_seek(&source, seek.target, seek.resume);
                player.set_volume(s.volume);
                player.set_speed(np.player.speed());
                np.player = player;
                np.audio.in_file = false;
                np.audio.current = choice.audio;
                np.choice = Some(choice);
                np.audio.requested = None;
                np.last_report = None;
                if np.subtitles.chosen != np.subtitles.requested {
                    np.subtitles.chosen = np.subtitles.requested;
                    np.subtitles.burned_in = burned_in;
                    s.load_cues();
                }
            });
        });
    }

    /// Runs every frame while something plays: progress reports and redraws for the time label.
    pub fn poll(&mut self, tx: &mut Tx) -> bool {
        if let Quitting::Since(at) = self.quitting {
            let left = QUIT_NOTICE.saturating_sub(at.elapsed());
            if left.is_zero() {
                self.quitting = Quitting::Slow;
                return true;
            }
            tx.wake_after(left);
            return false;
        }
        let online = self.is_online();
        let client = self.client.clone();
        // Keep the display awake while something plays, and let it sleep again after.
        let playing_now = self
            .playing
            .as_ref()
            .is_some_and(|np| np.player.is_playing());
        if playing_now != self.keep_awake {
            self.keep_awake = playing_now;
            tx.set_keep_awake(playing_now);
        }
        let menu_open = self.menu.is_some();
        self.settle_asked_speed();
        if let Some(at) = self
            .playing
            .as_ref()
            .and_then(|np| np.player.take_refused_seek())
        {
            self.retry_seek(at);
            return true;
        }
        let skip = self.settings.skip;
        let Some(np) = self.playing.as_mut() else {
            return self.tick_clock(tx);
        };
        let status = np.player.status();
        let time = np.player.time();
        let seek_changed = np.poll_seek(&status, tx);
        // Fade the controls out once nothing has happened for a while, unless something needs
        // them: a pause, an open menu, a drag along the scrub bar.
        let idle = np.active_at.elapsed() >= CONTROLS_IDLE;
        let busy = !np.player.is_playing() || menu_open || np.scrub.is_some();
        let hide = np.controls && idle && !busy;
        let reveal = !np.controls && busy;
        if hide || reveal {
            np.controls = reveal;
            if reveal {
                np.active_at = Instant::now();
            }
            // A poll's changes land at once unless asked otherwise; these should fade.
            tx.animated();
        }
        // The clock already shows the destination during a seek. Keep the subtitle
        // with the held picture until the first frame from that position arrives.
        let mut line_changed = false;
        if let Some(ass) = &mut np.subtitles.ass {
            if np.seek_started.is_none()
                && let Some((frame, size)) = np.player.picture()
            {
                line_changed = ass.update(frame, size, time);
            }
            if np.player.is_playing() {
                tx.wake_after(Duration::from_millis(16));
            }
        } else if np.seek_started.is_none() {
            let line = np.subtitles.cues.as_ref().and_then(|c| c.text_at(time));
            line_changed = line != np.subtitles.line;
            np.subtitles.line = line;
        }
        if np.player.is_playing() || status == Status::Loading {
            let until_cue = np
                .subtitles
                .cues
                .as_ref()
                .and_then(|c| c.next_change(time))
                .map_or(0.25, |at| (at - time).clamp(0.02, 0.25));
            tx.wake_after(Duration::from_secs_f64(until_cue));
        }
        // Segments set to skip by themselves, once each, and only once playback is under way (a
        // loading player's time is not yet where it will start).
        if status == Status::Playing
            && np.scrub.is_none()
            && let Some((index, to)) =
                chapters::auto_skip(&np.segments, skip, time, &np.auto_skipped)
        {
            np.auto_skipped.push(index);
            np.player.seek(to);
        }
        let segment = chapters::button_index(&np.segments, skip, time);
        if online
            && np.retry_seek.is_none()
            && np.scrub.is_none()
            && !np.player.waiting_for_frame()
            && matches!(status, Status::Playing | Status::Paused)
            && np
                .last_report
                .is_none_or(|last| progress_due(time, last, np.player.speed()))
            && let (Some(client), Some(choice)) = (client, np.choice.clone())
        {
            np.last_report = Some(time);
            let id = np.item.id.clone();
            let paused = !np.player.wants_playback();
            self.reports.push_passing(move || {
                best_effort(
                    "reporting playback progress",
                    client.report_progress(&id, &choice, time, paused),
                );
            });
        }
        // Redraw when the shown second (or the status) changes, not on every frame.
        let changed = seek_changed
            || hide
            || reveal
            || line_changed
            || segment != np.last_segment
            || time as i64 != np.last_time as i64
            || np.last_status.as_ref() != Some(&status);
        if changed {
            np.last_time = time;
            np.last_status = Some(status);
            np.last_segment = segment;
        }
        if self.should_advance() {
            self.play_next();
            return true;
        }
        changed
    }

    // --- Downloads -----------------------------------------------------------------------------

    /// Whether `episode` belongs to the given series or season.
    fn belongs_to(episode: &BaseItem, collection: &BaseItem) -> bool {
        if episode.kind != "Episode" {
            return false;
        }
        match collection.kind.as_str() {
            "Series" => episode.series_id.as_deref() == Some(collection.id.as_str()),
            "Season" => {
                episode.season_id.as_deref() == Some(collection.id.as_str())
                    || (episode.series_id.is_some()
                        && episode.series_id == collection.series_id
                        && episode.parent_index_number.is_some()
                        && episode.parent_index_number == collection.index_number)
            }
            _ => false,
        }
    }

    fn remember_collection(&mut self, key: DownloadKey, items: &[BaseItem]) {
        let ids = items.iter().map(|ep| ep.id.clone()).collect();
        if self.downloads.collection_members.get(&key) != Some(&ids) {
            best_effort(
                "saving episode membership",
                self.store.save_collection(&key, &ids),
            );
            self.downloads.collection_members.insert(key, ids);
        }
    }

    fn collection_contains(
        &self,
        key: &DownloadKey,
        collection: &BaseItem,
        episode: &BaseItem,
    ) -> bool {
        Self::belongs_to(episode, collection)
            || self
                .downloads
                .collection_members
                .get(key)
                .is_some_and(|ids| ids.contains(&episode.id))
    }

    /// Saved, pending and failed episodes on this server.
    pub fn collection_download_counts(&self, collection: &BaseItem) -> (usize, usize, usize) {
        let key = self.key_of(collection);
        let downloaded = self
            .downloads
            .items
            .iter()
            .filter(|(k, r)| {
                k.server_id == key.server_id && self.collection_contains(&key, collection, &r.item)
            })
            .count();
        let mut pending = 0;
        let mut failed = 0;
        for (_, job) in self.collection_jobs(collection) {
            if job.is_running() {
                pending += 1;
            } else {
                failed += 1;
            }
        }
        (downloaded, pending, failed)
    }

    fn collection_jobs(&self, collection: &BaseItem) -> impl Iterator<Item = (&DownloadKey, &Job)> {
        let key = self.key_of(collection);
        self.jobs.iter().filter(move |(k, job)| {
            k.server_id == key.server_id && self.collection_contains(&key, collection, &job.item)
        })
    }

    pub fn listing_includes(&self, item: &BaseItem) -> bool {
        let key = self.key_of(item);
        self.loading_episodes.iter().any(|(k, listing)| {
            k.server_id == key.server_id
                && (k == &key
                    || listing.series_id.as_ref() == Some(&key.item_id)
                    || (item.series_id.as_ref() == Some(&k.item_id)
                        && !listing.excluded.iter().any(|season| season.id == item.id)))
        })
    }

    /// Failed episodes are pending on disk too. Cancelling must prevent their restart.
    pub fn cancel_collection_download(&mut self, collection: &BaseItem) {
        let key = self.key_of(collection);
        self.loading_episodes.remove(&key);
        if collection.kind == "Series" {
            self.loading_episodes.retain(|k, listing| {
                k.server_id != key.server_id || listing.series_id.as_ref() != Some(&key.item_id)
            });
        } else if let Some(series) = &collection.series_id
            && let Some(listing) = self
                .loading_episodes
                .get_mut(&DownloadKey::new(&key.server_id, series))
        {
            listing.excluded.push(collection.clone());
        }
        let keys: Vec<_> = self
            .collection_jobs(collection)
            .map(|(key, _)| key.clone())
            .collect();
        self.cancel_downloads(&keys);
    }

    pub fn start_download(&mut self, item: &BaseItem) {
        if !self.is_active_server(item) {
            self.toast = Some(format!(
                "Switch to {} to download this.",
                self.server_name(&item.server_id)
            ));
            return;
        }
        if let Some(why) = &self.downloads_error {
            // Not knowing what's downloaded, a new download could overwrite one.
            self.toast = Some(format!("Downloads are unavailable: {why}."));
            return;
        }
        let Some(client) = self.client.clone().filter(|_| self.is_online()) else {
            self.toast = Some("Connect to the server to download.".into());
            return;
        };
        if !self.can_download() {
            self.toast = Some("Downloads are turned off for your account.".into());
            return;
        }
        self.download_clients
            .entry(self.active_server_id().to_owned())
            .or_insert_with(|| Arc::new(client.clone()));
        let quality = self.settings.download_quality;
        if matches!(item.kind.as_str(), "Series" | "Season") {
            let key = self.key_of(item);
            if self.loading_episodes.contains_key(&key) {
                return;
            }
            self.loading_episodes.insert(
                key.clone(),
                EpisodeListing {
                    request: Arc::new(()),
                    series_id: item.series_id.clone(),
                    excluded: Vec::new(),
                    refreshed_seasons: 0,
                    cancelled_ids: HashSet::new(),
                },
            );
            self.fetch_download_episodes(client, &key, item.clone(), quality, None);
        } else if item.is_playable() {
            self.enqueue_downloads(std::slice::from_ref(item), quality);
        }
    }

    /// Keep the original request cancellable while refreshing the seasons it excludes.
    fn fetch_download_episodes(
        &mut self,
        client: Client,
        key: &DownloadKey,
        collection: BaseItem,
        quality: Quality,
        series: Option<Vec<BaseItem>>,
    ) {
        let handle = self.handle.clone();
        let request = Arc::clone(&self.loading_episodes[key].request);
        let owner = key.clone();
        let spawned = rune::task::spawn("list-episodes", move || {
            // Retry a transient season lookup once within this request, preserving
            // the series results and any cancellations made while it was in flight.
            let episodes = match client.episodes_of(&collection) {
                Err(ApiError::Unreachable(_) | ApiError::Status(408 | 502..=504))
                    if series.is_some() =>
                {
                    client.episodes_of(&collection)
                }
                result => result,
            };
            handle.update(move |s, _| {
                let Some(listing) = s.loading_episodes.get(&owner) else {
                    return;
                };
                if !Arc::ptr_eq(&listing.request, &request) {
                    return;
                }
                let Some(mut listing) = s.loading_episodes.remove(&owner) else {
                    return;
                };
                if !s.can_download() || !s.is_online() {
                    s.toast = Some("Episode downloads are unavailable.".into());
                    return;
                }
                let items = match episodes {
                    Ok(items) => items,
                    Err(e) => {
                        s.toast = Some(format!("Couldn't list episodes: {e}"));
                        return;
                    }
                };
                s.remember_collection(s.key_of(&collection), &items);
                let mut items = series.unwrap_or(items);
                if items.is_empty() {
                    s.toast = Some("No episodes available to download.".into());
                    return;
                }
                // A special's metadata can point to season zero even when Jellyfin places
                // it in a regular season. Wait for that season's IDs before starting any jobs.
                // Saved membership can predate a new special. Refresh each exclusion
                // once, including cancellations appended during another season's lookup.
                if let Some(season) = listing.excluded.get(listing.refreshed_seasons).cloned() {
                    listing.refreshed_seasons += 1;
                    s.loading_episodes.insert(owner.clone(), listing);
                    s.fetch_download_episodes(client, &owner, season, quality, Some(items));
                    return;
                }
                items.retain(|ep| !listing.cancelled_ids.contains(&ep.id));
                for season in &listing.excluded {
                    let key = s.key_of(season);
                    items.retain(|ep| !s.collection_contains(&key, season, ep));
                }
                s.toast = Some(match s.enqueue_downloads(&items, quality) {
                    0 => "No new episodes to download.".into(),
                    1 => "Added 1 episode to Downloads.".into(),
                    n => format!("Added {n} episodes to Downloads."),
                });
            });
        });
        if spawned.is_err() {
            self.loading_episodes.remove(key);
            self.toast = Some("Couldn't start loading episodes.".into());
        }
    }

    fn enqueue_downloads(&mut self, items: &[BaseItem], quality: Quality) -> usize {
        let start = self.downloads.pending.len();
        let count = items
            .iter()
            .filter(|item| self.is_active_server(item) && self.download_item(item, quality))
            .count();
        let added = self.downloads.pending.values().skip(start);
        best_effort(
            "saving the download queue",
            self.store.update_pending(added, &[]),
        );
        self.run_downloads();
        count
    }

    fn download_item(&mut self, item: &BaseItem, quality: Quality) -> bool {
        let key = self.key_of(item);
        if self.jobs.get(&key).is_some_and(Job::is_running) || self.downloads.get(&key).is_some() {
            return false;
        }
        // A retry picks up the saved request, so it keeps its quality and its `.part`.
        let pending = self
            .downloads
            .pending
            .get(&key)
            .cloned()
            .unwrap_or_else(|| {
                let item = self.best_item(item);
                PendingDownload {
                    server_id: key.server_id.clone(),
                    audio: self.download_audio(&item),
                    item,
                    quality,
                    dir: self.settings.downloads_dir(&self.paths),
                    language: self.settings.audio_language.clone(),
                }
            });
        self.jobs
            .insert(key.clone(), Job::new(pending.item.clone(), pending.quality));
        self.downloads.pending.insert(key, pending);
        true
    }

    /// Picks up the server in use's downloads that were going when the app last quit (or failed
    /// since). An original's download continues from its `.part`; a converted one starts over.
    /// Another server's wait until it's the one in use.
    pub fn resume_pending_downloads(&mut self) {
        let server = self.active_server_id().to_owned();
        self.download_clients.remove(&server);
        let Some(client) = self
            .client
            .clone()
            .filter(|_| self.is_online() && self.can_download())
        else {
            return;
        };
        self.download_clients.insert(server, Arc::new(client));
        self.run_downloads();
    }

    /// Pending rows retain insertion order, including across restarts.
    fn queued_jobs(&self) -> impl Iterator<Item = (&DownloadKey, &Job)> {
        self.downloads
            .pending
            .keys()
            .filter_map(|key| self.jobs.get_key_value(key))
            .filter(|(_, job)| job.queued)
    }

    pub fn download_jobs(&self) -> impl Iterator<Item = (&DownloadKey, &Job)> {
        self.jobs
            .iter()
            .filter(|(_, job)| !job.queued)
            .chain(self.queued_jobs())
    }

    fn run_downloads(&mut self) {
        while self.download_workers < self.settings.simultaneous_downloads() {
            let next = self.queued_jobs().find_map(|(key, _)| {
                if self.stopping.contains_key(key)
                    || (key.server_id == self.active_server_id() && !self.is_online())
                {
                    return None;
                }
                Some((
                    key.clone(),
                    Arc::clone(self.download_clients.get(&key.server_id)?),
                ))
            });
            let Some((key, client)) = next else { break };
            self.spawn_download(client, &key);
        }
    }

    fn spawn_download(&mut self, client: Arc<Client>, key: &DownloadKey) {
        let (Some(job), Some(pending)) = (self.jobs.get_mut(key), self.downloads.pending.get(key))
        else {
            return;
        };
        let pending = pending.clone();
        job.queued = false;
        let cancel = Arc::clone(&job.cancel);
        let worker_key = key.clone();
        let handle = self.handle.clone();
        let paths = self.paths.clone();
        let spawned = std::thread::Builder::new()
            .name("download".into())
            .spawn(move || {
                let request = downloads::Request {
                    client: &client,
                    paths: &paths,
                    dir: &pending.dir,
                    server_id: &pending.server_id,
                    item: &pending.item,
                    quality: pending.quality,
                    audio: pending.audio,
                    language: pending.language.as_deref(),
                };
                downloads::run(&request, &cancel, &|event| {
                    let key = worker_key.clone();
                    let run = Arc::clone(&cancel);
                    let client = Arc::clone(&client);
                    handle.update(move |s, _| s.on_download_event(&key, &run, &client, event));
                });
            });
        if let Err(e) = spawned {
            let message = format!("Couldn't start the download: {e}");
            job.error = Some(message.clone());
            self.toast = Some(message);
        } else {
            self.download_workers += 1;
        }
    }

    /// Deletes half-written files no unfinished download will continue, off the UI thread.
    pub fn clean_up_partials(&self) {
        if let Some(why) = &self.downloads_error {
            eprintln!("jellocal: leaving partial downloads alone: {why}");
            return;
        }
        let mut dirs = vec![
            self.paths.media_dir(),
            self.settings.downloads_dir(&self.paths),
        ];
        dirs.extend(self.downloads.items.values().map(|r| r.dir(&self.paths)));
        dirs.extend(self.downloads.pending.values().map(|p| p.dir.clone()));
        dirs.sort();
        dirs.dedup();
        let pending = self.downloads.pending.clone();
        spawn("clean-partials", move || {
            let removed = store::remove_stray_partials(&dirs, &pending);
            if removed > 0 {
                eprintln!("jellocal: removed {removed} leftover partial download file(s)");
            }
        });
    }

    /// Removes what the last update replaced but couldn't remove while the app ran (on Windows,
    /// its DLLs), off the UI thread.
    pub fn clean_up_after_update(&self) {
        let install = self.updater.install.clone();
        spawn("clean-update", move || updates::clean_up(&install));
    }

    /// Brings watched positions in step with the server: local changes it hasn't heard about
    /// (an offline watch) are pushed, and newer ones from elsewhere are taken, whichever side
    /// changed last (see `sync`). Only the server in use's downloads: another's sync when it's
    /// next in use.
    pub fn sync_positions(&self) {
        if let Some(sync) = self.position_sync(None) {
            spawn("sync-positions", sync);
        }
    }

    /// The work of [`sync_positions`](Self::sync_positions), if there's any; for one download
    /// alone with `only`.
    fn position_sync(&self, only: Option<&DownloadKey>) -> Option<Report> {
        let client = self.client.clone().filter(|_| self.is_online())?;
        let server_id = self.active_server_id().to_owned();
        let snapshot: Vec<(String, DownloadRecord)> = self
            .downloads
            .items
            .iter()
            .filter(|(key, _)| key.server_id == server_id && only.is_none_or(|k| k == *key))
            .map(|(key, r)| (key.item_id.clone(), r.clone()))
            .collect();
        if snapshot.is_empty() {
            return None;
        }
        let handle = self.handle.clone();
        let (session_gen, generation) = (Arc::clone(&self.session_gen), self.generation());
        Some(Box::new(move || {
            let ids: Vec<String> = snapshot.iter().map(|(id, _)| id.clone()).collect();
            let server = match client.user_data(&ids) {
                Ok(items) => items,
                Err(e) => return eprintln!("jellocal: position sync failed: {e}"),
            };
            let mut pushed = Vec::new();
            let mut adopted = Vec::new();
            for (id, rec) in &snapshot {
                let Some(data) = server
                    .iter()
                    .find(|i| &i.id == id)
                    .and_then(|i| i.user_data.clone())
                else {
                    continue;
                };
                // Switched away meanwhile: what's left syncs when it's in use again.
                if session_gen.load(Ordering::Relaxed) != generation {
                    break;
                }
                match sync::decide(rec, &data) {
                    sync::Decision::Push => {
                        let at = rec.position_at.max(1);
                        match client.set_user_data(id, rec.position, rec.played, at) {
                            Ok(()) => pushed.push((id.clone(), rec.position_at)),
                            Err(e) => eprintln!("jellocal: couldn't sync {id}: {e}"),
                        }
                    }
                    sync::Decision::Adopt {
                        position,
                        played,
                        at,
                    } => {
                        adopted.push((id.clone(), rec.position_at, position, played, at));
                    }
                    sync::Decision::Nothing => {}
                }
            }
            if pushed.is_empty() && adopted.is_empty() {
                return;
            }
            handle.update(move |s, _| {
                // What was watched here is on the server now, so its listings can say so.
                if !pushed.is_empty() && s.generation() == generation {
                    s.refresh_played_listings();
                }
                // Only what hasn't changed here since the snapshot (it may be playing again).
                for (id, was_at) in pushed {
                    let key = DownloadKey::new(&server_id, id);
                    if let Some(rec) = s
                        .downloads
                        .items
                        .get_mut(&key)
                        .filter(|r| r.position_at == was_at)
                    {
                        rec.pending_sync = false;
                        s.save_download(&key);
                    }
                }
                // Another account in use now: the server's positions wait for the next sync.
                let current = s.generation() == generation;
                for (id, was_at, position, played, at) in adopted.into_iter().filter(|_| current) {
                    let key = DownloadKey::new(&server_id, &id);
                    if let Some(rec) = s
                        .downloads
                        .items
                        .get_mut(&key)
                        .filter(|r| r.position_at == was_at)
                    {
                        rec.position = position;
                        rec.played = played;
                        rec.position_at = at;
                        rec.pending_sync = false;
                        let ud = rec.item.user_data.get_or_insert_with(Default::default);
                        ud.playback_position_ticks =
                            (position * crate::jellyfin::TICKS_PER_SECOND) as i64;
                        ud.played = played;
                        s.save_download(&key);
                        // The page's details (cast and all) stay; only where it's at changes.
                        if let Some(d) = s.details.get_mut(&id) {
                            let ud = d.user_data.get_or_insert_with(Default::default);
                            ud.playback_position_ticks =
                                (position * crate::jellyfin::TICKS_PER_SECOND) as i64;
                            ud.played = played;
                        }
                    }
                }
            });
        }))
    }

    /// Opens the system's folder picker for where downloads go.
    pub fn choose_download_dir(&self, tx: &mut Tx) {
        let options = FileDialogOptions {
            title: "Choose where downloads are stored".into(),
            directory: Some(self.settings.downloads_dir(&self.paths)),
            ..FileDialogOptions::default()
        };
        tx.open_folder(options, |s: &mut Self, picked, _| match picked {
            Ok(Some(dir)) => s.set_download_dir(Some(dir)),
            Ok(None) => {}
            Err(e) => s.toast = Some(format!("Couldn't open the folder picker: {e}")),
        });
    }

    /// Stores downloads in `dir` from now on (`None`: the default folder), and moves the ones
    /// already downloaded there in the background.
    pub fn set_download_dir(&mut self, dir: Option<PathBuf>) {
        let target = dir.clone().unwrap_or_else(|| self.paths.media_dir());
        if target == self.settings.downloads_dir(&self.paths) || self.moving_downloads.is_some() {
            return;
        }
        if let Err(e) = check_writable(&target) {
            self.toast = Some(format!(
                "Can't store downloads in {}: {e}",
                target.display()
            ));
            return;
        }
        self.settings.download_dir = dir;
        self.save_settings();

        // Downloads elsewhere (and reachable) move along, subtitles and all; one on an unplugged
        // drive stays put.
        let to_move: Vec<(DownloadKey, PathBuf, Vec<String>)> = self
            .downloads
            .items
            .iter()
            .filter(|(_, r)| r.dir(&self.paths) != target && !r.unavailable(&self.paths))
            .map(|(key, r)| (key.clone(), r.dir(&self.paths), r.files().collect()))
            .collect();
        if to_move.is_empty() {
            return;
        }
        self.moving_downloads = Some(target.clone());
        let handle = self.handle.clone();
        spawn("move-downloads", move || {
            let mut moved = Vec::new();
            let mut failed = Vec::new();
            for (id, from, files) in to_move {
                let mut files = files.iter();
                let Some(media) = files.next() else { continue };
                match store::move_file(&from.join(media), &target.join(media)) {
                    Ok(()) => moved.push(id),
                    Err(e) => {
                        failed.push(format!("{media}: {e}"));
                        continue;
                    }
                }
                for file in files {
                    best_effort(
                        "moving a subtitle file",
                        store::move_file(&from.join(file), &target.join(file)),
                    );
                }
            }
            handle.update(move |s, _| {
                s.moving_downloads = None;
                for key in &moved {
                    if let Some(rec) = s.downloads.items.get_mut(key) {
                        rec.dir = Some(target.clone());
                        s.save_download(key);
                    }
                }
                let count = |n: usize| {
                    if n == 1 {
                        "1 download".to_owned()
                    } else {
                        format!("{n} downloads")
                    }
                };
                s.toast = Some(if failed.is_empty() {
                    format!("Moved {} to {}", count(moved.len()), target.display())
                } else {
                    format!(
                        "Moved {}; {} couldn't move ({})",
                        count(moved.len()),
                        count(failed.len()),
                        failed.join(", ")
                    )
                });
            });
        });
    }

    /// `run` is the cancel flag of the thread that sent `event`, which tells its events apart
    /// from those of a newer download of the same item.
    fn on_download_event(
        &mut self,
        key: &DownloadKey,
        run: &Arc<AtomicBool>,
        client: &Arc<Client>,
        event: downloads::Event,
    ) {
        let ended = !matches!(event, downloads::Event::Progress { .. });
        let current = self
            .jobs
            .get(key)
            .is_some_and(|job| Arc::ptr_eq(&job.cancel, run));
        if !current {
            // A cancelled download's thread, catching up. Once it ends, the item can start again.
            if ended
                && let Some((_, dir)) = self
                    .stopping
                    .get(key)
                    .filter(|(token, _)| Arc::ptr_eq(token, run))
            {
                if matches!(event, downloads::Event::Failed(_)) {
                    remove_partials(dir, &HashSet::from([key.file_stem()]));
                }
                if let downloads::Event::Finished(record) = event {
                    for file in record.files() {
                        best_effort(
                            "removing a cancelled download",
                            std::fs::remove_file(record.dir(&self.paths).join(file)),
                        );
                    }
                }
                self.stopping.remove(key);
                self.download_workers -= 1;
                self.run_downloads();
            }
            return;
        }
        match event {
            downloads::Event::Progress { done, total } => {
                if let Some(job) = self.jobs.get_mut(key) {
                    job.done = done;
                    job.total = total;
                }
            }
            downloads::Event::Finished(record) => {
                self.jobs.remove(key);
                self.downloads.pending.shift_remove(key);
                let name = record.item.name.clone();
                let saved = self.store.finish_download(&record);
                self.downloads.items.insert(key.clone(), *record);
                self.toast = Some(match saved {
                    Ok(()) => format!("“{name}” is available offline"),
                    Err(e) => format!("Downloaded, but the index couldn't be saved: {e}"),
                });
            }
            downloads::Event::Failed(e @ (ApiError::Unreachable(_) | ApiError::Unauthorized)) => {
                if let Some(job) = self.jobs.get_mut(key) {
                    job.queued = true;
                }
                // A late worker from a previous login must not pause a fresh connection.
                if self
                    .download_clients
                    .get(&key.server_id)
                    .is_some_and(|c| Arc::ptr_eq(c, client))
                {
                    self.download_clients.remove(&key.server_id);
                    if key.server_id == self.active_server_id() {
                        self.connection = Connection::Offline(e.to_string());
                    }
                }
            }
            downloads::Event::Failed(e) => {
                if let Some(job) = self.jobs.get_mut(key) {
                    job.error = Some(e.to_string());
                }
            }
            downloads::Event::Cancelled => {
                self.jobs.remove(key);
                self.downloads.pending.shift_remove(key);
                best_effort("saving downloads", self.store.delete_pending(key));
            }
        }
        if ended {
            self.download_workers -= 1;
            self.run_downloads();
        }
    }

    /// Stops a download, or clears a failed one, and forgets it: it goes from the list at once
    /// and won't come back on the next launch. A running one's thread stops in the background.
    pub fn cancel_download(&mut self, key: &DownloadKey) {
        // An older bulk lookup must not undo the cancellation when its reply arrives.
        for (collection, listing) in &mut self.loading_episodes {
            if collection.server_id == key.server_id {
                listing.cancelled_ids.insert(key.item_id.clone());
            }
        }
        self.cancel_downloads(std::slice::from_ref(key));
    }

    fn cancel_downloads(&mut self, keys: &[DownloadKey]) {
        let mut partials: HashMap<PathBuf, HashSet<String>> = HashMap::new();
        for key in keys {
            if let Some(job) = self.jobs.remove(key) {
                job.cancel.store(true, Ordering::Relaxed);
                if job.is_running() && !job.queued {
                    let dir = self.downloads.pending[key].dir.clone();
                    self.stopping.insert(key.clone(), (job.cancel, dir));
                } else if !self.stopping.contains_key(key)
                    && let Some(p) = self.downloads.pending.get(key)
                {
                    partials
                        .entry(p.dir.clone())
                        .or_default()
                        .insert(key.file_stem());
                }
            }
        }
        let removed: HashSet<_> = keys.iter().collect();
        self.downloads
            .pending
            .retain(|key, _| !removed.contains(key));
        best_effort(
            "cancelling downloads",
            self.store.update_pending(std::iter::empty(), keys),
        );
        for (dir, stems) in partials {
            remove_partials(&dir, &stems);
        }
    }

    pub fn delete_download(&mut self, key: &DownloadKey) {
        if self
            .playing
            .as_ref()
            .is_some_and(|np| np.local && self.key_of(&np.item) == *key)
        {
            self.stop_playback();
        }
        if let Err(e) = self.downloads.remove(&self.paths, &self.store, key) {
            self.toast = Some(format!("Couldn't delete the file: {e}"));
        }
    }

    pub fn can_download(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.can_download)
    }
}

/// Polls Quick Connect every two seconds until approved, cancelled, or expired (Jellyfin keeps a
/// code for ten minutes), then finishes signing in. The server stays busy (`busy_servers`)
/// until this is over, however it ends, including undoing a token whose account couldn't be
/// saved. `on_disk`: whether the database is the file, so the token can go in the credential
/// store; `attempt`: the sign-in attempt this belongs to.
fn poll_quick_connect(
    handle: AppHandle<App>,
    client: Client,
    info: crate::jellyfin::PublicSystemInfo,
    (secret, on_disk, attempt): (String, bool, u64),
    cancel: Arc<AtomicBool>,
) {
    let server_id = info.id.clone();
    let release = handle.clone();
    let spawned = std::thread::Builder::new()
        .name("quick-connect".into())
        .spawn(move || {
            sign_in_with_code(&Code {
                handle: &handle,
                client: &client,
                info: &info,
                secret: &secret,
                on_disk,
                attempt,
                cancel: &cancel,
            });
            release.update(move |s, _| {
                s.busy_servers.remove(&server_id);
            });
        });
    best_effort("starting Quick Connect", spawned);
}

/// A Quick Connect attempt, as [`sign_in_with_code`] works through it.
struct Code<'a> {
    handle: &'a AppHandle<App>,
    client: &'a Client,
    info: &'a crate::jellyfin::PublicSystemInfo,
    secret: &'a str,
    on_disk: bool,
    attempt: u64,
    cancel: &'a AtomicBool,
}

/// The body of [`poll_quick_connect`]. Returns once nothing more of it can touch the
/// credential store.
fn sign_in_with_code(code: &Code<'_>) {
    let Code {
        handle,
        client,
        info,
        secret,
        on_disk,
        attempt,
        cancel,
    } = *code;
    let deadline = Instant::now() + Duration::from_secs(600);
    let fail = |msg: String| {
        handle.update(move |s, _| {
            // Only on its own attempt's screen.
            if s.sign_in_attempt != attempt {
                return;
            }
            if let SignIn::Code { error, .. } = &mut s.sign_in {
                *error = Some(msg);
            }
        });
    };
    loop {
        std::thread::sleep(Duration::from_secs(2));
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        if Instant::now() > deadline {
            return fail("This code expired. Go back and start again.".into());
        }
        match client.quick_connect_state(secret) {
            Ok(state) if state.authenticated => break,
            // Not approved yet, or a blip in the connection: keep waiting.
            Ok(_) | Err(ApiError::Unreachable(_)) => {}
            Err(e) => return fail(e.to_string()),
        }
    }
    // Approved: the server has made a session for it, so the code is exchanged even if Back
    // was pressed meanwhile, and the session signed out below. (No saved sign-in can be replaced
    // by it: a server already signed in to never gets a code.)
    let auth = match client.authenticate_with_quick_connect(secret) {
        Ok(a) => a,
        Err(e) => return fail(e.to_string()),
    };
    // Only the server that was checked and reserved: a proxy answering for another can't
    // overwrite that one's sign-in.
    if !auth.server_id.is_empty() && auth.server_id != info.id {
        best_effort(
            "signing out an unused sign-in",
            client
                .clone()
                .with_session(auth.user.id, auth.access_token)
                .logout(),
        );
        return fail("The server answered as a different server. Go back and try again.".into());
    }
    let can_download = auth
        .user
        .policy
        .as_ref()
        .is_none_or(|p| p.enable_content_downloading);
    let mut session = Session {
        server_url: client.base.clone(),
        server_id: info.id.clone(),
        server_name: info.server_name.clone(),
        user_id: auth.user.id.clone(),
        user_name: auth.user.name.clone(),
        can_download,
        token_fallback: None,
    };
    let token = auth.access_token.clone();
    let signed_in = client.clone().with_session(auth.user.id, token.clone());
    // A sign-in that isn't kept is signed out on the server too: it's a session there, which
    // counts towards the user's limit.
    let discard = || best_effort("signing out an unused sign-in", signed_in.logout());
    // Cancelled while the code was exchanged: nothing is kept.
    if cancel.load(Ordering::Relaxed) {
        return discard();
    }
    // Into the credential store here: it can block on a prompt.
    if let Err(e) = session.keep_token(&token, on_disk) {
        discard();
        return fail(format!("Signed in, but {e}. Go back and try again."));
    }
    let in_store = session.token_fallback.is_none();
    let entered = signed_in.clone();
    // The account is saved with it, or (cancelled, or the save failed) the token goes again
    // below, while the server is still reserved: the two never disagree.
    let (saved_tx, saved_rx) = channel();
    handle.update(move |s, _| {
        // Cancelled while the token was being kept (a slow prompt), perhaps with another
        // attempt under way since: nothing is saved, and the token goes again.
        if s.sign_in_attempt != attempt {
            best_effort("reporting the sign-in", saved_tx.send(false));
            return;
        }
        let saved = s.store.save_session(&session);
        let ok = saved.is_ok();
        match saved {
            Ok(()) => s.enter_session(session, Some(entered)),
            Err(e) => {
                s.sign_in = SignIn::Server {
                    checking: false,
                    error: Some(format!("Signed in, but the sign-in couldn't be saved: {e}")),
                };
            }
        }
        // The thread waits for this; it's gone only when the app is quitting.
        best_effort("reporting the sign-in", saved_tx.send(ok));
    });
    // Without its account, the token is forgotten too, before the server is free again.
    if saved_rx.recv() == Ok(false) {
        if in_store {
            best_effort("removing the saved token", Session::delete_token(&info.id));
        }
        discard();
    }
}

/// Switches `player` to the track at stream index `track` among `source`'s, where the player
/// switches within the file.
fn select_in_file(player: &MediaPlayer, source: &MediaSourceInfo, track: Option<i32>) {
    if let Some(nth) = track.and_then(|t| audio::ordinal(source, t)) {
        player.select_audio(nth);
    }
}

/// Fails unless files can be written in `dir` (making it if needed).
fn check_writable(dir: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let probe = dir.join(".jellocal-write-test");
    std::fs::write(&probe, b"")?;
    std::fs::remove_file(probe)
}

/// One directory pass for all cancelled downloads.
fn remove_partials(dir: &std::path::Path, stems: &HashSet<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let part = std::path::Path::new(&name)
            .extension()
            .is_some_and(|e| e == "part");
        if part
            && name
                .split_once('.')
                .is_some_and(|(stem, _)| stems.contains(stem))
        {
            best_effort(
                "removing a partial download",
                std::fs::remove_file(entry.path()),
            );
        }
    }
}

/// What came of a speed asked for, as [`settle`] finds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Settled {
    /// Still loading: the player hasn't started at any speed yet.
    Waiting,
    /// It plays at the speed asked for.
    Kept,
    /// It plays, at another speed: the player refused it.
    Refused,
    /// It failed to play, so says nothing about the speed.
    Dropped,
}

/// What came of asking for `asked`, given the player's `status` and the speed it plays at.
fn settle(asked: Speed, status: &Status, playing_at: Speed) -> Settled {
    match status {
        Status::Loading => Settled::Waiting,
        Status::Failed(_) => Settled::Dropped,
        _ if playing_at == asked => Settled::Kept,
        _ => Settled::Refused,
    }
}

/// Whether the server should hear the position again: every [`PROGRESS_REPORT_SECS`] of real
/// time (so every twenty seconds of the media at 2×), or after a seek of that much.
fn progress_due(time: f64, last_report: f64, speed: Speed) -> bool {
    (time - last_report).abs() >= PROGRESS_REPORT_SECS * f64::from(speed.factor())
}

/// Puts `item` back to its start, watched or not.
fn start_over(item: &mut BaseItem, played: bool) {
    let ud = item.user_data.get_or_insert_with(Default::default);
    ud.playback_position_ticks = 0;
    ud.played = played;
}

/// Whether `item`, a folder, opens to a page about it above its list (a series' seasons, an
/// album's tracks), rather than to the list alone (a library, a plain folder).
pub fn has_details_page(item: &BaseItem) -> bool {
    matches!(
        item.kind.as_str(),
        "Series" | "Season" | "MusicAlbum" | "MusicArtist" | "BoxSet"
    )
}

/// Whether `item`'s page offers "More like this". Like Jellyfin's own pages, an episode's,
/// season's or track's doesn't: its series' or album's does.
pub fn shows_similar(item: &BaseItem) -> bool {
    matches!(
        item.kind.as_str(),
        "Movie" | "Series" | "MusicAlbum" | "MusicArtist" | "MusicVideo" | "Video" | "BoxSet"
    )
}

fn spawn(name: &str, work: impl FnOnce() + Send + 'static) {
    if rune::task::spawn(name, work).is_err() {
        eprintln!("jellocal: no thread available for {name}");
    }
}

#[cfg(test)]
mod tests {
    use super::{Marks, Settled, Speed, Status, progress_due, settle};

    #[test]
    fn a_mark_made_later_is_the_one_that_stays() {
        let marks = Marks::default();
        let (watched, unwatched) = (marks.next(), marks.next());
        assert_eq!(marks.send(unwatched, || "sent"), Some("sent"));
        assert_eq!(marks.send(watched, || "sent"), None, "not over the later");
    }

    #[test]
    fn a_refused_seek_holds_the_picture_until_playback_resumes() {
        check_seek_retry(true, 30.0);
        check_seek_retry(false, 41.3);
    }

    fn check_seek_retry(resume: bool, target: f64) {
        use std::time::{Duration, Instant};
        crate::live_tests::with_original_stream(|rt| {
            if !crate::player::formats::installed().hls {
                return;
            }
            // Simulate the demuxer refusing a seek. Delay processing Jellyfin's response
            // long enough to see if the old stream keeps playing during the request.
            if !resume {
                rt.state.toggle_playback();
            }
            rt.state.retry_seek(20.0);
            rt.state.jump_to(target);
            let np = rt.state.playing.as_ref().unwrap();
            assert_eq!(np.timeline_position(), target, "latest seek wins");
            let started = Instant::now();
            while np.player.status() != Status::Paused {
                assert!(
                    started.elapsed() < Duration::from_secs(2),
                    "old stream paused"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            let held = np.player.frame_id().expect("paused picture");
            // Simulate a slow response even when the local server answers immediately.
            rt.frame(0.02);
            let np = rt.state.playing.as_mut().unwrap();
            assert!(!np.seek_loading, "quick seeks do not flash the overlay");
            np.seek_started = started.checked_sub(Duration::from_secs(1));
            let mut saw_loading = false;
            loop {
                rt.frame(0.02);
                let np = rt.state.playing.as_ref().unwrap();
                let frame = np
                    .player
                    .frame_id()
                    .expect("picture held during the switch");
                let loading = rt
                    .elements()
                    .iter()
                    .any(|e| e.key.as_deref() == Some("player/seek-loading") && e.opacity > 0.0);
                saw_loading |= frame == held && loading;
                if frame != held && np.retry_seek.is_none() && !loading {
                    assert!(saw_loading, "show loading over the held picture");
                    let at = np.player.time();
                    if !resume {
                        assert_eq!(np.player.status(), Status::Paused);
                        assert!((at - target).abs() < 0.05, "paused at {at}");
                        break;
                    }
                    if np.player.is_playing() && at > target + 0.05 {
                        assert!(at < target + 1.0, "resumed at {at}");
                        break;
                    }
                }
                assert!(
                    started.elapsed() < Duration::from_secs(15),
                    "replacement plays"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
        });
    }

    #[test]
    fn a_speed_is_kept_only_once_it_plays() {
        let fast = Speed::from(150);
        assert_eq!(
            settle(fast, &Status::Loading, fast),
            Settled::Waiting,
            "loading: not yet"
        );
        assert_eq!(
            settle(fast, &Status::Playing, fast),
            Settled::Kept,
            "playing at it"
        );
        assert_eq!(
            settle(fast, &Status::Paused, fast),
            Settled::Kept,
            "paused at it"
        );
        assert_eq!(
            settle(fast, &Status::Playing, Speed::NORMAL),
            Settled::Refused,
            "the stream went back to 1×"
        );
        assert_eq!(
            settle(fast, &Status::Failed("no".into()), fast),
            Settled::Dropped,
            "a failed load keeps nothing"
        );
    }

    #[test]
    fn progress_reports_keep_a_real_time_pace() {
        assert!(progress_due(10.0, 0.0, Speed::NORMAL), "10 s at 1×");
        assert!(!progress_due(10.0, 0.0, Speed::from(200)), "only 5 s at 2×");
        assert!(progress_due(20.0, 0.0, Speed::from(200)), "10 s at 2×");
        assert!(progress_due(5.0, 0.0, Speed::from(50)), "10 s at 0.5×");
        assert!(
            progress_due(0.0, 300.0, Speed::from(200)),
            "a seek back reports"
        );
    }
}
