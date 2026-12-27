//! End-to-end checks against a real Jellyfin server. Skipped unless these are set:
//!
//! - `JELLOCAL_TEST_SERVER`: the server's base URL
//! - `JELLOCAL_TEST_ADMIN_TOKEN`: an administrator token, used to approve the Quick Connect code
//!   as a signed-in device would
//!
//! The server needs at least one movie library. `scripts/test-server.sh` sets one up in Docker.

use crate::downloads::{self, Event};
use crate::jellyfin::browse::{Filters, Sort, Status, View};
use crate::jellyfin::{ApiError, BaseItem, Client, Quality};
use crate::store::{Paths, Session, Store};
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

fn env() -> Option<(String, String)> {
    Some((
        std::env::var("JELLOCAL_TEST_SERVER").ok()?,
        std::env::var("JELLOCAL_TEST_ADMIN_TOKEN").ok()?,
    ))
}

/// Signs in through Quick Connect, approving the code with the admin token.
fn quick_connect(server: &str, admin_token: &str) -> Client {
    let client = Client::new(server.to_owned(), format!("test-{}", uuid::Uuid::new_v4()));
    assert!(client.public_info().is_ok());
    assert!(
        client.quick_connect_enabled().unwrap(),
        "Quick Connect must be enabled on the test server"
    );
    let qc = client.quick_connect_initiate().unwrap();
    assert_eq!(qc.code.len(), 6, "code: {:?}", qc.code);
    assert!(
        !client
            .quick_connect_state(&qc.secret)
            .unwrap()
            .authenticated
    );

    let admin = Client::new(server.to_owned(), "jellocal-test-admin".into())
        .with_session(String::new(), admin_token.to_owned());
    ureq::post(format!("{server}/QuickConnect/Authorize?code={}", qc.code))
        .header("Authorization", admin.auth_header())
        .send_empty()
        .expect("approve code");

    assert!(
        client
            .quick_connect_state(&qc.secret)
            .unwrap()
            .authenticated
    );
    let auth = client.authenticate_with_quick_connect(&qc.secret).unwrap();
    assert_ne!(auth.access_token, "", "Quick Connect gave a token");
    assert!(
        auth.user.policy.is_some(),
        "the user's policy says whether downloads are allowed"
    );
    client.with_session(auth.user.id, auth.access_token)
}

fn find_movies(client: &Client) -> Vec<BaseItem> {
    let views = client.views().unwrap();
    let movies = views
        .iter()
        .find(|v| v.collection_type.as_deref() == Some("movies"))
        .expect("a movies library");
    let res = client.children(movies, &View::default(), 0, 50).unwrap();
    assert_eq!(res.items.len(), res.total_record_count);
    res.items
}

#[test]
fn quick_connect_browse_play_and_download() {
    let Some((server, admin)) = env() else {
        eprintln!("skipped: JELLOCAL_TEST_SERVER / JELLOCAL_TEST_ADMIN_TOKEN not set");
        return;
    };
    let client = quick_connect(&server, &admin);
    let movies = find_movies(&client);
    assert_ne!(movies.len(), 0, "the movie library has items");

    for movie in &movies {
        let info = client.playback_info(&movie.id, Quality::Original).unwrap();
        let choice = client
            .stream_url(movie, &info, Quality::Original, None)
            .unwrap();
        eprintln!(
            "{} ({:?}) -> {} {}",
            movie.name, movie.container, choice.method, choice.url
        );
        // The stream URL must be fetchable with just the token in its query string, as the
        // platform player fetches it without our headers.
        let resp = ureq::get(&choice.url)
            .header("Range", "bytes=0-1023")
            .call()
            .expect("stream url answers");
        assert!(resp.status().is_success(), "status {}", resp.status());
        client.report_start(&movie.id, &choice, 0.0).unwrap();
        client
            .report_progress(&movie.id, &choice, 1.0, false)
            .unwrap();
        client.report_stopped(&movie.id, &choice, 1.0).unwrap();
    }

    // Download every movie into a scratch data directory.
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths {
        root: dir.path().to_path_buf(),
    };
    let store = test_store(&paths);
    for movie in &movies {
        let events = Mutex::new(Vec::new());
        downloads::run(
            &downloads::Request {
                client: &client,
                paths: &paths,
                dir: &paths.media_dir(),
                server_id: "server",
                item: movie,
                quality: Quality::Original,
                audio: None,
                language: None,
            },
            &AtomicBool::new(false),
            &|e| events.lock().unwrap().push(e),
        );
        let events = events.into_inner().unwrap();
        let Some(Event::Finished(record)) = events.last().cloned() else {
            panic!("{}: {:?}", movie.name, events.last())
        };
        let file = record.path(&paths);
        let size = std::fs::metadata(&file).unwrap().len();
        eprintln!(
            "downloaded {} -> {} ({size} bytes)",
            movie.name, record.file
        );
        assert!(size > 1000);
        assert_eq!(record.size, size);
        assert!(
            record.image.is_some(),
            "the poster is kept with the download"
        );
        // Chapters and segments go with the download, as the server has them (a server before
        // 10.10 has no segments, which isn't an error).
        let markers = client.markers(&movie.id);
        let (chapters, segments) = (markers.chapters.unwrap(), markers.segments.unwrap());
        eprintln!(
            "{}: {} chapters, {} segments",
            movie.name,
            chapters.len(),
            segments.len()
        );
        assert_eq!(record.item.chapters, chapters);
        assert_eq!(record.segments, segments);
        store.put_download(&record).unwrap();
    }
    let reloaded = store.downloads(&paths).unwrap();
    assert_eq!(reloaded.items.len(), movies.len());

    // Offline: a client pointed at a dead address reports Unreachable, which drives offline mode,
    // while the downloads stay playable from disk.
    let dead =
        Client::new("http://127.0.0.1:9".into(), "x".into()).with_session("u".into(), "t".into());
    assert!(matches!(dead.views(), Err(ApiError::Unreachable(_))));
    for movie in &movies {
        assert!(
            reloaded
                .local_path(&paths, &crate::store::DownloadKey::new("server", &movie.id))
                .is_some()
        );
    }

    client.logout().unwrap();
    assert!(matches!(client.views(), Err(ApiError::Unauthorized)));
}

