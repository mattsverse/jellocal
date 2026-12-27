//! A small blocking Jellyfin client. Every call runs off the UI thread.

pub mod audio;
pub mod browse;
pub mod profile;
pub mod quality;
pub mod types;

pub use quality::Quality;
use serde::de::DeserializeOwned;
use serde_json::json;
use std::io::Read;
use std::time::Duration;
pub use types::*;

pub const CLIENT_NAME: &str = "Jellocal";
pub const CLIENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    /// The server couldn't be reached at all (DNS, refused, timeout). Offline mode keys off this.
    Unreachable(String),
    /// The token was rejected; the user has to sign in again.
    Unauthorized,
    Forbidden,
    Status(u16),
    Other(String),
}

/// Jellyfin's stream option `{codec}-{option}`, such as `hevc-rangetype`: a limit on what it may
/// copy of that codec rather than re-encode.
fn codec_option(codec: &str, option: &str) -> String {
    format!("{codec}-{option}")
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreachable(e) => write!(f, "Server unreachable: {e}"),
            Self::Unauthorized => write!(f, "Your session has expired. Sign in again."),
            Self::Forbidden => write!(f, "The server doesn't allow this for your account."),
            Self::Status(code) => write!(f, "The server answered HTTP {code}"),
            Self::Other(e) => write!(f, "{e}"),
        }
    }
}

impl From<ureq::Error> for ApiError {
    fn from(e: ureq::Error) -> Self {
        match e {
            ureq::Error::StatusCode(401) => Self::Unauthorized,
            ureq::Error::StatusCode(403) => Self::Forbidden,
            ureq::Error::StatusCode(code) => Self::Status(code),
            ureq::Error::Io(_)
            | ureq::Error::Timeout(_)
            | ureq::Error::HostNotFound
            | ureq::Error::ConnectionFailed
            | ureq::Error::Tls(_) => Self::Unreachable(e.to_string()),
            other => Self::Other(other.to_string()),
        }
    }
}

pub type ApiResult<T> = Result<T, ApiError>;

/// The audio bitrate an original-quality conversion is re-encoded at when its audio can't be
/// copied (Opus or DTS into MP4, say).
const ORIGINAL_AUDIO_BITRATE: u32 = 320_000;
/// How long a report that something started, or how far it is, may take. A stop waits for one on
/// its way, and must still go out within the app's `QUIT_WAIT`.
const REPORT_TIMEOUT: Duration = Duration::from_millis(1500);

/// The most an answer is read to: ureq's default, and enough for every item of a big library
/// when that's what's asked for.
const DEFAULT_ANSWER_LIMIT: u64 = 10 * 1024 * 1024;
const WHOLE_LIBRARY_LIMIT: u64 = 256 * 1024 * 1024;

/// What a card shows of an item, asked for with each listing.
const CARD_FIELDS: [(&str, &str); 3] = [
    ("fields", "Overview,PrimaryImageAspectRatio"),
    ("enableImageTypes", LISTED_IMAGES),
    ("imageTypeLimit", "1"),
];

