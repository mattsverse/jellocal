//! Linux playback: `GStreamer`'s `playbin` decodes and plays the sound; video frames arrive at an
//! `appsink` as BGRA and are pushed into a Rune `NativeSurface`, which the view draws like any
//! other video. A bus thread keeps the status current and wakes the UI.
//!
//! Needs `GStreamer` 1.x at runtime with the base, good, bad and libav plugin sets (most distros
//! ship them as `gstreamer1.0-plugins-*` / `gst-plugins-*` and `gstreamer1.0-libav`).

use super::{Source, Status};
use crate::util::lock;
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use rune::native_surface::{ByteFrame, ColorInfo, Format};
use rune::{NativeSurface, Waker};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

const MISSING_PLUGIN_HINT: &str =
    " (a GStreamer plugin may be missing: install gst-plugins-good, -bad and gst-libav)";

struct Shared {
    status: Mutex<Status>,
    size: Mutex<Option<(u32, u32)>>,
    playback: Mutex<Playback>,
    want_playing: AtomicBool,
    stop: AtomicBool,
    waker: Mutex<Option<Waker>>,
}

impl Shared {
    fn wake(&self) {
        if let Some(w) = lock(&self.waker).as_ref() {
            w();
        }
    }
    fn set_status(&self, status: Status) {
        *lock(&self.status) = status;
        self.wake();
    }
    fn rate(&self) -> f64 {
        lock(&self.playback).rate
    }
}

/// The seeks the pipeline owes, kept under one lock: the bus thread finishing the preroll and the
/// UI asking for a seek or a rate each see the other's whole change, so neither is lost between
/// them.
#[derive(Debug)]
struct Playback {
    prerolled: bool,
    /// Seconds to seek to once the pipeline has prerolled (resume position).
    start: Option<f64>,
    /// `GStreamer` takes the rate with each seek, and a seek without one goes back to 1×, so
    /// every seek passes this one.
    rate: f64,
}

impl Playback {
    const fn new(start: Option<f64>) -> Self {
        Self {
            prerolled: false,
            start,
            rate: 1.0,
        }
    }

    /// Asks for a seek to `seconds`: true to seek now, false when it waits for the preroll.
    const fn seek(&mut self, seconds: f64) -> bool {
        if !self.prerolled {
            self.start = Some(seconds);
        }
        self.prerolled
    }

    /// Asks for `rate`. Returns the rate it replaces when a seek must apply it now; before the
    /// preroll, the preroll's seek applies it.
    fn set_rate(&mut self, rate: f64) -> Option<f64> {
        let old = std::mem::replace(&mut self.rate, rate);
        (self.prerolled && old.to_bits() != rate.to_bits()).then_some(old)
    }

    /// The pipeline has prerolled: the seek it owes now, as `(seconds, rate)`, if any.
    fn finish_preroll(&mut self) -> Option<(f64, f64)> {
        self.prerolled = true;
        let start = self.start.take();
        let rate_set = (self.rate - 1.0).abs() > f64::EPSILON;
        (start.is_some() || rate_set).then(|| (start.unwrap_or(0.0), self.rate))
    }
}

/// Seeks `pipeline` to `seconds`, playing on at `rate`. `accurate` lands on that exact time;
/// otherwise the nearest keyframe, which is quicker. False when the pipeline refuses it, as a
/// stream the server can't seek in does.
fn seek_at_rate(pipeline: &gst::Element, seconds: f64, rate: f64, accurate: bool) -> bool {
    let pos = gst::ClockTime::from_nseconds((seconds.max(0.0) * 1e9) as u64);
    let flags = gst::SeekFlags::FLUSH
        | if accurate {
            gst::SeekFlags::ACCURATE
        } else {
            gst::SeekFlags::KEY_UNIT
        };
    let done = pipeline.seek(
        rate,
        flags,
        gst::SeekType::Set,
        pos,
        gst::SeekType::None,
        gst::ClockTime::NONE,
    );
    let ok = done.is_ok();
    crate::util::best_effort("seeking", done);
    ok
}

pub struct GstPlayer {
    playbin: Option<gst::Element>,
    surface: NativeSurface,
    shared: Arc<Shared>,
}

impl GstPlayer {
    pub fn open(source: &Source, audio_only: bool, start: f64, waker: Option<Waker>) -> Self {
        let surface = NativeSurface::new();
        if let Some(w) = &waker {
            surface.set_waker(Arc::clone(w));
        }
        let shared = Arc::new(Shared {
            status: Mutex::new(Status::Loading),
            size: Mutex::new(None),
            playback: Mutex::new(Playback::new((start > 1.0).then_some(start))),
            want_playing: AtomicBool::new(true),
            stop: AtomicBool::new(false),
            waker: Mutex::new(waker),
        });
        let mut player = Self {
            playbin: None,
            surface,
            shared,
        };
        match player.build(source, audio_only) {
            Ok(playbin) => player.playbin = Some(playbin),
            Err(e) => player.shared.set_status(Status::Failed(e)),
        }
        player
    }