/// A capped quality transcodes a stream within its bitrate and height, and converts a download
/// to it. Skipped unless the test server is configured (see the top of this file).
#[test]
fn capped_quality_transcodes_streams_and_downloads() {
    let Some((server, admin)) = env() else {
        eprintln!("skipped: JELLOCAL_TEST_SERVER / JELLOCAL_TEST_ADMIN_TOKEN not set");
        return;
    };
    let client = quick_connect(&server, &admin);
    let movies = find_movies(&client);
    // The MP4 plays directly at the original quality, so a cap is what makes it transcode.
    let movie = movies
        .iter()
        .find(|m| m.name.starts_with("Test Pattern"))
        .expect("the test MP4");

    let original = client.playback_info(&movie.id, Quality::Original).unwrap();
    let choice = client
        .stream_url(movie, &original, Quality::Original, None)
        .unwrap();
    assert_eq!(choice.method, "DirectPlay", "the original plays as it is");

    let capped = client.playback_info(&movie.id, Quality::Sd480).unwrap();
    let choice = client
        .stream_url(movie, &capped, Quality::Sd480, None)
        .unwrap();
    eprintln!(
        "480p stream: {}",
        choice.url.split("ApiKey").next().unwrap_or_default()
    );
    assert_eq!(
        choice.method, "Transcode",
        "over the cap, the server transcodes"
    );
    assert!(
        choice.url.contains("MaxWidth=854&MaxHeight=480"),
        "{}",
        choice.url
    );
    let playlist = ureq::get(&choice.url)
        .call()
        .unwrap()
        .body_mut()
        .read_to_string()
        .unwrap();
    assert!(
        playlist.contains("RESOLUTION=85"),
        "the playlist is 480p: {playlist}"
    );
    let bitrate: u64 = choice
        .url
        .split(['?', '&'])
        .find_map(|p| p.strip_prefix("VideoBitrate="))
        .and_then(|v| v.parse().ok())
        .expect("a video bitrate");
    assert!(bitrate <= 1_500_000, "within the cap: {bitrate}");
    let resp = ureq::get(&choice.url).call().expect("the stream answers");
    assert!(resp.status().is_success());

    let dir = tempfile::tempdir().unwrap();
    let paths = Paths {
        root: dir.path().to_path_buf(),
    };
    let events = Mutex::new(Vec::new());
    downloads::run(
        &downloads::Request {
            client: &client,
            paths: &paths,
            dir: &paths.media_dir(),
            server_id: "server",
            item: movie,
            quality: Quality::Sd360,
            audio: None,
            language: None,
        },
        &AtomicBool::new(false),
        &|e| {
            events.lock().unwrap().push(e);
        },
    );
    let events = events.into_inner().unwrap();
    let Some(Event::Finished(record)) = events.last().cloned() else {
        panic!("{:?}", events.last())
    };
    assert_eq!(record.quality, Quality::Sd360);
    let file = record.path(&paths);
    eprintln!("360p download: {} bytes at {}", record.size, file.display());
    println!("JELLOCAL_360P_FILE={}", file.display());
    // Keep it for inspection (ffprobe) after the test.
    std::fs::copy(
        &file,
        std::env::temp_dir().join(format!(
            "jellocal-360p.{}",
            file.extension().unwrap().to_string_lossy()
        )),
    )
    .unwrap();
    client.logout().unwrap();
}