/// Query pairs with owned values, as [`Client::get`] takes them.
fn borrowed<'a>(pairs: &'a [(&'a str, String)]) -> Vec<(&'a str, &'a str)> {
    pairs.iter().map(|(k, v)| (*k, v.as_str())).collect()
}

/// `key=value&...` with each value percent-encoded.
/// The images a listing asks about: posters, and backdrops for the page an item opens to. Jellyfin
/// fills in an episode's inherited (series) backdrop only when logos are asked for too.
const LISTED_IMAGES: &str = "Primary,Backdrop,Logo";

fn query_string(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{k}={}", urlencoding::encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Jellyfin answers in `PascalCase`, but some endpoints (and newer servers) use camelCase, so keys
/// are normalised to `PascalCase` before decoding.
fn decode<T: DeserializeOwned>(mut value: serde_json::Value) -> ApiResult<T> {
    pascalize(&mut value);
    serde_json::from_value(value)
        .map_err(|e| ApiError::Other(format!("Unexpected answer from the server: {e}")))
}

fn pascalize(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            let old = std::mem::take(map);
            for (k, mut v) in old {
                pascalize(&mut v);
                let mut chars = k.chars();
                let key = match chars.next() {
                    Some(first) if first.is_ascii_lowercase() => {
                        first.to_ascii_uppercase().to_string() + chars.as_str()
                    }
                    _ => k,
                };
                map.insert(key, v);
            }
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(pascalize),
        _ => {}
    }
}

/// Normalises what a user typed into a base URL: adds `http://` when no scheme is given and
/// drops trailing slashes and a pasted `/web/...` suffix.
pub fn normalize_server_url(input: &str) -> Option<String> {
    let mut url = input.trim().to_owned();
    if url.is_empty() {
        return None;
    }
    if !url.contains("://") {
        url = format!("http://{url}");
    }
    if let Some(idx) = url.find("/web") {
        let after = &url[idx + 4..];
        if after.is_empty()
            || after.starts_with('/')
            || after.starts_with('#')
            || after.starts_with('?')
        {
            url.truncate(idx);
        }
    }
    while url.ends_with('/') {
        url.pop();
    }
    Some(url)
}

/// What [`Client::open`] got back.
pub enum Opened {
    Body(Stream),
    /// The range asked for starts at or past the end (HTTP 416): there's nothing more to read.
    /// `total` is the file's size, when the server says.
    PastEnd {
        total: Option<u64>,
    },
}

pub struct Stream {
    pub reader: Box<dyn Read + Send>,
    /// Whether this is the rest of the file from the asked-for byte (HTTP 206), not all of it.
    pub partial: bool,
    /// The whole file's size, as this response gives it (not what the library has on record,
    /// which can be stale).
    pub total: Option<u64>,
}

/// The complete length in a `Content-Range` header: `bytes 0-99/1000` or `bytes */1000`.
fn content_range_total(header: &str) -> Option<u64> {
    header.rsplit_once('/')?.1.trim().parse().ok()
}

#[derive(Clone)]
pub struct Client {
    pub base: String,
    pub device_id: String,
    pub device_name: String,
    pub token: Option<String>,
    pub user_id: Option<String>,
    agent: ureq::Agent,
    /// No overall deadline: a download may take hours. Connect and per-read timeouts still apply.
    stream_agent: ureq::Agent,
}

impl Client {
    pub fn new(base: String, device_id: String) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_global(Some(Duration::from_secs(30)))
            .user_agent(format!("{CLIENT_NAME}/{CLIENT_VERSION}"))
            .build()
            .new_agent();
        let stream_agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_recv_response(Some(Duration::from_secs(120)))
            .timeout_per_read(Some(Duration::from_secs(120)))
            .user_agent(format!("{CLIENT_NAME}/{CLIENT_VERSION}"))
            .build()
            .new_agent();
        let device_name = hostname();
        Self {
            base,
            device_id,
            device_name,
            token: None,
            user_id: None,
            agent,
            stream_agent,
        }
    }

    pub fn with_session(mut self, user_id: String, token: String) -> Self {
        self.user_id = Some(user_id);
        self.token = Some(token);
        self
    }

    fn user_id(&self) -> ApiResult<&str> {
        self.user_id.as_deref().ok_or(ApiError::Unauthorized)
    }

    /// The `Authorization: MediaBrowser ...` header Jellyfin identifies clients and devices by.
    pub fn auth_header(&self) -> String {
        let quote = |s: &str| s.replace('"', "'");
        let token = self
            .token
            .as_ref()
            .map_or_default(|t| format!(", Token=\"{t}\""));
        format!(
            "MediaBrowser Client=\"{CLIENT_NAME}\", Device=\"{}\", DeviceId=\"{}\", \
             Version=\"{CLIENT_VERSION}\"{token}",
            quote(&self.device_name),
            quote(&self.device_id),
        )
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, &str)]) -> ApiResult<T> {
        self.get_up_to(path, query, DEFAULT_ANSWER_LIMIT)
    }

    /// [`Self::get`], for an answer of up to `limit` bytes.
    fn get_up_to<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
        limit: u64,
    ) -> ApiResult<T> {
        let mut req = self
            .agent
            .get(self.url(path))
            .header("Authorization", self.auth_header())
            .header("Accept", "application/json");
        for (k, v) in query {
            req = req.query(*k, *v);
        }
        decode(
            req.call()?
                .body_mut()
                .with_config()
                .limit(limit)
                .read_json::<serde_json::Value>()?,
        )
    }

    fn post<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
        body: serde_json::Value,
    ) -> ApiResult<T> {
        let mut req = self
            .agent
            .post(self.url(path))
            .header("Authorization", self.auth_header())
            .header("Accept", "application/json");
        for (k, v) in query {
            req = req.query(*k, *v);
        }
        decode(
            req.send_json(body)?
                .body_mut()
                .read_json::<serde_json::Value>()?,
        )
    }

    fn post_no_content(&self, path: &str, body: serde_json::Value) -> ApiResult<()> {
        self.agent
            .post(self.url(path))
            .header("Authorization", self.auth_header())
            .send_json(body)?;
        Ok(())
    }

    pub fn public_info(&self) -> ApiResult<PublicSystemInfo> {
        self.get("/System/Info/Public", &[])
    }

    pub fn quick_connect_enabled(&self) -> ApiResult<bool> {
        self.get("/QuickConnect/Enabled", &[])
    }

    pub fn quick_connect_initiate(&self) -> ApiResult<QuickConnectResult> {
        let mut resp = self
            .agent
            .post(self.url("/QuickConnect/Initiate"))
            .header("Authorization", self.auth_header())
            .send_empty()?;
        decode(resp.body_mut().read_json::<serde_json::Value>()?)
    }

    pub fn quick_connect_state(&self, secret: &str) -> ApiResult<QuickConnectResult> {
        self.get("/QuickConnect/Connect", &[("secret", secret)])
    }

    pub fn authenticate_with_quick_connect(&self, secret: &str) -> ApiResult<AuthenticationResult> {
        self.post(
            "/Users/AuthenticateWithQuickConnect",
            &[],
            json!({ "Secret": secret }),
        )
    }

    pub fn current_user(&self) -> ApiResult<UserDto> {
        self.get("/Users/Me", &[])
    }

    pub fn logout(&self) -> ApiResult<()> {
        self.agent
            .post(self.url("/Sessions/Logout"))
            .header("Authorization", self.auth_header())
            .send_empty()?;
        Ok(())
    }

    /// The user's top-level libraries.
    pub fn views(&self) -> ApiResult<Vec<BaseItem>> {
        let user = self.user_id()?;
        let res: ItemsResult = self.get("/UserViews", &[("userId", user)])?;
        Ok(res.items)
    }

    /// An item's details: what its page shows (cast, genres, studios, taglines, its files) and
    /// what playing it needs (chapters).
    pub fn item(&self, id: &str) -> ApiResult<BaseItem> {
        let user = self.user_id()?;
        self.get(
            &format!("/Items/{id}"),
            &[
                ("userId", user),
                (
                    "fields",
                    "Overview,MediaSources,Chapters,Genres,Studios,People,Taglines",
                ),
            ],
        )
    }

    /// Titles like `id` ("More like this"), as many as `limit`.
    pub fn similar(&self, id: &str, limit: usize) -> ApiResult<Vec<BaseItem>> {
        let user = self.user_id()?;
        let limit = limit.to_string();
        let res: ItemsResult = self.get(
            &format!("/Items/{id}/Similar"),
            &[
                ("userId", user),
                ("limit", &limit),
                ("fields", "PrimaryImageAspectRatio"),
            ],
        )?;
        Ok(res.items)
    }

    /// Films, episodes and videos started and not finished, the most recently played first, as
    /// many as `limit` ("Continue watching"). Music has its own place in Jellyfin's clients
    /// ("Continue listening"), so it's left out.
    pub fn resume(&self, limit: usize) -> ApiResult<Vec<BaseItem>> {
        let user = self.user_id()?;
        let limit = limit.to_string();
        let mut q = vec![
            ("userId", user),
            ("limit", limit.as_str()),
            ("mediaTypes", "Video"),
            ("enableTotalRecordCount", "false"),
        ];
        q.extend(CARD_FIELDS);
        let res: ItemsResult = self.get("/UserItems/Resume", &q)?;
        Ok(res.items)
    }

    /// The intros, credits, recaps and the like marked in `item_id`. Servers before Jellyfin
    /// 10.10 have no media segments and answer 404, which is the same as having none.
    pub fn media_segments(&self, item_id: &str) -> ApiResult<Vec<MediaSegment>> {
        match self.get::<MediaSegmentsResult>(&format!("/MediaSegments/{item_id}"), &[]) {
            Ok(res) => Ok(res.items),
            Err(ApiError::Status(404)) => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    /// `item_id`'s chapters and media segments, for the player and to keep with a download. Each
    /// is fetched on its own: one that fails (logged) is `None`, and doesn't cost the other.
    pub fn markers(&self, item_id: &str) -> Markers {
        fn fetched<T>(what: &str, res: ApiResult<T>) -> Option<T> {
            res.map_err(|e| eprintln!("jellocal: fetching {what} failed: {e}"))
                .ok()
        }
        Markers {
            chapters: fetched("chapters", self.item(item_id).map(|i| i.chapters)),
            segments: fetched("media segments", self.media_segments(item_id)),
        }
    }

    /// The children of `parent`, shaped by what it is: a library root lists its movies, series or
    /// albums recursively (as Jellyfin's own clients do), a series its seasons, a season its
    /// episodes, an album its tracks, and anything else its direct children. Series, seasons,
    /// albums and playlists keep their own order; a library is sorted and filtered by `view`,
    /// and other folders by name.
    pub fn children(
        &self,
        parent: &BaseItem,
        view: &browse::View,
        start: usize,
        limit: usize,
    ) -> ApiResult<ItemsResult> {
        let mut q = self.listing(parent, view)?;
        q.extend([
            ("startIndex", start.to_string()),
            ("limit", limit.to_string()),
        ]);
        q.extend(CARD_FIELDS.map(|(k, v)| (k, v.to_owned())));
        self.get("/Items", &borrowed(&q))
    }

    /// The ids of everything `library` lists with `view`'s filters, in a random order the server
    /// draws once, so a random listing pages through one order instead of drawing afresh (and
    /// repeating itself) for each page.
    pub fn shuffled_ids(&self, library: &BaseItem, view: &browse::View) -> ApiResult<Vec<String>> {
        let mut q = self.listing(library, view)?;
        q.extend([
            ("enableImages", "false".to_owned()),
            ("enableUserData", "false".to_owned()),
        ]);
        // Every item in the library, a few hundred bytes each: more than most answers.
        let res: ItemsResult = self.get_up_to("/Items", &borrowed(&q), WHOLE_LIBRARY_LIMIT)?;
        Ok(res.items.into_iter().map(|i| i.id).collect())
    }

    /// `ids`' items for cards, in the order given; one that's gone since is left out.
    pub fn items_in_order(&self, ids: &[String]) -> ApiResult<Vec<BaseItem>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let user = self.user_id()?;
        let joined = ids.join(",");
        let mut q = vec![("userId", user), ("ids", joined.as_str())];
        q.extend(CARD_FIELDS);
        let res: ItemsResult = self.get("/Items", &q)?;
        let mut items = res.items;
        items.sort_by_key(|i| ids.iter().position(|id| *id == i.id));
        Ok(items)
    }

    /// What lists `parent`'s children (see [`Self::children`]), without paging.
    fn listing(
        &self,
        parent: &BaseItem,
        view: &browse::View,
    ) -> ApiResult<Vec<(&'static str, String)>> {
        let mut q = vec![("userId", self.user_id()?.to_owned())];
        let ordered = matches!(
            parent.kind.as_str(),
            "Series" | "Season" | "MusicAlbum" | "Playlist"
        );
        let library = browse::Library::of(parent);
        if ordered {
            q.push((
                "sortBy",
                "ParentIndexNumber,IndexNumber,SortName".to_owned(),
            ));
        } else if let Some(library) = library {
            q.extend(view.params(library));
        } else {
            q.push(("sortBy", "SortName".to_owned()));
        }
        if parent.kind == "MusicArtist" {
            q.push(("artistIds", parent.id.clone()));
            q.push(("includeItemTypes", "MusicAlbum".to_owned()));
            q.push(("recursive", "true".to_owned()));
        } else {
            q.push(("parentId", parent.id.clone()));
            if let Some(kind) = library.and_then(browse::Library::item_type) {
                q.push(("includeItemTypes", kind.to_owned()));
                q.push(("recursive", "true".to_owned()));
            }
        }
        Ok(q)
    }

    /// The genres, years and parental ratings of what `library` lists, to filter it by.
    pub fn filter_options(&self, library: &BaseItem) -> ApiResult<browse::FilterOptions> {
        let user = self.user_id()?;
        let mut q: Vec<(&str, &str)> = vec![("userId", user), ("parentId", &library.id)];
        if let Some(kind) = browse::Library::of(library).and_then(browse::Library::item_type) {
            q.push(("includeItemTypes", kind));
        }
        self.get("/Items/Filters", &q)
    }

    /// Titles across every library whose name matches `term`: films, shows, episodes, albums,
    /// artists, songs and collections, as many as `limit`.
    pub fn search(&self, term: &str, limit: usize) -> ApiResult<Vec<BaseItem>> {
        let user = self.user_id()?;
        let limit = limit.to_string();
        let res: ItemsResult = self.get(
            "/Items",
            &[
                ("userId", user),
                ("searchTerm", term),
                ("recursive", "true"),
                (
                    "includeItemTypes",
                    "Movie,Series,Episode,MusicAlbum,MusicArtist,Audio,BoxSet",
                ),
                ("limit", &limit),
                ("fields", "Overview,PrimaryImageAspectRatio"),
                ("enableImageTypes", LISTED_IMAGES),
                ("imageTypeLimit", "1"),
            ],
        )?;
        Ok(res.items)
    }

    /// All available episodes under a series or season, independent of the visible page.
    pub fn episodes_of(&self, item: &BaseItem) -> ApiResult<Vec<BaseItem>> {
        let mut query = vec![("userId", self.user_id()?), ("isMissing", "false")];
        query.extend(CARD_FIELDS);
        let path = match (item.kind.as_str(), item.series_id.as_deref()) {
            ("Series", _) => format!("/Shows/{}/Episodes", item.id),
            ("Season", Some(series)) => {
                query.push(("seasonId", item.id.as_str()));
                format!("/Shows/{series}/Episodes")
            }
            ("Season", None) => {
                query.extend([
                    ("parentId", item.id.as_str()),
                    ("includeItemTypes", "Episode"),
                    ("sortBy", "IndexNumber"),
                ]);
                "/Items".into()
            }
            _ => return Ok(Vec::new()),
        };
        let mut episodes = Vec::new();
        loop {
            let start = episodes.len().to_string();
            let mut params = query.clone();
            params.extend([("startIndex", start.as_str()), ("limit", "200")]);
            let page: ItemsResult = self.get(&path, &params)?;
            if page.items.is_empty() {
                break;
            }
            episodes.extend(page.items);
            if episodes.len() >= page.total_record_count {
                break;
            }
        }
        episodes.retain(|item| item.kind == "Episode" && !item.id.is_empty());
        Ok(episodes)
    }

    /// What plays before and after `item`, in order: every episode of its series across seasons
    /// (only those with a file), or every track of its album. Empty for anything else.
    pub fn sequence(&self, item: &BaseItem) -> ApiResult<Vec<BaseItem>> {
        let user = self.user_id()?;
        let common = [
            ("userId", user),
            ("fields", "Overview,PrimaryImageAspectRatio"),
            ("enableImageTypes", LISTED_IMAGES),
            ("imageTypeLimit", "1"),
        ];
        let res: ItemsResult = match (item.kind.as_str(), &item.series_id, &item.album_id) {
            ("Episode", Some(series), _) => {
                let mut q = common.to_vec();
                q.push(("isMissing", "false"));
                self.get(&format!("/Shows/{series}/Episodes"), &q)?
            }
            ("Audio", _, Some(album)) => {
                let mut q = common.to_vec();
                q.extend([
                    ("parentId", album.as_str()),
                    ("includeItemTypes", "Audio"),
                    ("sortBy", "ParentIndexNumber,IndexNumber,SortName"),
                ]);
                self.get("/Items", &q)?
            }
            _ => return Ok(Vec::new()),
        };
        Ok(res.items)
    }

    /// The user's data (position, played, last played) for `ids`, in one request.
    pub fn user_data(&self, ids: &[String]) -> ApiResult<Vec<BaseItem>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let user = self.user_id()?;
        let ids = ids.join(",");
        let res: ItemsResult = self.get(
            "/Items",
            &[("userId", user), ("ids", &ids), ("fields", "UserData")],
        )?;
        Ok(res.items)
    }

    /// Sets where the user is in `item_id`, whether it's played, and when that happened (so a
    /// position recorded offline keeps the time it was watched, not when it synced). `None`
    /// leaves when it was last played alone.
    pub fn set_user_data(
        &self,
        item_id: &str,
        position_secs: f64,
        played: bool,
        at_unix: impl Into<Option<u64>>,
    ) -> ApiResult<()> {
        let user = self.user_id()?;
        self.agent
            .post(self.url(&format!("/UserItems/{item_id}/UserData")))
            .query("userId", user)
            .header("Authorization", self.auth_header())
            .send_json(json!({
                "PlaybackPositionTicks": (position_secs.max(0.0) * TICKS_PER_SECOND) as i64,
                "Played": played,
                "LastPlayedDate": at_unix.into().map(crate::util::rfc3339),
            }))?;
        Ok(())
    }

    /// Asks the server how to play `item_id` at `quality`, with its own choice of audio and
    /// subtitle tracks: direct play when the source is under its bitrate and this platform opens
    /// it, else a transcode within it.
    pub fn playback_info(
        &self,
        item_id: &str,
        quality: Quality,
    ) -> ApiResult<PlaybackInfoResponse> {
        self.post_playback_info(item_id, quality, None, true)
    }

    /// [`Client::playback_info`] for `source` (from an earlier answer) with the chosen tracks
    /// instead of the server's. Jellyfin only takes a track along with the source it's in. A
    /// bitmap subtitle track is burned in, which makes it a transcode.
    pub fn playback_info_with_tracks(
        &self,
        item_id: &str,
        quality: Quality,
        source: &MediaSourceInfo,
        tracks: Tracks,
    ) -> ApiResult<PlaybackInfoResponse> {
        self.post_playback_info(item_id, quality, Some((&source.id, tracks)), true)
    }

    /// Reopen a direct stream that can't seek. Only accept HLS: a progressive
    /// conversion would refuse the same seek.
    pub fn stream_for_seek(
        &self,
        item: &BaseItem,
        quality: Quality,
        source_id: &str,
        tracks: Tracks,
    ) -> ApiResult<StreamChoice> {
        let info = self.post_playback_info(&item.id, quality, Some((source_id, tracks)), false)?;
        let choice = self.stream_url(item, &info, quality, tracks.audio)?;
        if choice.method != "Transcode" || !crate::player::is_hls(&choice.url) {
            return Err(ApiError::Other(
                "The server couldn't provide a seekable stream.".into(),
            ));
        }
        Ok(choice)
    }

    fn post_playback_info(
        &self,
        item_id: &str,
        quality: Quality,
        picks: Option<(&str, Tracks)>,
        direct: bool,
    ) -> ApiResult<PlaybackInfoResponse> {
        let user = self.user_id()?.to_owned();
        let body = json!({
            "UserId": user,
            "DeviceProfile": profile::device_profile(),
            "MaxStreamingBitrate": quality.max_bitrate(),
            "EnableDirectPlay": direct,
            "EnableDirectStream": direct,
            // On a seek retry, force keyframes at the advertised segment boundaries.
            // Copying a long GOP can put the picture seconds ahead of the HLS clock.
            "AllowVideoStreamCopy": direct,
            "EnableTranscoding": true,
            "AutoOpenLiveStream": true,
        });
        // The server reads the tracks from the query, not the body, and only with their source.
        let mut query = vec![("userId", user)];
        if let Some((source, tracks)) = picks {
            query.push(("mediaSourceId", source.to_owned()));
            if let Some(audio) = tracks.audio {
                query.push(("audioStreamIndex", audio.to_string()));
            }
            if let Some(subtitle) = tracks.subtitle {
                query.push(("subtitleStreamIndex", subtitle.to_string()));
            }
        }
        let query: Vec<(&str, &str)> = query.iter().map(|(k, v)| (*k, v.as_str())).collect();
        self.post(&format!("/Items/{item_id}/PlaybackInfo"), &query, body)
    }

    /// Keep positioning, styles and effects for libass. Older servers may only offer `WebVTT`.
    pub fn subtitle(
        &self,
        item: &str,
        source: &str,
        track: &crate::subtitles::Track,
    ) -> ApiResult<(crate::subtitles::Format, String)> {
        use crate::subtitles::Format;
        let fetch = |format: Format| -> ApiResult<String> {
            let path = format!(
                "/Videos/{}/{}/Subtitles/{}/Stream.{}",
                urlencoding::encode(item),
                urlencoding::encode(source),
                track.index,
                format.extension()
            );
            Ok(self
                .agent
                .get(self.url(&path))
                .header("Authorization", self.auth_header())
                .call()?
                .body_mut()
                .read_to_string()?)
        };
        if track.format.styled()
            && let Ok(script) = fetch(track.format)
            && script
                .lines()
                .any(|l| l.trim().eq_ignore_ascii_case("[Events]"))
        {
            return Ok((track.format, script));
        }
        let fallback = if track.format.styled() {
            Format::ConvertedAss
        } else {
            Format::Vtt
        };
        fetch(fallback).map(|text| (fallback, text))
    }

    pub fn subtitle_font(&self, item: &str, source: &str, index: i32) -> ApiResult<Vec<u8>> {
        let path = format!(
            "/Videos/{}/{}/Attachments/{index}",
            urlencoding::encode(item),
            urlencoding::encode(source)
        );
        Ok(self
            .agent
            .get(self.url(&path))
            .header("Authorization", self.auth_header())
            .call()?
            .body_mut()
            .with_config()
            .limit(32 * 1024 * 1024)
            .read_to_vec()?)
    }

    fn token_query(&self) -> String {
        // Media URLs go to the platform player, which can't always send our headers (HLS segment
        // requests in particular), so the token rides in the query string as Jellyfin's own
        // clients do.
        let token = self.token.as_deref().unwrap_or_default();
        format!(
            "api_key={}&ApiKey={}",
            urlencoding::encode(token),
            urlencoding::encode(token)
        )
    }

    /// The URL to stream `item` from, using the source the server chose. `audio` is the track
    /// `info` was asked for, kept for progress reports.
    pub fn stream_url(
        &self,
        item: &BaseItem,
        info: &PlaybackInfoResponse,
        quality: Quality,
        audio: Option<i32>,
    ) -> ApiResult<StreamChoice> {
        let source = info
            .media_sources
            .first()
            .ok_or_else(|| ApiError::Other("The server offered no playable source".into()))?;
        let session = info.play_session_id.clone().unwrap_or_default();
        if source.supports_direct_play || source.supports_direct_stream {
            let container = source.container.as_deref().unwrap_or("mp4");
            let ext = profile::preferred_ext(container)
                .or_else(|| container.split(',').next())
                .unwrap_or("mp4");
            let kind = if item.is_audio() { "Audio" } else { "Videos" };
            let query = query_string(&[
                ("static", "true"),
                ("mediaSourceId", &source.id),
                ("deviceId", &self.device_id),
                ("playSessionId", &session),
            ]);
            let url = format!(
                "{}/{kind}/{}/stream.{ext}?{query}&{}",
                self.base,
                item.id,
                self.token_query()
            );
            return Ok(StreamChoice {
                url,
                media_source_id: source.id.clone(),
                play_session_id: session,
                method: "DirectPlay",
                audio,
            });
        }
        if let Some(path) = &source.transcoding_url {
            // The server sets the bitrate from MaxStreamingBitrate; the size cap rides along
            // (the width is what Jellyfin sizes by, see `quality`).
            let path = match (quality.cap(), quality.max_width()) {
                (Some((_, height)), Some(width))
                    if !path.to_ascii_lowercase().contains("maxwidth=") =>
                {
                    let sep = if path.contains('?') { '&' } else { '?' };
                    format!("{path}{sep}MaxWidth={width}&MaxHeight={height}")
                }
                _ => path.clone(),
            };
            // The server's URL usually carries the token already; a repeated `ApiKey` is refused.
            let lower = path.to_ascii_lowercase();
            let url = if lower.contains("apikey=") || lower.contains("api_key=") {
                format!("{}{path}", self.base)
            } else {
                let sep = if path.contains('?') { '&' } else { '?' };
                format!("{}{path}{sep}{}", self.base, self.token_query())
            };
            return Ok(StreamChoice {
                url,
                media_source_id: source.id.clone(),
                play_session_id: session,
                method: "Transcode",
                audio,
            });
        }
        Err(ApiError::Other(
            "This item can't be played on this device".into(),
        ))
    }

    /// The URL an offline copy is downloaded from, and the file extension to save it as. A source
    /// this platform opens is downloaded as the original file (every audio track with it) when
    /// `audio` is its default track or unset; anything else is converted by the server into a
    /// container this platform plays, keeping only the audio track at stream index `audio`.
    pub fn download_url(
        &self,
        item: &BaseItem,
        info: &PlaybackInfoResponse,
        quality: Quality,
        audio: Option<i32>,
    ) -> ApiResult<(String, String, Option<u64>)> {
        let source = info
            .media_sources
            .first()
            .ok_or_else(|| ApiError::Other("The server offered no source to download".into()))?;
        let container = source.container.clone().unwrap_or_default();
        let default_audio = audio.is_none_or(|a| Some(a) == source.file_default_audio());
        let keep_original = (quality == Quality::Original && default_audio) || item.is_audio();
        if keep_original && source.supports_direct_play && profile::container_is_local(&container) {
            let ext = profile::preferred_ext(&container)
                .unwrap_or("mp4")
                .to_owned();
            let url = format!(
                "{}/Items/{}/Download?{}",
                self.base,
                item.id,
                self.token_query()
            );
            return Ok((url, ext, source.size));
        }
        let unplayable = || {
            ApiError::Other(
                "This can't be downloaded: it would need converting into a format this device \
                 plays, and it plays none the server makes"
                    .into(),
            )
        };
        if item.is_audio() {
            let (ext, codec) = profile::music_conversion().ok_or_else(unplayable)?;
            let query = query_string(&[
                ("static", "false"),
                ("mediaSourceId", &source.id),
                ("audioCodec", codec),
                ("audioBitRate", "320000"),
                ("deviceId", &self.device_id),
            ]);
            let url = format!(
                "{}/Audio/{}/stream.{ext}?{query}&{}",
                self.base,
                item.id,
                self.token_query()
            );
            return Ok((url, ext.into(), None));
        }
        let conversion = profile::conversion().ok_or_else(unplayable)?;
        let ext = conversion.container;
        let session = uuid::Uuid::new_v4().simple().to_string();
        let mut params = vec![
            ("static", "false".to_owned()),
            ("container", ext.to_owned()),
            ("mediaSourceId", source.id.clone()),
            ("audioCodec", conversion.audio.to_owned()),
            ("deviceId", self.device_id.clone()),
            ("playSessionId", session),
        ];
        if let Some(index) = audio {
            params.push(("audioStreamIndex", index.to_string()));
        }
        // Per-codec limits on what may be copied (`{codec}-{option}`).
        let mut options: Vec<(String, String)> = Vec::new();
        if let (Some((_, height)), Some(width), Some(video)) =
            (quality.cap(), quality.max_width(), quality.video_bitrate())
        {
            // A smaller copy: re-encoded within the cap, to H.264 where it's played.
            params.push(("videoCodec", conversion.video[0].to_owned()));
            params.push(("videoBitRate", video.to_string()));
            params.push(("audioBitRate", quality::AUDIO_BITRATE.to_string()));
            params.push(("maxAudioChannels", "2".to_owned()));
            params.push(("maxWidth", width.to_string()));
            params.push(("maxHeight", height.to_string()));
        } else {
            // The original in a container this platform opens: video in a codec it plays is
            // copied as it is (a remux), and anything that must be re-encoded gets the
            // original's budget. Without a bitrate, Jellyfin re-encodes at a tiny default (an
            // HEVC film came out 416×234), so one is always sent.
            params.push(("videoCodec", conversion.video.join(",")));
            params.push(("videoBitRate", quality::ORIGINAL_BITRATE.to_string()));
            params.push(("audioBitRate", ORIGINAL_AUDIO_BITRATE.to_string()));
            params.push(("AllowVideoStreamCopy", "true".to_owned()));
            params.push(("AllowAudioStreamCopy", "true".to_owned()));
            // Copied only in a range this player shows, as the profile says for direct play:
            // otherwise re-encoded, which tone-maps HDR on a server set up to.
            for codec in &conversion.video {
                options.push((
                    codec_option(codec, "rangetype"),
                    profile::PLAYABLE_RANGES.join(","),
                ));
            }
            // Nor copied deeper than this player's decoders of the codec take, as the profile
            // says for direct play (`openh264dec` takes no High 10).
            for codec in profile::eight_bit_only() {
                if conversion.video.contains(codec) {
                    options.push((codec_option(codec, "videobitdepth"), "8".to_owned()));
                }
            }
        }
        let pairs: Vec<(&str, &str)> = params
            .iter()
            .map(|(k, v)| (*k, v.as_str()))
            .chain(options.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .collect();
        let query = query_string(&pairs);
        let url = format!(
            "{}/Videos/{}/stream.{ext}?{query}&{}",
            self.base,
            item.id,
            self.token_query()
        );
        Ok((url, ext.into(), None))
    }

    /// Opens a streaming GET (downloads, images). Returns the body reader, its length when
    /// known, and whether the server answered a range request.
    /// Opens `url` for reading, from byte `range_from` when given (and the server honours it).
    pub fn open(&self, url: &str, range_from: Option<u64>) -> ApiResult<Opened> {
        let from = range_from.filter(|f| *f > 0);
        let mut req = self
            .stream_agent
            .get(url)
            .header("Authorization", self.auth_header());
        if let Some(from) = from {
            req = req.header("Range", format!("bytes={from}-"));
        }
        // Statuses are checked here, as a 416's `Content-Range` says how big the file is.
        let resp = req.config().http_status_as_error(false).build().call()?;
        let status = resp.status().as_u16();
        let range_total = resp
            .headers()
            .get("content-range")
            .and_then(|v| v.to_str().ok())
            .and_then(content_range_total);
        match status {
            416 if from.is_some() => Ok(Opened::PastEnd { total: range_total }),
            200..=299 => {
                let partial = status == 206;
                let len = resp.body().content_length();
                let total = if partial {
                    range_total.or_else(|| len.zip(from).map(|(l, f)| l + f))
                } else {
                    len
                };
                Ok(Opened::Body(Stream {
                    reader: Box::new(resp.into_body().into_reader()),
                    partial,
                    total,
                }))
            }
            code => Err(ureq::Error::StatusCode(code).into()),
        }
    }

    /// [`Client::open`], for a whole file: no range, so never [`Opened::PastEnd`].
    pub fn open_body(&self, url: &str) -> ApiResult<Stream> {
        match self.open(url, None)? {
            Opened::Body(stream) => Ok(stream),
            Opened::PastEnd { .. } => Err(ApiError::Status(416)),
        }
    }

    pub fn image_url(&self, item_id: &str, tag: &str, max_height: u32) -> String {
        format!(
            "{}/Items/{item_id}/Images/Primary?tag={}&maxHeight={max_height}&quality=90",
            self.base,
            urlencoding::encode(tag)
        )
    }

    /// `item_id`'s first backdrop, scaled to at most `max_width` wide.
    pub fn backdrop_url(&self, item_id: &str, tag: &str, max_width: u32) -> String {
        format!(
            "{}/Items/{item_id}/Images/Backdrop/0?tag={}&maxWidth={max_width}&quality=85",
            self.base,
            urlencoding::encode(tag)
        )
    }

    pub fn report_start(
        &self,
        item_id: &str,
        choice: &StreamChoice,
        position: f64,
    ) -> ApiResult<()> {
        self.report(
            "/Sessions/Playing",
            Self::progress_body(item_id, choice, position, false),
        )
    }

    pub fn report_progress(
        &self,
        item_id: &str,
        choice: &StreamChoice,
        position: f64,
        paused: bool,
    ) -> ApiResult<()> {
        self.report(
            "/Sessions/Playing/Progress",
            Self::progress_body(item_id, choice, position, paused),
        )
    }

    fn report(&self, path: &str, body: serde_json::Value) -> ApiResult<()> {
        self.agent
            .post(self.url(path))
            .config()
            .timeout_global(Some(REPORT_TIMEOUT))
            .build()
            .header("Authorization", self.auth_header())
            .send_json(body)?;
        Ok(())
    }

    pub fn report_stopped(
        &self,
        item_id: &str,
        choice: &StreamChoice,
        position: f64,
    ) -> ApiResult<()> {
        self.post_no_content(
            "/Sessions/Playing/Stopped",
            Self::progress_body(item_id, choice, position, false),
        )
    }

    fn progress_body(
        item_id: &str,
        choice: &StreamChoice,
        position: f64,
        paused: bool,
    ) -> serde_json::Value {
        json!({
            "ItemId": item_id,
            "MediaSourceId": choice.media_source_id,
            "PlaySessionId": choice.play_session_id,
            "PositionTicks": (position.max(0.0) * TICKS_PER_SECOND) as i64,
            "IsPaused": paused,
            "CanSeek": true,
            "PlayMethod": choice.method,
            "AudioStreamIndex": choice.audio,
        })
    }
}