    fn build(&self, source: &Source, audio_only: bool) -> Result<gst::Element, String> {
        gst::init().map_err(|e| format!("GStreamer isn't available: {e}"))?;
        let uri = match source {
            Source::Url(u) => u.clone(),
            Source::File(p) => gst::glib::filename_to_uri(p, None)
                .map_err(|e| e.to_string())?
                .to_string(),
        };
        let playbin = gst::ElementFactory::make("playbin")
            .property("uri", &uri)
            .build()
            .map_err(|_| {
                "GStreamer's playbin is missing. Install the GStreamer base plugins.".to_owned()
            })?;

        // Keeps the pitch when the speed changes: playbin alone would resample the sound, raising
        // it at 2× and lowering it at 0.5×. `scaletempo` comes with the good plugins.
        if let Ok(tempo) = gst::ElementFactory::make("scaletempo").build() {
            playbin.set_property("audio-filter", &tempo);
        }

        if audio_only {
            let fake = gst::ElementFactory::make("fakesink")
                .build()
                .map_err(|e| e.to_string())?;
            playbin.set_property("video-sink", &fake);
        } else {
            let caps = gst_video::VideoCapsBuilder::new()
                .format(gst_video::VideoFormat::Bgra)
                .build();
            let sink = gst_app::AppSink::builder()
                .caps(&caps)
                .max_buffers(2)
                .drop(true)
                .build();
            let surface = self.surface.clone();
            let shared = Arc::clone(&self.shared);
            let frame_id = Arc::new(AtomicU64::new(0));
            sink.set_callbacks(
                gst_app::AppSinkCallbacks::builder()
                    .new_sample(move |sink| {
                        let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                        let (Some(buffer), Some(caps)) = (sample.buffer(), sample.caps()) else {
                            return Err(gst::FlowError::Error);
                        };
                        let info = gst_video::VideoInfo::from_caps(caps)
                            .map_err(|_| gst::FlowError::Error)?;
                        let frame =
                            gst_video::VideoFrameRef::from_buffer_ref_readable(buffer, &info)
                                .map_err(|_| gst::FlowError::Error)?;
                        let (w, h) = (info.width(), info.height());
                        let stride = info.stride()[0] as usize;
                        let data = frame.plane_data(0).map_err(|_| gst::FlowError::Error)?;
                        let row = w as usize * 4;
                        let mut bytes = Vec::with_capacity(row * h as usize);
                        for y in 0..h as usize {
                            bytes.extend_from_slice(&data[y * stride..y * stride + row]);
                        }
                        let id = frame_id.fetch_add(1, Ordering::Relaxed);
                        let pushed = ByteFrame {
                            width: w,
                            height: h,
                            format: Format::Bgra,
                            color: ColorInfo::default(),
                            planes: [bytes, Vec::new()],
                        };
                        crate::util::best_effort(
                            "showing a video frame",
                            surface.push_bytes(pushed, id),
                        );
                        let mut size = lock(&shared.size);
                        if *size != Some((w, h)) {
                            *size = Some((w, h));
                            drop(size);
                            shared.wake();
                        }
                        Ok(gst::FlowSuccess::Ok)
                    })
                    .build(),
            );
            playbin.set_property("video-sink", &sink);
        }

        let bus = playbin.bus().ok_or("GStreamer pipeline has no bus")?;
        let shared = Arc::clone(&self.shared);
        let weak = playbin.downgrade();
        std::thread::Builder::new()
            .name("gst-bus".into())
            .spawn(move || bus_loop(&bus, &weak, &shared))
            .map_err(|e| e.to_string())?;

        // Preroll paused first so a resume position can be applied before any sound plays.
        playbin
            .set_state(gst::State::Paused)
            .map_err(|_| "Couldn't open this media".to_owned())?;
        Ok(playbin)
    }

    pub const fn surface(&self) -> &NativeSurface {
        &self.surface
    }

    pub fn status(&self) -> Status {
        lock(&self.shared.status).clone()
    }

    pub fn is_playing(&self) -> bool {
        self.status() == Status::Playing
    }

    pub fn play(&self) {
        self.shared.want_playing.store(true, Ordering::Relaxed);
        if let Some(p) = &self.playbin {
            if self.status() == Status::Ended {
                self.seek(0.0);
            }
            crate::util::best_effort(
                "changing the player state",
                p.set_state(gst::State::Playing),
            );
        }
    }