pub fn with_original_stream(test: impl FnOnce(&mut rune::Runtime<crate::app::App>)) {
    use crate::app::{App, Connection};
    use std::time::{Duration, Instant};

    let Some((server, admin)) = env() else { return };
    let client = quick_connect(&server, &admin);
    let movie = find_movies(&client)
        .into_iter()
        .find(|m| m.name.starts_with("Test Pattern"))
        .expect("the 60 s test MP4");
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths {
        root: dir.path().to_owned(),
    };
    let size = (1100.0, 720.0);
    let app = rune::App::new(rune::AppSpec {
        poll: Some(crate::poll),
        on_key: Some(crate::ui::on_key),
        ..rune::AppSpec::new("Playback", size, crate::replaced_by_init, crate::ui::view)
    });
    let handle = app.handle();
    let mut rt = app
        .init(move || App::new(paths, handle))
        .headless_runtime(size, rune::Env::default());
    rt.state.client = Some(client.clone());
    rt.state.session = Some(Session {
        server_id: movie.server_id.clone(),
        ..Session::default()
    });
    rt.state.connection = Connection::Online;
    rt.state.settings.stream_quality = Quality::Original;
    rt.state.volume = 0.0;
    rt.state.play_at(&movie, Some(0.0));
    let started = Instant::now();
    while !rt
        .state
        .playing
        .as_ref()
        .is_some_and(|np| np.player.is_playing() && np.player.frame_id().is_some())
    {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "started playback"
        );
        rt.frame(0.02);
        std::thread::sleep(Duration::from_millis(20));
    }
    rt.frame(0.02);
    rt.settle_all();
    test(&mut rt);
    drop(rt);
    client.logout().unwrap();
}

/// Exercise the actual slider, including the frame between pointer down and release.
#[test]
fn clicking_the_timeline_of_an_original_stream() {
    with_original_stream(|rt| {
        let [x, y, w, h] = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("player/scrub"))
            .expect("scrub bar")
            .rect;
        let (x, y) = (x + w / 2.0, y + h / 2.0);
        rt.pointer_down(x, y);
        rt.frame(0.02);
        let np = rt.state.playing.as_ref().unwrap();
        assert_eq!(np.choice.as_ref().unwrap().method, "DirectPlay");
        assert!(
            (np.scrub.unwrap() - 30.0).abs() < 0.1,
            "preview the midpoint"
        );
        assert!(
            np.player.time() < 5.0,
            "pointer down leaves the stream alone"
        );
        rt.pointer_up(x, y);
        rt.frame(0.02);
        let np = rt.state.playing.as_ref().unwrap();
        assert_eq!(np.scrub, None);
        assert_plays_from(&np.player, 30.0);

        let back = np.player.time() - 10.0;
        rt.key(rune::KeyEvent {
            key: rune::Key::Left,
            mods: rune::Mods::default(),
        });
        rt.frame(0.02);
        assert_plays_from(&rt.state.playing.as_ref().unwrap().player, back);

        // A drag previews each position, then issues one exact seek on release.
        rt.pointer_down(x, y);
        rt.pointer_move(w.mul_add(0.1, x), y);
        rt.frame(0.02);
        let release = w.mul_add(0.25, x);
        rt.pointer_move(release, y);
        rt.frame(0.02);
        let np = rt.state.playing.as_ref().unwrap();
        let target = np.scrub.unwrap();
        assert!((44.0..47.0).contains(&target), "dragged past the midpoint");
        assert!(np.player.time() < 25.0, "no intermediate seeks");
        rt.pointer_up(release, y);
        rt.frame(0.02);
        assert_plays_from(&rt.state.playing.as_ref().unwrap().player, target);
    });
}

/// A stream the server converts can be scrubbed: it comes as HLS, which the player seeks in, where
/// a progressive conversion refuses every seek. Needs `GStreamer`'s HLS and MPEG-TS demuxers.
#[test]
fn a_converted_stream_can_be_scrubbed() {
    let Some((server, admin)) = env() else {
        eprintln!("skipped: JELLOCAL_TEST_SERVER / JELLOCAL_TEST_ADMIN_TOKEN not set");
        return;
    };
    if !crate::player::formats::installed().hls {
        eprintln!("skipped: GStreamer's HLS or MPEG-TS demuxer isn't installed");
        return;
    }
    let client = quick_connect(&server, &admin);
    let movies = find_movies(&client);
    // 60 seconds long; a cap is what makes the server convert it.
    let movie = movies
        .iter()
        .find(|m| m.name.starts_with("Test Pattern"))
        .expect("the test MP4");
    let info = client.playback_info(&movie.id, Quality::Sd480).unwrap();
    let choice = client
        .stream_url(movie, &info, Quality::Sd480, None)
        .unwrap();
    assert_eq!(choice.method, "Transcode");
    // The path alone: the query carries the session's token.
    let path = choice.url.split('?').next().unwrap_or_default();
    assert!(path.ends_with("master.m3u8"), "HLS: {path}");

    check_seek(choice.url);

    // At Original this MP4 plays directly. If a proxy prevents seeking, the retry must
    // offer HLS even though the same file is within the player's bitrate and codec limits.
    let original = client.playback_info(&movie.id, Quality::Original).unwrap();
    let direct = client
        .stream_url(movie, &original, Quality::Original, None)
        .unwrap();
    assert_eq!(direct.method, "DirectPlay");

    let fallback = client
        .stream_for_seek(
            movie,
            Quality::Original,
            &direct.media_source_id,
            crate::jellyfin::Tracks {
                audio: direct.audio,
                subtitle: Some(-1),
            },
        )
        .unwrap();
    assert_eq!(fallback.method, "Transcode");
    // With copied video, the test file's keyframes are 8.33 s apart while
    // Jellyfin advertises 6 s segments: the clock says 30 s over a 41.67 s frame.
    assert!(crate::player::is_hls(&fallback.url));
    assert!(
        fallback
            .url
            .to_ascii_lowercase()
            .contains("allowvideostreamcopy=false"),
        "encode keyframes at the playlist boundaries"
    );
    client.logout().unwrap();
}