/// The audio and subtitle tracks to ask a source for, by stream index; `None` leaves the
/// server's choice. A subtitle index of -1 asks for none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tracks {
    pub audio: Option<i32>,
    pub subtitle: Option<i32>,
}

/// How an item is being played, kept for progress reports.
#[derive(Clone, Debug)]
pub struct StreamChoice {
    pub url: String,
    pub media_source_id: String,
    pub play_session_id: String,
    /// `DirectPlay`, `Transcode`, or (for downloaded files) `DirectPlay` with no server session.
    pub method: &'static str,
    /// The audio track's stream index, when one was chosen.
    pub audio: Option<i32>,
}

/// This computer's name, as Jellyfin's device list shows it. Looked up once (it may run
/// `hostname`); call `warm_hostname` at startup so the UI thread never waits on it.
pub fn hostname() -> String {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(lookup_hostname).clone()
}

pub fn warm_hostname() {
    crate::util::best_effort(
        "looking up the host name",
        std::thread::Builder::new()
            .name("hostname".into())
            .spawn(|| {
                hostname();
            }),
    );
}

fn lookup_hostname() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            std::process::Command::new("hostname")
                .output()
                .ok()
                .and_then(|o| String::from_utf8(o.stdout).ok())
                .map(|s| s.trim().to_owned())
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Desktop".into())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn reads_the_total_from_content_range() {
        assert_eq!(content_range_total("bytes 0-99/1000"), Some(1000));
        assert_eq!(
            content_range_total("bytes */1881119857"),
            Some(1_881_119_857)
        );
        assert_eq!(content_range_total("bytes 0-99/*"), None);
        assert_eq!(content_range_total("garbage"), None);
    }

    #[test]
    fn normalizes_server_urls() {
        assert_eq!(
            normalize_server_url("jelly.local:8096").as_deref(),
            Some("http://jelly.local:8096")
        );
        assert_eq!(
            normalize_server_url("https://media.example.com/").as_deref(),
            Some("https://media.example.com")
        );
        assert_eq!(
            normalize_server_url("https://media.example.com/web/#/home.html").as_deref(),
            Some("https://media.example.com")
        );
        assert_eq!(
            normalize_server_url("https://example.com/jellyfin/web/").as_deref(),
            Some("https://example.com/jellyfin")
        );
        assert_eq!(
            normalize_server_url("https://example.com/webby").as_deref(),
            Some("https://example.com/webby")
        );
        assert_eq!(normalize_server_url("   "), None);
    }

    #[test]
    fn decodes_camel_case_answers() {
        let info: PublicSystemInfo =
            decode(serde_json::json!({"serverName": "Home", "version": "12.4.0", "id": "abc"}))
                .unwrap();
        assert_eq!(info.server_name, "Home");
        let items: ItemsResult = decode(serde_json::json!({
            "items": [{"id": "1", "name": "A", "type": "Movie", "imageTags": {"primary": "t"}}],
            "totalRecordCount": 1,
        }))
        .unwrap();
        assert_eq!(items.items[0].kind, "Movie");
        assert_eq!(items.items[0].primary_image_tag(), Some("t"));
    }

    #[test]
    fn auth_header_names_the_device_and_token() {
        let c =
            Client::new("http://x".into(), "dev-1".into()).with_session("u".into(), "tok".into());
        let h = c.auth_header();
        assert!(h.starts_with("MediaBrowser Client=\"Jellocal\""));
        assert!(h.contains("DeviceId=\"dev-1\""));
        assert!(h.ends_with("Token=\"tok\""));
    }

    /// Answers each of `answers` (status line and body) to one request in turn, on a local port.
    pub fn serve(answers: Vec<(&'static str, &'static str)>) -> String {
        serve_with_lengths(
            answers
                .into_iter()
                .map(|(status, body)| (status, body, body.len()))
                .collect(),
        )
    }

    pub fn serve_with_lengths(answers: Vec<(&'static str, &'static str, usize)>) -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for (status, body, length) in answers {
                let (mut conn, _) = listener.accept().unwrap();
                // Drain the playback-info POST before closing, or TCP can reset the response.
                let mut reader = BufReader::new(&conn);
                let mut size = 0;
                for line in reader.by_ref().lines() {
                    let line = line.unwrap();
                    if line.is_empty() {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        size = value.trim().parse().unwrap();
                    }
                }
                std::io::copy(&mut reader.take(size), &mut std::io::sink()).unwrap();
                write!(
                    conn,
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
                     Content-Length: {length}\r\nConnection: close\r\n\r\n{body}"
                )
                .unwrap();
            }
        });
        base
    }

    #[test]
    fn episode_downloads_read_every_page_and_skip_folders() {
        let base = serve(vec![
            (
                "200 OK",
                r#"{"Items":[{"Id":"a","Type":"Episode"},{"Id":"s","Type":"Season"}],"TotalRecordCount":3}"#,
            ),
            (
                "200 OK",
                r#"{"Items":[{"Id":"b","Type":"Episode"}],"TotalRecordCount":3}"#,
            ),
        ]);
        let client = Client::new(base, "dev".into()).with_session("u".into(), "tok".into());
        let episodes = client
            .episodes_of(&BaseItem {
                kind: "Series".into(),
                id: "show".into(),
                ..BaseItem::default()
            })
            .unwrap();
        assert_eq!(
            episodes.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
    }

    #[test]
    fn reads_what_an_items_page_shows_and_whats_like_it() {
        let base = serve(vec![
            (
                "200 OK",
                r#"{"id":"e1","name":"Pilot","type":"Episode","taglines":["It begins."],
                   "genres":["Drama"],"studios":[{"name":"HBO","id":"st"}],
                   "officialRating":"TV-MA","communityRating":8.6,
                   "backdropImageTags":[],"parentBackdropItemId":"show","parentBackdropImageTags":["bd"],
                   "people":[{"id":"p","name":"Ann","role":"Kim","type":"Actor","primaryImageTag":"pt"}],
                   "userData":{"playbackPositionTicks":0,"played":false,"unplayedItemCount":2}}"#,
            ),
            (
                "200 OK",
                r#"{"items":[{"id":"m2","name":"Other","type":"Movie"}],"totalRecordCount":1}"#,
            ),
        ]);
        let c = Client::new(base, "dev".into()).with_session("u".into(), "tok".into());
        let item = c.item("e1").unwrap();
        assert_eq!(item.tagline(), Some("It begins."));
        assert_eq!(item.genres, ["Drama"]);
        assert_eq!(item.studios[0].name, "HBO");
        assert_eq!(item.official_rating.as_deref(), Some("TV-MA"));
        assert_eq!(item.community_rating, Some(8.6));
        assert_eq!(
            item.backdrop(),
            Some(("show", "bd")),
            "an episode shows its series' backdrop"
        );
        assert_eq!(item.people[0].primary_image_tag.as_deref(), Some("pt"));
        assert_eq!(item.user_data.unwrap().unplayed_item_count, Some(2));
        let similar = c.similar("e1", 12).unwrap();
        assert_eq!(similar[0].id, "m2");
        assert_eq!(
            c.backdrop_url("show", "bd", 1920),
            format!(
                "{}/Items/show/Images/Backdrop/0?tag=bd&maxWidth=1920&quality=85",
                c.base
            )
        );
    }

    #[test]
    fn a_server_without_media_segments_has_none() {
        let base = serve(vec![("404 Not Found", "")]);
        let c = Client::new(base, "dev".into()).with_session("u".into(), "tok".into());
        assert_eq!(c.media_segments("i1"), Ok(Vec::new()));
    }

    #[test]
    fn reads_chapters_and_segments() {
        let base = serve(vec![
            (
                "200 OK",
                r#"{"id":"i1","name":"Ep","type":"Episode","chapters":[{"startPositionTicks":0,"name":"Start"},{"startPositionTicks":600000000,"name":"Main"}]}"#,
            ),
            (
                "200 OK",
                r#"{"items":[{"id":"s","itemId":"i1","type":"Intro","startTicks":0,"endTicks":450000000}],"totalRecordCount":1,"startIndex":0}"#,
            ),
        ]);
        let c = Client::new(base, "dev".into()).with_session("u".into(), "tok".into());
        let markers = c.markers("i1");
        let chapters = markers.chapters.unwrap();
        assert_eq!(chapters.len(), 2);
        assert_eq!(chapters[1].name.as_deref(), Some("Main"));
        let segments = markers.segments.unwrap();
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].kind, SegmentKind::Intro);
    }

    #[test]
    fn a_failed_segment_request_keeps_the_chapters() {
        let base = serve(vec![
            (
                "200 OK",
                r#"{"Id":"i1","Chapters":[{"StartPositionTicks":0,"Name":"Start"}]}"#,
            ),
            ("500 Internal Server Error", ""),
        ]);
        let c = Client::new(base, "dev".into()).with_session("u".into(), "tok".into());
        let markers = c.markers("i1");
        assert_eq!(markers.chapters.map(|c| c.len()), Some(1));
        assert_eq!(markers.segments, None, "unknown, not none");
    }

    #[test]
    fn direct_play_streams_the_static_file() {
        let c =
            Client::new("http://srv".into(), "dev".into()).with_session("u".into(), "tok".into());
        let item = BaseItem {
            id: "i1".into(),
            kind: "Movie".into(),
            ..Default::default()
        };
        let info = PlaybackInfoResponse {
            media_sources: vec![MediaSourceInfo {
                id: "ms".into(),
                container: Some("mp4".into()),
                supports_direct_play: true,
                ..Default::default()
            }],
            play_session_id: Some("ps".into()),
            error_code: None,
        };
        let choice = c.stream_url(&item, &info, Quality::Original, None).unwrap();
        assert!(
            choice
                .url
                .starts_with("http://srv/Videos/i1/stream.mp4?static=true&mediaSourceId=ms"),
            "{}",
            choice.url
        );
        assert!(choice.url.contains("api_key=tok"));
        assert_eq!(choice.method, "DirectPlay");
        let (dl, ext, _) = c
            .download_url(&item, &info, Quality::Original, None)
            .unwrap();
        assert!(dl.starts_with("http://srv/Items/i1/Download?"));
        assert_eq!(ext, "mp4");
    }

    #[test]
    fn transcodes_use_the_server_url_and_downloads_convert() {
        let c =
            Client::new("http://srv".into(), "dev".into()).with_session("u".into(), "tok".into());
        let item = BaseItem {
            id: "i1".into(),
            kind: "Movie".into(),
            ..Default::default()
        };
        let info = PlaybackInfoResponse {
            media_sources: vec![MediaSourceInfo {
                id: "ms".into(),
                container: Some("avi_unknown".into()),
                supports_transcoding: true,
                transcoding_url: Some("/videos/i1/master.m3u8?MediaSourceId=ms".into()),
                ..Default::default()
            }],
            play_session_id: None,
            error_code: None,
        };
        let choice = c.stream_url(&item, &info, Quality::Original, None).unwrap();
        assert!(
            choice
                .url
                .starts_with("http://srv/videos/i1/master.m3u8?MediaSourceId=ms&api_key=tok"),
            "{}",
            choice.url
        );
        let signed = PlaybackInfoResponse {
            media_sources: vec![MediaSourceInfo {
                transcoding_url: Some("/videos/i1/master.m3u8?ApiKey=srvtok".into()),
                ..info.media_sources[0].clone()
            }],
            ..info.clone()
        };
        assert_eq!(
            c.stream_url(&item, &signed, Quality::Original, None)
                .unwrap()
                .url,
            "http://srv/videos/i1/master.m3u8?ApiKey=srvtok",
            "a token isn't added twice"
        );
        let (dl, ext, size) = c
            .download_url(&item, &info, Quality::Original, None)
            .unwrap();
        assert_eq!(ext, profile::conversion().unwrap().container);
        assert!(dl.contains("static=false"));
        assert_eq!(size, None);
        // An original that has to change container copies H.264/HEVC as it is and never falls
        // back to the server's tiny default bitrate.
        assert!(dl.contains("videoCodec=h264%2Chevc"), "{dl}");
        assert!(dl.contains("videoBitRate=120000000"), "{dl}");
        assert!(dl.contains("AllowVideoStreamCopy=true"), "{dl}");
        // Copied only in a range this player shows.
        let ranges = profile::PLAYABLE_RANGES.join("%2C");
        assert!(dl.contains(&format!("hevc-rangetype={ranges}")), "{dl}");
        for codec in profile::eight_bit_only() {
            // Not copied deeper than this player's decoders take: 10-bit H.264 is re-encoded.
            assert!(dl.contains(&format!("{codec}-videobitdepth=8")), "{dl}");
        }
        assert!(
            !dl.contains("maxWidth") && !dl.contains("maxAudioChannels"),
            "{dl}"
        );
    }

    #[test]
    fn another_audio_track_converts_an_original_download() {
        let c =
            Client::new("http://srv".into(), "dev".into()).with_session("u".into(), "tok".into());
        let item = BaseItem {
            id: "i1".into(),
            kind: "Movie".into(),
            ..Default::default()
        };
        let audio = |index, default| MediaStream {
            index,
            kind: "Audio".into(),
            is_default: default,
            ..Default::default()
        };
        let info = PlaybackInfoResponse {
            media_sources: vec![MediaSourceInfo {
                id: "ms".into(),
                container: Some("mp4".into()),
                supports_direct_play: true,
                media_streams: vec![audio(1, true), audio(2, false)],
                ..Default::default()
            }],
            play_session_id: None,
            error_code: None,
        };
        let (url, _, _) = c
            .download_url(&item, &info, Quality::Original, Some(1))
            .unwrap();
        assert!(
            url.contains("/Download?"),
            "the default track: the file as it is, every track with it: {url}"
        );
        let (url, _, size) = c
            .download_url(&item, &info, Quality::Original, Some(2))
            .unwrap();
        assert!(url.contains("static=false"), "{url}");
        assert!(url.contains("audioStreamIndex=2"), "{url}");
        assert!(url.contains("AllowVideoStreamCopy=true"), "{url}");
        assert_eq!(size, None, "converted");
        let (url, _, _) = c
            .download_url(&item, &info, Quality::Hd720, Some(2))
            .unwrap();
        assert!(url.contains("audioStreamIndex=2"), "{url}");

        let choice = c
            .stream_url(&item, &info, Quality::Original, Some(2))
            .unwrap();
        assert_eq!(choice.audio, Some(2));
        let body = Client::progress_body("i1", &choice, 1.0, false);
        assert_eq!(body["AudioStreamIndex"], 2, "reported to the server");
    }

    #[test]
    fn capped_quality_converts_downloads_and_caps_transcodes() {
        let c =
            Client::new("http://srv".into(), "dev".into()).with_session("u".into(), "tok".into());
        let item = BaseItem {
            id: "i1".into(),
            kind: "Movie".into(),
            ..Default::default()
        };
        let direct = PlaybackInfoResponse {
            media_sources: vec![MediaSourceInfo {
                id: "ms".into(),
                container: Some("mp4".into()),
                supports_direct_play: true,
                ..Default::default()
            }],
            play_session_id: None,
            error_code: None,
        };
        let (url, _, size) = c
            .download_url(&item, &direct, Quality::Hd720, None)
            .unwrap();
        assert!(
            url.contains("static=false"),
            "a capped download is converted: {url}"
        );
        assert!(url.contains("videoBitRate=3808000"), "{url}");
        assert!(url.contains("maxWidth=1280&maxHeight=720"), "{url}");
        assert_eq!(size, None, "a conversion's size isn't known ahead");
        let (original, _, _) = c
            .download_url(&item, &direct, Quality::Original, None)
            .unwrap();
        assert!(
            original.contains("/Download?"),
            "the original is the file: {original}"
        );

        let transcode = PlaybackInfoResponse {
            media_sources: vec![MediaSourceInfo {
                id: "ms".into(),
                transcoding_url: Some(
                    "/videos/i1/master.m3u8?VideoBitrate=4000000&ApiKey=t".into(),
                ),
                ..Default::default()
            }],
            play_session_id: None,
            error_code: None,
        };
        let capped = c
            .stream_url(&item, &transcode, Quality::Hd720, None)
            .unwrap()
            .url;
        assert!(capped.ends_with("&MaxWidth=1280&MaxHeight=720"), "{capped}");
        let original = c
            .stream_url(&item, &transcode, Quality::Original, None)
            .unwrap()
            .url;
        assert!(!original.contains("MaxHeight"), "{original}");
    }
}