    pub fn pause(&self) {
        self.shared.want_playing.store(false, Ordering::Relaxed);
        if let Some(p) = &self.playbin {
            crate::util::best_effort("changing the player state", p.set_state(gst::State::Paused));
        }
    }

    pub fn seek(&self, seconds: f64) {
        let Some(p) = &self.playbin else { return };
        let rate = {
            let mut playback = lock(&self.shared.playback);
            if !playback.seek(seconds) {
                return;
            }
            playback.rate
        };
        seek_at_rate(p, seconds, rate, false);
    }

    /// The rate it plays at, or will once it has prerolled.
    pub fn rate(&self) -> f32 {
        self.shared.rate() as f32
    }

    /// Plays `rate` times as fast. False, keeping the rate it had, when the pipeline refuses
    /// the change (a stream the server can't seek in). Before the pipeline has prerolled, the
    /// preroll's seek applies it; after the end, the seek that replays it.
    pub fn set_rate(&self, rate: f32) -> bool {
        let rate = f64::from(rate);
        if !(rate.is_finite() && rate > 0.0) {
            return false;
        }
        let Some(old) = lock(&self.shared.playback).set_rate(rate) else {
            return true;
        };
        let Some(p) = &self.playbin else { return true };
        if !matches!(self.status(), Status::Playing | Status::Paused) {
            return true;
        }
        // An exact seek to where it is: the rate applies from here without a jump back to a
        // keyframe.
        if seek_at_rate(p, self.time(), rate, true) {
            return true;
        }
        let mut playback = lock(&self.shared.playback);
        if playback.rate.to_bits() == rate.to_bits() {
            playback.rate = old;
        }
        false
    }

    pub fn time(&self) -> f64 {
        self.playbin
            .as_ref()
            .and_then(ElementExtManual::query_position::<gst::ClockTime>)
            .map_or(0.0, |t| t.nseconds() as f64 / 1e9)
    }

    pub fn duration(&self) -> Option<f64> {
        self.playbin
            .as_ref()?
            .query_duration::<gst::ClockTime>()
            .map(|t| t.nseconds() as f64 / 1e9)
    }

    pub fn set_volume(&self, v: f32) {
        if let Some(p) = &self.playbin {
            p.set_property("volume", f64::from(v));
        }
    }
    pub fn muted(&self) -> bool {
        self.playbin
            .as_ref()
            .is_some_and(|p| p.property::<bool>("mute"))
    }
    pub fn set_muted(&self, m: bool) {
        if let Some(p) = &self.playbin {
            p.set_property("mute", m);
        }
    }
}

impl Drop for GstPlayer {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(p) = &self.playbin {
            crate::util::best_effort("changing the player state", p.set_state(gst::State::Null));
        }
    }
}