fn check_seek(url: String) {
    use crate::player::{MediaPlayer, Source, Status as Playing};
    use std::time::{Duration, Instant};
    let player = MediaPlayer::open(&Source::Url(url), false, 0.0, None);
    player.set_muted(true);
    let started = Instant::now();
    while player.status() != Playing::Playing {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "{:?}",
            player.status()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    // Even several seeks in quick succession must leave the last one in effect.
    for at in [10.0, 20.0, 30.0] {
        player.seek_fast(at);
        std::thread::sleep(Duration::from_millis(16));
    }
    player.seek(40.0);
    assert_plays_from(&player, 40.0);
}

fn assert_plays_from(player: &crate::player::MediaPlayer, target: f64) {
    use std::time::{Duration, Instant};
    // While a seek is in flight, time() can return its target. Wait for the clock to advance.
    let landing = Instant::now();
    let previous = player.frame_id();
    let mut last = player.time();
    let at = loop {
        std::thread::sleep(Duration::from_millis(100));
        let now = player.time();
        if player.frame_id().is_some_and(|id| Some(id) != previous)
            && (now - last).abs() > 0.01
            && (now - target).abs() > 0.01
        {
            break now;
        }
        assert!(
            landing.elapsed() < Duration::from_secs(10),
            "stuck at {now}"
        );
        last = now;
    };
    assert!(
        (target..target + 1.0).contains(&at),
        "plays on from {target} s, not {at}"
    );
    assert!(player.is_playing(), "playing after the seek");
    let duration = player.duration().expect("the stream knows its length");
    assert!((59.0..61.0).contains(&duration), "{duration}");
}

/// An item's audio tracks are listed, another one is streamed on request (directly where the
/// player switches tracks itself, else by the server), and a download keeps the one chosen.
/// Skipped unless the test server is configured (see the top of this file).
#[test]
fn audio_tracks_stream_and_download() {
    use crate::jellyfin::audio;
    let Some((server, admin)) = env() else {
        eprintln!("skipped: JELLOCAL_TEST_SERVER / JELLOCAL_TEST_ADMIN_TOKEN not set");
        return;
    };
    let client = quick_connect(&server, &admin);
    let Some(movie) = find_movies(&client)
        .into_iter()
        .find(|m| m.name.contains("Two Voices"))
    else {
        eprintln!("skipped: the server has no \"Two Voices\" sample (scripts/test-server.sh)");
        return;
    };
    let details = client.item(&movie.id).unwrap();
    let source = details.media_sources.first().expect("a media source");
    let tracks = audio::tracks(source);
    let labels: Vec<&str> = tracks.iter().map(|t| t.label.as_str()).collect();
    eprintln!("tracks: {labels:?}");
    assert_eq!(tracks.len(), 3, "{labels:?}");
    assert!(labels[2].starts_with("French · AAC"), "{labels:?}");
    let default = source.file_default_audio().expect("a default track");
    let french = audio::pick(source, Some("fra")).expect("the French track");
    assert_ne!(french, default);

    let info = client.playback_info(&movie.id, Quality::Original).unwrap();
    let choice = client
        .stream_url(&movie, &info, Quality::Original, None)
        .unwrap();
    assert_eq!(
        choice.method, "DirectPlay",
        "the default track plays as it is"
    );

    let info = client
        .playback_info_with_tracks(
            &movie.id,
            Quality::Original,
            &info.media_sources[0],
            crate::jellyfin::Tracks {
                audio: Some(french),
                subtitle: None,
            },
        )
        .unwrap();
    let choice = client
        .stream_url(&movie, &info, Quality::Original, Some(french))
        .unwrap();
    eprintln!(
        "French: {} {}",
        choice.method,
        choice.url.split("ApiKey").next().unwrap_or_default()
    );
    assert_eq!(
        choice.method, "DirectPlay",
        "GStreamer switches in the file"
    );
    let resp = ureq::get(&choice.url).call().expect("the stream answers");
    assert!(resp.status().is_success());
    client.report_start(&movie.id, &choice, 0.0).unwrap();
    client.report_stopped(&movie.id, &choice, 1.0).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let paths = Paths {
        root: dir.path().to_path_buf(),
    };
    // The last two start before the item's tracks are known: the preferred language picks
    // one, else the server's default.
    for (audio, language, converted) in [
        (Some(default), None, false),
        (Some(french), None, true),
        (None, Some("fre"), true),
        (None, None, false),
    ] {
        let events = Mutex::new(Vec::new());
        downloads::run(
            &downloads::Request {
                client: &client,
                paths: &paths,
                dir: &paths.media_dir(),
                server_id: "server",
                item: &details,
                quality: Quality::Original,
                audio,
                language,
            },
            &AtomicBool::new(false),
            &|e| events.lock().unwrap().push(e),
        );
        let events = events.into_inner().unwrap();
        let Some(Event::Finished(record)) = events.last().cloned() else {
            panic!("{:?}", events.last())
        };
        let json = serde_json::to_string(&record.item).unwrap();
        assert!(
            !json.contains("TranscodingUrl") && !json.contains("ApiKey"),
            "no token in the saved record: {json}"
        );
        let kept = record.item.media_sources[0].audio_streams().len();
        let file = record.path(&paths);
        eprintln!("audio {audio:?}: {} keeps {kept} track(s)", file.display());
        let kept_track = if converted { french } else { default };
        assert_eq!(record.audio, Some(audio.unwrap_or(kept_track)));
        if converted {
            assert_eq!(kept, 1, "the conversion keeps the chosen track");
            assert_eq!(
                record.item.media_sources[0].file_default_audio(),
                Some(french)
            );
            // Kept for inspection (ffprobe) after the test.
            std::fs::copy(
                &file,
                std::env::temp_dir().join(format!(
                    "jellocal-french.{}",
                    file.extension().unwrap().to_string_lossy()
                )),
            )
            .unwrap();
        } else {
            assert_eq!(kept, 3, "the original file keeps every track");
        }
        std::fs::remove_file(file).unwrap();
    }
    client.logout().unwrap();
}

/// Text subtitles keep their script or arrive as `WebVTT` with a download. A bitmap track makes the
/// stream a transcode with it burned in. Skipped unless the test server is configured (see the
/// top of this file) and has the subtitled sample `scripts/test-server.sh` makes.
#[test]
fn subtitles_stream_burn_in_and_download() {
    use crate::jellyfin::Tracks;
    use crate::subtitles::{self, Cues, Preference};
    let Some((server, admin)) = env() else {
        eprintln!("skipped: JELLOCAL_TEST_SERVER / JELLOCAL_TEST_ADMIN_TOKEN not set");
        return;
    };
    let client = quick_connect(&server, &admin);
    let Some(movie) = find_movies(&client)
        .into_iter()
        .find(|m| m.name.contains("Subtitled"))
    else {
        eprintln!("skipped: no subtitled sample (re-create the test server)");
        return;
    };

    let info = client.playback_info(&movie.id, Quality::Original).unwrap();
    let source = &info.media_sources[0];
    let tracks = subtitles::tracks(source);
    eprintln!("tracks: {tracks:#?}");
    let english = tracks
        .iter()
        .find(|t| t.language.as_deref() == Some("eng"))
        .expect("the embedded English track");
    let german = tracks
        .iter()
        .find(|t| t.language.as_deref() == Some("deu"))
        .expect("the external German file");
    let italian = tracks
        .iter()
        .find(|t| t.language.as_deref() == Some("ita"))
        .expect("the external SSA file (rerun scripts/test-server.sh)");
    let french = tracks
        .iter()
        .find(|t| t.language.as_deref() == Some("fra"))
        .expect("the PGS track");
    assert!(english.text && german.text && !french.text);
    assert_eq!(
        Preference::Language("eng".into()).choose(&tracks),
        Some(english.index)
    );

    for (track, line) in [
        (english, "English line one"),
        (german, "Deutsche Zeile one"),
    ] {
        let (format, vtt) = client.subtitle(&movie.id, &source.id, track).unwrap();
        let cues = Cues::parse(format, &vtt);
        assert_eq!(cues.text_at(2.0).as_deref(), Some(line), "{vtt}");
        assert_eq!(
            cues.text_at(12.0).as_deref(),
            Some(line.replace("one", "two").as_str())
        );
    }

    let (format, script) = client.subtitle(&movie.id, &source.id, italian).unwrap();
    assert_eq!(format, subtitles::Format::Ssa);
    assert!(script.contains("Style: Sign,") && script.contains(",Sign,,0,0,0,,Cartello"));

    let pick = |subtitle| Tracks {
        audio: None,
        subtitle: Some(subtitle),
    };
    let burned = client
        .playback_info_with_tracks(&movie.id, Quality::Original, source, pick(french.index))
        .unwrap();
    let choice = client
        .stream_url(&movie, &burned, Quality::Original, None)
        .unwrap();
    eprintln!(
        "burned in: {}",
        choice.url.split("ApiKey").next().unwrap_or_default()
    );
    assert_eq!(choice.method, "Transcode", "a bitmap track is burned in");
    assert!(
        choice
            .url
            .contains(&format!("SubtitleStreamIndex={}", french.index))
            && choice.url.contains("SubtitleMethod=Encode"),
        "{}",
        choice.url
    );
    println!("JELLOCAL_BURNED_URL={}", choice.url);
    // None (-1) burns nothing in, whatever the server's default.
    let none = client
        .playback_info_with_tracks(&movie.id, Quality::Original, source, pick(-1))
        .unwrap();
    let choice = client
        .stream_url(&movie, &none, Quality::Original, None)
        .unwrap();
    assert!(
        !choice.url.contains("SubtitleStreamIndex="),
        "{}",
        choice.url
    );

    let dir = tempfile::tempdir().unwrap();
    let paths = Paths {
        root: dir.path().to_path_buf(),
    };
    let events = Mutex::new(Vec::new());
    downloads::run(
        &downloads::Request {
            client: &client,
            paths: &paths,
            dir: &paths.media_dir(),
            server_id: "server",
            item: &movie,
            quality: Quality::Original,
            audio: None,
            language: None,
        },
        &AtomicBool::new(false),
        &|e| events.lock().unwrap().push(e),
    );
    let events = events.into_inner().unwrap();
    let Some(Event::Finished(record)) = events.last().cloned() else {
        panic!("{:?}", events.last())
    };
    let saved: Vec<_> = record.subtitles.iter().map(|t| t.index).collect();
    assert_eq!(
        saved,
        tracks
            .iter()
            .filter(|t| t.text)
            .map(|t| t.index)
            .collect::<Vec<_>>(),
        "the text tracks are kept"
    );
    for track in &record.subtitles {
        let file = record.dir(&paths).join(track.file.as_deref().unwrap());
        let text = std::fs::read_to_string(&file).unwrap();
        if track.index == italian.index {
            assert_eq!(track.format, format);
            assert_eq!(text, script);
            continue;
        }
        let cues = Cues::parse(track.format, &text);
        assert!(cues.text_at(2.0).is_some(), "{}", file.display());
    }
    let store = test_store(&paths);
    store.put_download(&record).unwrap();
    let mut index = store.downloads(&paths).unwrap();
    index.remove(&paths, &store, &record.key()).unwrap();
    for name in record.files() {
        assert!(
            !record.dir(&paths).join(&name).exists(),
            "{name} is deleted"
        );
    }
    client.logout().unwrap();
}

/// A database in `paths` that knows the server the downloads here say they're from.
fn test_store(paths: &Paths) -> Store {
    let store = Store::open(paths).unwrap();
    store
        .save_session(&Session {
            server_id: "server".into(),
            ..Session::default()
        })
        .unwrap();
    store
}

/// The first library of `collection_type`, and its items.
fn library(client: &Client, collection_type: &str) -> Vec<BaseItem> {
    let views = client.views().unwrap();
    let view = views
        .iter()
        .find(|v| v.collection_type.as_deref() == Some(collection_type))
        .unwrap_or_else(|| panic!("a {collection_type} library"));
    client
        .children(view, &View::default(), 0, 50)
        .unwrap()
        .items
}

/// What plays next runs through a series across its seasons and through an album; leaving an
/// episode at the credits marks it played. Skipped unless the test server is configured (see
/// the top of this file).
#[test]
fn next_episode_and_track() {
    let Some((server, admin)) = env() else {
        eprintln!("skipped: JELLOCAL_TEST_SERVER / JELLOCAL_TEST_ADMIN_TOKEN not set");
        return;
    };
    let client = quick_connect(&server, &admin);

    // The server's metadata lookup may rename the show, so it's found by what it is.
    let show = library(&client, "tvshows")
        .into_iter()
        .find(|s| s.kind == "Series")
        .expect("the test show");
    let season_one = client
        .children(&show, &View::default(), 0, 10)
        .unwrap()
        .items;
    let season_one = season_one
        .iter()
        .find(|s| s.index_number == Some(1))
        .expect("season 1");
    let episodes = client
        .children(season_one, &View::default(), 0, 10)
        .unwrap()
        .items;
    let last_of_season = episodes
        .iter()
        .find(|e| e.index_number == Some(2))
        .expect("S01E02");
    let sequence = client.sequence(last_of_season).unwrap();
    let order: Vec<_> = sequence
        .iter()
        .map(|e| (e.parent_index_number, e.index_number))
        .collect();
    assert_eq!(
        order,
        [(Some(1), Some(1)), (Some(1), Some(2)), (Some(2), Some(1))],
        "every episode, in order"
    );
    let (previous, next) = crate::queue::adjacent(&sequence, &last_of_season.id, |_| true);
    assert_eq!(previous.and_then(|e| e.index_number), Some(1));
    let next = next.expect("a next episode");
    assert_eq!(
        (next.parent_index_number, next.index_number),
        (Some(2), Some(1)),
        "the next season's first"
    );
    assert!(
        next.primary_image_tag().is_some(),
        "with a poster for the card"
    );
    // This server has no credits marked (no plugin), and says so without an error.
    assert_eq!(
        client.media_segments(&last_of_season.id).unwrap(),
        Vec::new()
    );

    // Left at the credits: the stop is reported where it was, then the episode marked played.
    // (Jellyfin marks anything under five minutes played on any stop, so it's first unmarked
    // here to see the explicit mark do it.)
    let info = client
        .playback_info(&last_of_season.id, Quality::Original)
        .unwrap();
    let choice = client
        .stream_url(last_of_season, &info, Quality::Original, None)
        .unwrap();
    client
        .report_start(&last_of_season.id, &choice, 0.0)
        .unwrap();
    client
        .report_stopped(&last_of_season.id, &choice, 20.0)
        .unwrap();
    let now = crate::store::now_secs();
    client
        .set_user_data(&last_of_season.id, 20.0, false, now)
        .unwrap();
    let before = client
        .user_data(std::slice::from_ref(&last_of_season.id))
        .unwrap();
    assert!(!before[0].user_data.as_ref().unwrap().played);
    let resume = client.resume(crate::app::RESUME_LIMIT).unwrap();
    let started = resume
        .first()
        .expect("left partway, it's in Continue watching");
    assert_eq!(started.id, last_of_season.id, "the latest first");
    assert!(
        started.resume_seconds().is_some_and(|s| s > 19.0),
        "with where it was left, for the card's bar"
    );
    client
        .set_user_data(&last_of_season.id, 0.0, true, now)
        .unwrap();
    let after = client
        .user_data(std::slice::from_ref(&last_of_season.id))
        .unwrap();
    let data = after[0].user_data.clone().unwrap();
    assert!(data.played, "marked played");
    assert_eq!(data.playback_position_ticks, 0, "and starts over next time");
    assert!(
        client
            .resume(crate::app::RESUME_LIMIT)
            .unwrap()
            .iter()
            .all(|i| i.id != last_of_season.id),
        "finished, it leaves Continue watching"
    );
    // Left partway again, then marked unwatched, as Home's menu does.
    client
        .set_user_data(&last_of_season.id, 20.0, false, now)
        .unwrap();
    client
        .set_user_data(&last_of_season.id, 0.0, false, None)
        .unwrap();
    let after = client
        .user_data(std::slice::from_ref(&last_of_season.id))
        .unwrap();
    assert!(!after[0].played(), "marked unwatched");
    let last_played = after[0]
        .user_data
        .as_ref()
        .and_then(|u| u.last_played_date.as_deref())
        .and_then(crate::util::parse_rfc3339);
    assert_eq!(last_played, Some(now), "and still last played when it was");
    assert!(
        client
            .resume(crate::app::RESUME_LIMIT)
            .unwrap()
            .iter()
            .all(|i| i.id != last_of_season.id),
        "at its start, it's out of Continue watching"
    );

    let album = library(&client, "music")
        .into_iter()
        .find(|a| a.name == "Test Album")
        .expect("the test album");
    let tracks = client
        .children(&album, &View::default(), 0, 10)
        .unwrap()
        .items;
    let first = tracks
        .iter()
        .find(|t| t.index_number == Some(1))
        .expect("track 1");
    assert_eq!(
        first.album_id.as_deref(),
        Some(album.id.as_str()),
        "a track knows its album"
    );
    let sequence = client.sequence(first).unwrap();
    let names: Vec<_> = sequence.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["First", "Second", "Third"]);
    let (_, next) = crate::queue::adjacent(&sequence, &first.id, |_| true);
    assert_eq!(next.map(|t| t.name.as_str()), Some("Second"));

    client.logout().unwrap();
}

