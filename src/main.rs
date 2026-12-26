//! Jellocal: a Jellyfin client that downloads media for offline use and plays the local copy
//! first, with or without the server.

// Only src/player/gpu_frame.rs may allow it (see Cargo.toml's lints).
#![deny(unsafe_code)]
// A window, not a console, on Windows: without this, starting the app opens a console beside it.
// Debug builds keep theirs for the logs. `--formats` still reaches a pipe it's given, as
// scripts/gstreamer.py's check reads it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod artwork;
#[cfg(feature = "bench")]
mod bench;
mod chapters;
mod details;
mod downloads;
mod folders;
mod gamepad;
mod icons;
mod jellyfin;
mod mp4;
mod nav;
mod player;
mod queue;
mod store;
mod subtitles;
mod sync;
mod ui;
mod updater;
mod updates;
mod util;

#[cfg(test)]
mod live_tests;
#[cfg(test)]
mod quit_tests;

use app::App;
use rune::{AppSpec, Tx, Waker};
use std::time::Duration;

const TOAST_SECS: f64 = 5.0;

fn setup(s: &mut App, waker: Waker) {
    s.setup(waker);
}

/// Moves the scene `JELLOCAL_BENCH` names along (see [`bench`]).
#[cfg(feature = "bench")]
fn bench_poll(s: &mut App, now: f64, tx: &mut Tx) -> bool {
    thread_local! {
        static BENCH: std::cell::RefCell<bench::Bench> =
            std::cell::RefCell::new(bench::Bench::from_env());
    }
    BENCH.with_borrow_mut(|b| b.poll(s, now, tx))
}

fn poll(s: &mut App, now: f64, tx: &mut Tx) -> bool {
    #[cfg(feature = "bench")]
    let mut changed = bench_poll(s, now, tx);
    #[cfg(not(feature = "bench"))]
    let mut changed = false;
    changed |= s.poll(tx);
    match (&s.toast, s.toast_since) {
        (Some(_), None) => {
            s.toast_since = Some(now);
            tx.wake_after(Duration::from_secs_f64(TOAST_SECS));
        }
        (Some(_), Some(since)) if now - since >= TOAST_SECS => {
            s.toast = None;
            s.toast_since = None;
            changed = true;
        }
        (None, Some(_)) => s.toast_since = None,
        _ => {}
    }
    changed
}

/// Has `app` save where playback got to, and tell the server, however it's quit.
fn stop_on_quit(app: rune::App<App>) -> rune::App<App> {
    app.on_quit(|s, _| s.on_quit())
        .on_quit_cleanup(app::QUIT_WAIT, App::report_quit)
        // To say what it's waiting for, rather than look closed while it still runs.
        .keep_visible_during_quit_cleanup(true)
}

#[expect(
    clippy::unreachable,
    reason = "`App::init` below builds the state; Rune never calls the spec's initializer"
)]
fn replaced_by_init() -> App {
    unreachable!("the state is built by App::init")
}

/// What this build's `GStreamer` plays, in Jellyfin's names, for `jellocal --formats`: CI checks
/// a packaged app's with it.
#[expect(clippy::print_stdout, reason = "a command-line report")]
fn print_formats() {
    let formats = player::formats::installed();
    println!("containers: {}", formats.containers.join(" "));
    println!("video: {}", formats.video.join(" "));
    println!("audio: {}", formats.audio.join(" "));
    println!("streaming: {}", if formats.hls { "hls" } else { "" });
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--formats") {
        print_formats();
        return;
    }
    let spec = AppSpec {
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(ui::on_key),
        ..AppSpec::new("Jellocal", (1100.0, 720.0), replaced_by_init, ui::view)
    };
    let paths = store::Paths::from_env();
    // The app draws its own titlebar (ui::TITLEBAR_HEIGHT tall): Rune keeps the window's
    // controls over it, the traffic lights on macOS and caption buttons on Windows and GNOME.
    // With HDR video on, the window renders in extended-range linear colour, so HDR's highlights
    // go past the UI's white on a display that can show them; Rune only does that in linear
    // light, which blends translucent things a little differently.
    let hdr_video = store::Store::startup_settings(&paths).hdr_video;
    player::set_hdr_video_running(hdr_video);
    let app = rune::App::new(spec)
        .titlebar(rune::Titlebar::new(ui::TITLEBAR_HEIGHT))
        .wide_color(hdr_video);
    let handle = app.handle();
    jellyfin::warm_hostname();
    let ready = handle.clone();
    stop_on_quit(app)
        .media_keys()
        // Tab visits buttons too, whatever macOS's Keyboard navigation setting says: the app is
        // meant to be usable from the keyboard alone.
        .tab_visits_controls(true)
        .on_focus(|_: &mut App, focused, _| gamepad::window_focused(focused))
        .init(move || App::new(paths, handle))
        .on_ready(move |_| {
            gamepad::listen(ready.clone());
            ready.update(|s, _| {
                s.resume_session();
                s.clean_up_partials();
                s.clean_up_after_update();
                s.schedule_update_check(Duration::from_secs(5));
            });
        })
        .run();
}
