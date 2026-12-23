//! Quitting while a download plays, against a stand-in server: its place is saved and the server
//! hears of it. Skipped where `GStreamer` can't play a WAV file, as on CI's Linux job.

use crate::app::{App, Connection};
use crate::jellyfin::{BaseItem, Client, Quality};
use crate::player::Status;
use crate::store::{DownloadKey, DownloadRecord, Paths, Session, Store};
use crate::util::lock;
use rune::{QuitCleanupStatus, QuitReason, Runtime};
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const STARTED: &str = "POST /Sessions/Playing ";
const PROGRESS: &str = "POST /Sessions/Playing/Progress";
const STOPPED: &str = "POST /Sessions/Playing/Stopped";
/// How far in it is when the app quits.
const PLACE: f64 = 5.0;

/// The request lines and bodies a server was sent.
type Heard = Arc<Mutex<Vec<(String, String)>>>;

/// A server that takes every request and says there's nothing to say, except to those starting
/// with `stuck`, which it leaves waiting.
fn server(stuck: &'static str) -> (String, Heard) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let heard = Heard::default();
    let log = Arc::clone(&heard);
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            let mut socket = socket.unwrap();
            let mut reader = BufReader::new(&socket);
            let (mut request, mut length) = (String::new(), 0);
            reader.read_line(&mut request).unwrap();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() <= 2 {
                    break;
                }
                let line = line.to_ascii_lowercase();
                if let Some(n) = line.strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let wait = request.starts_with(stuck);
            lock(&log).push((request, String::from_utf8(body).unwrap()));
            if wait {
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(10));
                    drop(socket);
                });
                continue;
            }
            write!(
                socket,
                "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
        }
    });
    (base, heard)
}

/// Twenty seconds of silence.
fn wav() -> Vec<u8> {
    const RATE: u32 = 8000;
    let samples = RATE * 20;
    let mut wav = Vec::new();
    wav.extend(b"RIFF");
    wav.extend((36 + samples * 2).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16_u32.to_le_bytes());
    wav.extend([1, 0, 1, 0]);
    wav.extend(RATE.to_le_bytes());
    wav.extend((RATE * 2).to_le_bytes());
    wav.extend([2, 0, 16, 0]);
    wav.extend(b"data");
    wav.extend((samples * 2).to_le_bytes());
    wav.resize(wav.len() + samples as usize * 2, 0);
    wav
}