fn bus_loop(bus: &gst::Bus, playbin: &gst::glib::WeakRef<gst::Element>, shared: &Shared) {
    use gst::MessageView;
    let mut prerolled = false;
    while !shared.stop.load(Ordering::Relaxed) {
        let Some(msg) = bus.timed_pop(gst::ClockTime::from_mseconds(200)) else {
            continue;
        };
        let Some(pipeline) = playbin.upgrade() else {
            break;
        };
        match msg.view() {
            MessageView::Eos(_) => shared.set_status(Status::Ended),
            MessageView::Error(err) => {
                let detail = err.error().to_string();
                let hint = if detail.contains("decoder")
                    || detail.contains("codec")
                    || detail.contains("plugin")
                {
                    MISSING_PLUGIN_HINT
                } else {
                    ""
                };
                shared.set_status(Status::Failed(format!("{detail}{hint}")));
                crate::util::best_effort(
                    "changing the player state",
                    pipeline.set_state(gst::State::Null),
                );
            }
            MessageView::AsyncDone(_) if !prerolled => {
                prerolled = true;
                // A speed set while loading applies with the first seek, made even without a
                // resume position.
                let owed = lock(&shared.playback).finish_preroll();
                if let Some((start, rate)) = owed
                    && !seek_at_rate(&pipeline, start, rate, false)
                    && (rate - 1.0).abs() > f64::EPSILON
                {
                    // Refused (a stream the server can't seek in): play at 1× from the start
                    // asked for, so the speed shown is the one heard.
                    lock(&shared.playback).rate = 1.0;
                    if start > 0.0 {
                        seek_at_rate(&pipeline, start, 1.0, false);
                    }
                    shared.wake();
                }
                if shared.want_playing.load(Ordering::Relaxed) {
                    crate::util::best_effort(
                        "changing the player state",
                        pipeline.set_state(gst::State::Playing),
                    );
                } else {
                    shared.set_status(Status::Paused);
                }
            }
            MessageView::StateChanged(change)
                if msg
                    .src()
                    .is_some_and(|s| s == pipeline.upcast_ref::<gst::Object>()) =>
            {
                let ended = *lock(&shared.status) == Status::Ended;
                match change.current() {
                    gst::State::Playing => shared.set_status(Status::Playing),
                    gst::State::Paused if prerolled && !ended => shared.set_status(Status::Paused),
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{GstPlayer, Playback, Source, Status, gst};

    #[test]
    fn a_rate_asked_for_before_the_preroll_rides_its_seek() {
        let mut playback = Playback::new(None);
        assert_eq!(playback.set_rate(1.5), None, "no seek before the preroll");
        assert_eq!(
            playback.finish_preroll(),
            Some((0.0, 1.5)),
            "the preroll seeks to apply it"
        );
    }

    #[test]
    fn a_rate_asked_for_after_the_preroll_seeks_itself() {
        let mut playback = Playback::new(Some(30.0));
        assert_eq!(
            playback.finish_preroll(),
            Some((30.0, 1.0)),
            "the resume seek at 1×"
        );
        assert_eq!(playback.set_rate(2.0), Some(1.0), "seek now, from 1×");
        assert_eq!(
            playback.set_rate(2.0),
            None,
            "the same rate again does nothing"
        );
        assert!(playback.seek(10.0), "later seeks go straight through");
    }

    #[test]
    fn a_preroll_owes_nothing_at_1x_from_the_start() {
        let mut playback = Playback::new(None);
        assert!(!playback.seek(5.0), "a seek while loading waits");
        assert_eq!(
            playback.finish_preroll(),
            Some((5.0, 1.0)),
            "and lands after"
        );
        let mut plain = Playback::new(None);
        assert_eq!(plain.finish_preroll(), None, "nothing to seek");
    }

    use gstreamer::prelude::*;
    use std::time::{Duration, Instant};

    /// Writes `seconds` of a 440 Hz tone to a WAV file.
    fn tone(path: &std::path::Path, seconds: u32) {
        // audiotestsrc's buffers are 1024 samples at 44.1 kHz.
        let buffers = seconds * 44_100 / 1024;
        let pipeline = gst::parse::launch(&format!(
            "audiotestsrc num-buffers={buffers} freq=440 ! audioconvert ! wavenc ! filesink location={}",
            path.display()
        ))
        .unwrap();
        pipeline.set_state(gst::State::Playing).unwrap();
        let bus = pipeline.bus().unwrap();
        let done = bus.timed_pop_filtered(
            gst::ClockTime::from_seconds(30),
            &[gst::MessageType::Eos, gst::MessageType::Error],
        );
        pipeline.set_state(gst::State::Null).unwrap();
        assert!(
            done.is_some_and(|m| m.type_() == gst::MessageType::Eos),
            "wrote the tone"
        );
    }

    fn wait_for(player: &GstPlayer, status: &Status) {
        let until = Instant::now() + Duration::from_secs(10);
        while player.status() != *status {
            assert!(Instant::now() < until, "reached {status:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// How far the media moves in `wall` of real time.
    fn advance(player: &GstPlayer, wall: Duration) -> f64 {
        let from = player.time();
        std::thread::sleep(wall);
        player.time() - from
    }

    /// Plays a tone at 2×, through a seek, and at 0.5×. Needs `GStreamer`'s base and good plugins
    /// and an audio output (`autoaudiosink` falls back to a silent one), so it's skipped without
    /// them, as on CI.
    #[test]
    fn speed_holds_through_seeks() {
        gst::init().unwrap();
        let needed = ["playbin", "audiotestsrc", "wavenc", "scaletempo"];
        if let Some(missing) = needed
            .iter()
            .find(|e| gst::ElementFactory::find(e).is_none())
        {
            eprintln!("skipped: GStreamer's {missing} isn't installed");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("tone.wav");
        tone(&file, 40);

        let player = GstPlayer::open(&Source::File(file), true, 0.0, None);
        player.set_rate(2.0);
        wait_for(&player, &Status::Playing);
        let fast = advance(&player, Duration::from_secs(2));
        assert!(
            (3.4..=4.6).contains(&fast),
            "2× plays 4 s in 2 s, not {fast}"
        );

        player.seek(20.0);
        std::thread::sleep(Duration::from_millis(300));
        let after_seek = advance(&player, Duration::from_secs(2));
        assert!(
            (3.4..=4.6).contains(&after_seek),
            "a seek keeps 2×, not {after_seek}"
        );

        player.set_rate(0.5);
        std::thread::sleep(Duration::from_millis(300));
        let slow = advance(&player, Duration::from_secs(2));
        assert!(
            (0.7..=1.3).contains(&slow),
            "0.5× plays 1 s in 2 s, not {slow}"
        );
    }
}