/// A library sorts and filters on the server, and pages through the result. Skipped unless the
/// test server is configured (see the top of this file).
#[test]
fn sorts_and_filters_a_library() {
    let Some((server, admin)) = env() else {
        eprintln!("skipped: JELLOCAL_TEST_SERVER / JELLOCAL_TEST_ADMIN_TOKEN not set");
        return;
    };
    let client = quick_connect(&server, &admin);
    let views = client.views().unwrap();
    let movies = views
        .iter()
        .find(|v| v.collection_type.as_deref() == Some("movies"))
        .expect("a movies library");
    let list = |view: &View, start, limit| client.children(movies, view, start, limit).unwrap();
    let names = |items: &[BaseItem]| items.iter().map(|i| i.name.clone()).collect::<Vec<_>>();

    let by_name = list(&View::default(), 0, 50).items;
    let mut descending = View {
        descending: true,
        ..View::default()
    };
    let mut reversed = names(&list(&descending, 0, 50).items);
    reversed.reverse();
    assert_eq!(reversed, names(&by_name), "Z to A is A to Z backwards");

    descending.choose_sort(Sort::Year);
    let newest = list(&descending, 0, 50).items;
    let years: Vec<_> = newest.iter().map(|m| m.production_year).collect();
    assert!(years.is_sorted_by(|a, b| a >= b), "newest first: {years:?}");

    // Paging a filtered list goes on where the first page stopped.
    let options = client.filter_options(movies).unwrap();
    let year = *options.years.iter().max().expect("the movies have years");
    let filtered = View {
        filters: Filters {
            years: [year].into(),
            ..Filters::default()
        },
        ..View::default()
    };
    let all = list(&filtered, 0, 50);
    assert!(all.total_record_count >= 1);
    assert!(all.items.iter().all(|m| m.production_year == Some(year)));
    let mut paged = list(&filtered, 0, 1).items;
    paged.extend(list(&filtered, 1, 50).items);
    assert_eq!(names(&paged), names(&all.items));

    // A random order is drawn once, and its pages, asked for by id, cover every item once.
    let random = View {
        sort: Sort::Random,
        ..View::default()
    };
    let order = client.shuffled_ids(movies, &random).unwrap();
    let mut seen = Vec::new();
    for chunk in order.chunks(2) {
        let page = client.items_in_order(chunk).unwrap();
        let ids: Vec<_> = page.iter().map(|m| m.id.clone()).collect();
        assert_eq!(ids, chunk, "a page keeps the order drawn");
        seen.extend(ids);
    }
    let mut sorted = seen.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), by_name.len(), "every movie once: {seen:?}");

    // Shows sort by when an episode was last played.
    let shows = views
        .iter()
        .find(|v| v.collection_type.as_deref() == Some("tvshows"))
        .expect("a shows library");
    let mut played = View::default();
    played.choose_sort(Sort::DatePlayed);
    assert!(client.children(shows, &played, 0, 50).is_ok());

    // Nothing is unplayed and played at once; an empty answer is a list, not an error.
    let unplayed = View {
        filters: Filters {
            status: Some(Status::Unplayed),
            ..Filters::default()
        },
        ..View::default()
    };
    let unplayed = list(&unplayed, 0, 50).total_record_count;
    let played = View {
        filters: Filters {
            status: Some(Status::Played),
            ..Filters::default()
        },
        ..View::default()
    };
    let played = list(&played, 0, 50).total_record_count;
    assert_eq!(unplayed + played, by_name.len());
    let nothing = View {
        filters: Filters {
            genres: ["No Such Genre".to_owned()].into(),
            ..Filters::default()
        },
        ..View::default()
    };
    let nothing = list(&nothing, 0, 50);
    assert_eq!((nothing.items.len(), nothing.total_record_count), (0, 0));

    client.logout().unwrap();
}