/// Plays a download `PLACE` in, then hands the app to `quit`; false if it can't play here.
fn while_playing(base: String, quit: impl FnOnce(&mut Runtime<App>, &DownloadKey)) -> bool {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths {
        root: dir.path().to_owned(),
    };
    let store = Store::open(&paths).unwrap();
    store
        .save_session(&Session {
            server_id: "server".into(),
            user_id: "alice".into(),
            ..Session::default()
        })
        .unwrap();
    let rec = DownloadRecord {
        item: BaseItem {
            id: "song".into(),
            server_id: "server".into(),
            name: "Silence".into(),
            kind: "Audio".into(),
            media_type: Some("Audio".into()),
            ..BaseItem::default()
        },
        server_id: "server".into(),
        file: "song.wav".into(),
        size: 1,
        image: None,
        position: 0.0,
        completed_at: 1,
        quality: Quality::Original,
        dir: None,
        played: false,
        position_at: 1,
        pending_sync: false,
        audio: None,
        subtitles: Vec::new(),
        segments: Vec::new(),
    };
    let file = rec.path(&paths);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, wav()).unwrap();
    store.put_download(&rec).unwrap();
    drop(store);

    let size = (1100.0, 720.0);
    let app = rune::App::new(rune::AppSpec {
        poll: Some(crate::poll),
        ..rune::AppSpec::new("Quitting", size, crate::replaced_by_init, crate::ui::view)
    });
    let handle = app.handle();
    let mut rt = crate::stop_on_quit(app)
        .init(move || App::new(paths, handle))
        .headless_runtime(size, rune::Env::default());
    rt.state.client =
        Some(Client::new(base, "test".into()).with_session("alice".into(), "token".into()));
    rt.state.connection = Connection::Online;
    rt.state.volume = 0.0;
    rt.state.play_at(&rec.item, Some(PLACE));
    let since = Instant::now();
    loop {
        let player = &rt.state.playing.as_ref().unwrap().player;
        match player.status() {
            Status::Playing if player.time() >= PLACE => break,
            Status::Failed(why) => {
                eprintln!("skipped: can't play a WAV file here: {why}");
                return false;
            }
            status => assert!(
                since.elapsed() < Duration::from_secs(10),
                "started, not {status:?}"
            ),
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    quit(&mut rt, &rec.key());
    true
}

fn assert_saved(rt: &Runtime<App>, key: &DownloadKey) {
    let store = Store::open(&rt.state.paths).unwrap();
    let saved = store.downloads(&rt.state.paths).unwrap();
    let rec = saved.get(key).unwrap();
    assert!(
        (PLACE..PLACE + 5.0).contains(&rec.position),
        "saved at {}",
        rec.position
    );
}

fn assert_heard(heard: &Heard) {
    let heard = lock(heard).clone();
    let stops: Vec<_> = heard
        .iter()
        .filter(|(request, _)| request.starts_with(STOPPED))
        .collect();
    assert_eq!(stops.len(), 1, "one stop in {heard:?}");
    let body: serde_json::Value = serde_json::from_str(&stops[0].1).unwrap();
    assert!(
        body["PositionTicks"].as_i64().unwrap() >= 50_000_000,
        "where it stopped: {body}"
    );
}

#[test]
fn quitting_saves_the_place_and_tells_the_server() {
    let (base, heard) = server(PROGRESS);
    while_playing(base, |rt, key| {
        rt.request_quit(QuitReason::User);
        assert_saved(rt, key);
        let since = Instant::now();
        while rt.quit_cleanup_status() == QuitCleanupStatus::Waiting {
            assert!(since.elapsed() < Duration::from_secs(10), "it quits");
            rt.frame(0.0);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(rt.quit_cleanup_status(), QuitCleanupStatus::Completed);
        assert_heard(&heard);
    });
}

#[test]
fn the_session_ending_waits_for_the_server_to_hear() {
    let (base, heard) = server(PROGRESS);
    while_playing(base, |rt, key| {
        rt.request_quit(QuitReason::SessionEnd);
        assert_saved(rt, key);
        assert_heard(&heard);
    });
}

#[test]
fn a_server_that_never_answers_only_holds_quitting_up_briefly() {
    let (base, _heard) = server("");
    while_playing(base, |rt, key| {
        rt.request_quit(QuitReason::User);
        assert_saved(rt, key);
        assert_eq!(rt.quit_cleanup_status(), QuitCleanupStatus::Waiting);
        rt.frame(0.0);
        assert!(rt.find("quitting").is_none(), "a quick quit says nothing");
        std::thread::sleep(Duration::from_millis(400));
        rt.frame(0.4);
        rt.frame(0.0);
        assert!(rt.find("quitting").is_some(), "a slow one says why");
        rt.frame(crate::app::QUIT_WAIT.as_secs_f64() + 0.1);
        assert_eq!(rt.quit_cleanup_status(), QuitCleanupStatus::TimedOut);
    });
}

#[test]
fn a_download_started_offline_tells_the_server_of_itself_alone() {
    let (base, heard) = server(PROGRESS);
    while_playing(base, |rt, key| {
        rt.state.playing.as_mut().unwrap().choice = None;
        let mut other = rt.state.downloads.get(key).unwrap().clone();
        other.item.id = "other".into();
        rt.state.downloads.items.insert(other.key(), other);
        lock(&heard).clear();
        // Waits for what's sent.
        rt.request_quit(QuitReason::SessionEnd);
        assert_saved(rt, key);
        let heard = lock(&heard).clone();
        let asked = |id: &str| heard.iter().any(|(request, _)| request.contains(id));
        assert!(asked("song"), "its own place in {heard:?}");
        assert!(!asked("other"), "no other's in {heard:?}");
    });
}

/// Has a progress report sent, which the server leaves waiting.
fn stick_progress(rt: &mut Runtime<App>, heard: &Heard) {
    // Far enough that progress is due.
    rt.state.jump_to(PLACE + 11.0);
    let since = Instant::now();
    while !lock(heard).iter().any(|(r, _)| r.starts_with(PROGRESS)) {
        assert!(since.elapsed() < Duration::from_secs(10), "progress sent");
        rt.frame(0.02);
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn quitting_right_after_a_stop_waits_for_its_report() {
    let (base, heard) = server(PROGRESS);
    while_playing(base, |rt, _| {
        stick_progress(rt, &heard);
        rt.state.stop_playback();
        rt.request_quit(QuitReason::SessionEnd);
        assert_heard(&heard);
    });
}

#[test]
fn a_stuck_progress_report_leaves_time_for_the_stop() {
    let (base, heard) = server(PROGRESS);
    while_playing(base, |rt, _| {
        stick_progress(rt, &heard);
        rt.request_quit(QuitReason::SessionEnd);
        assert_heard(&heard);
    });
}

#[test]
fn a_stuck_start_leaves_time_for_the_stop() {
    let (base, heard) = server(STARTED);
    while_playing(base, |rt, _| {
        rt.request_quit(QuitReason::SessionEnd);
        assert_heard(&heard);
    });
}

#[test]
fn quitting_as_items_follow_each_other_reports_each_in_order() {
    let (base, heard) = server(PROGRESS);
    while_playing(base, |rt, _| {
        stick_progress(rt, &heard);
        let item = rt.state.playing.as_ref().unwrap().item.clone();
        lock(&heard).clear();
        // All of these wait behind the progress, and a seek has more of it sent.
        rt.state.play_at(&item, Some(PLACE));
        rt.state.jump_to(PLACE + 11.0);
        for _ in 0..20 {
            rt.frame(0.02);
            std::thread::sleep(Duration::from_millis(20));
        }
        rt.state.play_at(&item, Some(PLACE));
        rt.request_quit(QuitReason::SessionEnd);
        // Anything late would come now.
        std::thread::sleep(Duration::from_millis(300));
        let heard = lock(&heard).clone();
        let mut reports: Vec<_> = heard
            .iter()
            .filter_map(|(request, _)| {
                [STARTED, PROGRESS, STOPPED]
                    .into_iter()
                    .find(|report| request.starts_with(report))
            })
            .collect();
        // The seek's progress may get its turn before the next item, but only while its own plays.
        assert!(
            !reports.windows(2).any(|two| two == [STOPPED, PROGRESS]),
            "no progress after a stop: {reports:?}"
        );
        reports.retain(|report| *report != PROGRESS);
        assert_eq!(reports, [STOPPED, STARTED, STOPPED, STARTED, STOPPED]);
    });
}
