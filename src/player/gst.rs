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
    /// Seconds to seek to once the pipeline has prerolled (resume position).
    pending_start: Mutex<Option<f64>>,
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
            pending_start: Mutex::new((start > 1.0).then_some(start)),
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
        if matches!(self.status(), Status::Loading) {
            *lock(&self.shared.pending_start) = Some(seconds);
            return;
        }
        let pos = gst::ClockTime::from_nseconds((seconds.max(0.0) * 1e9) as u64);
        crate::util::best_effort(
            "seeking",
            p.seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT, pos),
        );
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
                let pending = lock(&shared.pending_start).take();
                if let Some(start) = pending {
                    let pos = gst::ClockTime::from_nseconds((start * 1e9) as u64);
                    crate::util::best_effort(
                        "seeking",
                        pipeline.seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT, pos),
                    );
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