/// Exercise the download buttons and the persistent offline index with the two-season fixture.
#[test]
fn season_and_series_downloads() {
    use crate::app::{App, Connection};
    use std::time::{Duration, Instant};

    let Some((server, admin)) = env() else { return };
    let client = quick_connect(&server, &admin);
    let show = library(&client, "tvshows")
        .into_iter()
        .find(|s| s.kind == "Series")
        .expect("test show");
    let season = client
        .children(&show, &View::default(), 0, 10)
        .unwrap()
        .items
        .into_iter()
        .find(|s| s.index_number == Some(1))
        .expect("first season");
    let episodes = client.episodes_of(&show).unwrap();
    assert_eq!(episodes.len(), 3);
    assert_eq!(client.episodes_of(&season).unwrap().len(), 2);

    let dir = tempfile::tempdir().unwrap();
    let paths = Paths {
        root: dir.path().to_owned(),
    };
    Store::open(&paths)
        .unwrap()
        .save_session(&Session {
            server_id: show.server_id.clone(),
            can_download: true,
            ..Session::default()
        })
        .unwrap();
    let size = (1100.0, 720.0);
    let app = rune::App::new(rune::AppSpec::new(
        "Downloads",
        size,
        crate::replaced_by_init,
        crate::ui::view,
    ));
    let handle = app.handle();
    let mut rt = app
        .init(move || App::new(paths, handle))
        .headless_runtime(size, rune::Env::default());
    rt.state.client = Some(client.clone());
    rt.state.connection = Connection::Online;
    rt.state.set_download_quality(Quality::Original);
    let wait = |rt: &mut rune::Runtime<App>, ready: fn(&App) -> bool| {
        let start = Instant::now();
        while !ready(&rt.state) {
            assert!(
                start.elapsed() < Duration::from_secs(60),
                "download timed out"
            );
            rt.frame(0.0);
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    // Cancel a running transfer and the waiting episodes before processing worker replies.
    rt.state.set_download_limit(1);
    for episode in &episodes {
        rt.state.start_download(episode);
    }
    assert_eq!(rt.state.collection_download_counts(&show), (0, 3, 0));
    assert_eq!(rt.state.jobs.values().filter(|j| j.queued).count(), 2);
    rt.state.cancel_collection_download(&show);
    wait(&mut rt, |s| s.stopping.is_empty());
    assert_eq!(rt.state.collection_download_counts(&show), (0, 0, 0));
    assert!(rt.state.downloads.pending.is_empty(), "nothing to resume");
    eprintln!("Cancelled 1 active and 2 queued episodes");
    rt.state.set_download_limit(2);
    for (item, button, count) in [
        (&season, "Download season", 2),
        (&show, "Download series", 3),
    ] {
        rt.state.open(item);
        rt.frame(0.0);
        rt.settle_all();
        rt.click_by_role("button", button);
        wait(&mut rt, |s| {
            s.loading_episodes.is_empty() && !s.jobs.values().any(downloads::Job::is_running)
        });
        assert!(rt.state.jobs.is_empty(), "all downloads succeeded");
        assert_eq!(rt.state.collection_download_counts(item), (count, 0, 0));
        assert_eq!(rt.state.downloads.items.len(), count);
        eprintln!("{button}: {count} saved, none pending");
    }
    rt.state.connection = Connection::Offline("Disconnected".into());
    rt.state.client = None;
    client.logout().unwrap();
    let saved = rt.state.store.downloads(&rt.state.paths).unwrap();
    assert_eq!(saved.items.len(), 3);
    assert!(saved.pending.is_empty(), "no transfers left on restart");
    for episode in &episodes {
        let record = rt
            .state
            .playable_download(episode)
            .expect("available offline");
        let bytes = std::fs::metadata(record.path(&rt.state.paths))
            .unwrap()
            .len();
        assert_eq!(bytes, record.size);
        assert!(bytes > 1000, "episode has media");
        eprintln!("{}: {bytes} bytes offline", episode.display_title());
    }
    rt.state.volume = 0.0;
    rt.state.play_at(&episodes[0], Some(0.0));
    wait(&mut rt, |s| {
        s.playing
            .as_ref()
            .is_some_and(|np| np.player.is_playing() && np.player.frame_id().is_some())
    });
    eprintln!("Decoded the first episode offline");
    rt.state.stop_playback();
}
