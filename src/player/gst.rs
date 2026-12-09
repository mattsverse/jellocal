//! Playback through `GStreamer` (Linux, and macOS or Windows with the `gstreamer` feature):
//! `playbin` decodes and plays the sound; video frames arrive at an `appsink` as NV12, the layout
//! decoders give, and are pushed into a Rune `NativeSurface`, which the view draws like any other
//! video and turns into RGB on the GPU. A bus thread keeps the status current and wakes the UI.
//!
//! Needs `GStreamer` 1.x at runtime with the base, good, bad and libav plugin sets (most distros
//! ship them as `gstreamer1.0-plugins-*` / `gst-plugins-*` and `gstreamer1.0-libav`).

use super::{Source, Status};
use crate::util::lock;
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use gstreamer_video::prelude::VideoFrameExt as _;
use rune::native_surface::{ByteFrame, ColorInfo, Format, Matrix, Transfer};
use rune::{NativeSurface, Waker};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

const MISSING_PLUGIN_HINT: &str =
    " (a GStreamer plugin may be missing: install gst-plugins-good, -bad and gst-libav)";

struct Shared {
    status: Mutex<Status>,
    size: Mutex<Option<(u32, u32)>>,
    playback: Mutex<Playback>,
    /// The audio track (`current-audio`) to switch to, once the pipeline knows its tracks.
    pending_audio: Mutex<Option<i32>>,
    /// Set once the pipeline has prerolled: its tracks are known from then on.
    prerolled: AtomicBool,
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

/// What the pipeline plays at and the seeks it owes. Every seek runs inside this lock: the bus
/// thread finishing the preroll and the UI asking for a seek or a rate each see, and act on, the
/// other's whole change, so none is lost or applied out of order.
#[derive(Debug)]
struct Playback {
    prerolled: bool,
    /// Seconds to seek to once the pipeline has prerolled (resume position).
    start: Option<f64>,
    /// `GStreamer` takes the rate with each seek, and a seek without one goes back to 1×, so
    /// every seek passes this one.
    rate: f64,
    /// Where the last seek went: the position while it lands, when the pipeline can't say.
    last_seek: f64,
}

impl Playback {
    const fn new(start: Option<f64>) -> Self {
        Self {
            prerolled: false,
            start,
            rate: 1.0,
            last_seek: 0.0,
        }
    }

    fn rate_set(&self) -> bool {
        (self.rate - 1.0).abs() > f64::EPSILON
    }

    /// Seeks to `seconds` with `seek` (given the rate), or once the pipeline has prerolled.
    fn seek(&mut self, seconds: f64, seek: impl FnOnce(f64) -> bool) {
        if self.prerolled {
            self.last_seek = seconds;
            seek(self.rate);
        } else {
            self.start = Some(seconds);
        }
    }

    /// Plays at `rate`. Once prerolled, `apply(rate, last_seek)` seeks to where it is at that
    /// rate, falling back on the last seek's target while that seek lands, and says where it
    /// went and whether the pipeline took it; `None` when it can't seek now (ended, failed),
    /// leaving it to the next seek. False, keeping the old rate, on a refusal; before the
    /// preroll, the preroll's seek applies it.
    fn set_rate(&mut self, rate: f64, apply: impl FnOnce(f64, f64) -> Option<(f64, bool)>) -> bool {
        let old = std::mem::replace(&mut self.rate, rate);
        if !self.prerolled || old.to_bits() == rate.to_bits() {
            return true;
        }
        match apply(rate, self.last_seek) {
            None => true,
            Some((at, true)) => {
                self.last_seek = at;
                true
            }
            Some((_, false)) => {
                self.rate = old;
                false
            }
        }
    }

    /// The pipeline has prerolled: makes the seek it owes with `seek(seconds, rate)`. True when
    /// the pipeline refused the rate asked for while loading; it plays at 1× instead.
    fn finish_preroll(&mut self, mut seek: impl FnMut(f64, f64) -> bool) -> bool {
        self.prerolled = true;
        let start = self.start.take();
        if start.is_none() && !self.rate_set() {
            return false;
        }
        let at = start.unwrap_or(0.0);
        self.last_seek = at;
        if seek(at, self.rate) || !self.rate_set() {
            return false;
        }
        self.rate = 1.0;
        if at > 0.0 {
            seek(at, 1.0);
        }
        true
    }
}

/// Rows `0..rows` of a plane whose rows start `stride` bytes apart, each cut to its first `row`
/// bytes and packed tight. `None` when the plane is shorter than that.
fn pack_plane(data: &[u8], stride: usize, row: usize, rows: usize) -> Option<Vec<u8>> {
    let mut packed = Vec::with_capacity(row * rows);
    for y in 0..rows {
        packed.extend_from_slice(data.get(y * stride..y * stride + row)?);
    }
    Some(packed)
}

/// An NV12 frame for Rune, which takes only even sizes: an odd last row or column is left out.
/// `None` when the frame is too small or its planes are short.
fn nv12_frame(
    frame: &gst_video::VideoFrameRef<&gst::BufferRef>,
    info: &gst_video::VideoInfo,
) -> Option<ByteFrame> {
    let (w, h) = (info.width() & !1, info.height() & !1);
    if w == 0 || h == 0 {
        return None;
    }
    // The mapped frame's strides: a decoder may lay its planes out wider than the caps say
    // (VideoToolbox does), and says so in the buffer's video meta.
    let strides = frame.plane_stride();
    let stride = |i: usize| strides.get(i).and_then(|s| usize::try_from(*s).ok());
    let luma = pack_plane(
        frame.plane_data(0).ok()?,
        stride(0)?,
        w as usize,
        h as usize,
    )?;
    let chroma = pack_plane(
        frame.plane_data(1).ok()?,
        stride(1)?,
        w as usize,
        h as usize / 2,
    )?;
    let colorimetry = info.colorimetry();
    let full_range = colorimetry.range() == gst_video::VideoColorRange::Range0_255;
    Some(ByteFrame {
        width: w,
        height: h,
        format: if full_range {
            Format::Nv12Full
        } else {
            Format::Nv12Video
        },
        color: ColorInfo {
            // SD video is BT.601, as GStreamer guesses for a stream that doesn't say.
            matrix: if colorimetry.matrix() == gst_video::VideoColorMatrix::Bt601 {
                Matrix::Bt601
            } else {
                Matrix::Bt709
            },
            // As Rune's own video decoders give their frames.
            transfer: Transfer::Bt709,
            ..ColorInfo::default()
        },
        planes: [luma, chroma],
    })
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
            pending_audio: Mutex::new(None),
            prerolled: AtomicBool::new(false),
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
        // playbin's defaults without `text`: the app draws the chosen subtitles itself, so the
        // file's own subtitle track mustn't be drawn into the picture as well.
        playbin.set_property_from_str(
            "flags",
            "video+audio+soft-volume+deinterlace+soft-colorbalance",
        );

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
            // NV12 in BT.709 or BT.601, the colours Rune reads: anything else (BT.2020) is
            // converted by the `videoconvert` `playbin` puts before the sink.
            let caps: gst::Caps = "video/x-raw, format=NV12, colorimetry={ bt709, bt601 }"
                .parse()
                .map_err(|_| "Couldn't describe the video frames".to_owned())?;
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
                        let pushed = nv12_frame(&frame, &info).ok_or(gst::FlowError::Error)?;
                        let id = frame_id.fetch_add(1, Ordering::Relaxed);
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
        lock(&self.shared.playback).seek(seconds, |rate| seek_at_rate(p, seconds, rate, false));
    }

    /// Switches to the file's `nth` audio track, now or once the pipeline has its tracks.
    pub fn select_audio(&self, nth: usize) {
        let (Some(p), Ok(nth)) = (&self.playbin, i32::try_from(nth)) else {
            return;
        };
        // Left for the bus thread unless it has prerolled; whichever side takes it applies it.
        *lock(&self.shared.pending_audio) = Some(nth);
        if self.shared.prerolled.load(Ordering::SeqCst) {
            apply_pending_audio(p, &self.shared);
        }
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
        lock(&self.shared.playback).set_rate(rate, |rate, last_seek| {
            if matches!(self.status(), Status::Ended | Status::Failed(_)) {
                return None;
            }
            // An exact seek to where it is: the rate applies from here without a jump back to
            // a keyframe. Straight after a seek the pipeline can't say where it is until that
            // seek lands, and where it lands is where it is.
            let at = self.position().unwrap_or(last_seek);
            Some((at, seek_at_rate(self.playbin.as_ref()?, at, rate, true)))
        })
    }

    /// Where playback is; while a seek (a speed change's too) lands, where that seek went.
    pub fn time(&self) -> f64 {
        self.position()
            .unwrap_or_else(|| lock(&self.shared.playback).last_seek)
    }

    /// The position, when the pipeline can say (not while a seek lands).
    fn position(&self) -> Option<f64> {
        self.playbin
            .as_ref()
            .and_then(ElementExtManual::query_position::<gst::ClockTime>)
            .map(|t| t.nseconds() as f64 / 1e9)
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

fn apply_pending_audio(playbin: &gst::Element, shared: &Shared) {
    let Some(nth) = lock(&shared.pending_audio).take() else {
        return;
    };
    let tracks = playbin.property::<i32>("n-audio");
    if nth < tracks {
        playbin.set_property("current-audio", nth);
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
                shared.prerolled.store(true, Ordering::SeqCst);
                apply_pending_audio(&pipeline, shared);
                // A speed set while loading applies with the first seek, made even without a
                // resume position. One the stream refuses (the server can't seek in it) plays
                // at 1×, so the speed shown is the one heard.
                let refused = lock(&shared.playback)
                    .finish_preroll(|at, rate| seek_at_rate(&pipeline, at, rate, false));
                if refused {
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
    use super::{
        Format, GstPlayer, Playback, Source, Status, gst, gst_video, nv12_frame, pack_plane,
    };
    use gstreamer::prelude::*;
    use std::time::{Duration, Instant};

    /// The seeks a `Playback` made, as `(seconds, rate)`; `refuse_rate` makes the pipeline
    /// refuse any seek at another rate than 1×, as a stream the server can't seek in does.
    #[derive(Default)]
    struct Pipeline {
        seeks: Vec<(f64, f64)>,
        refuse_rate: bool,
    }

    impl Pipeline {
        fn seek(&mut self, at: f64, rate: f64) -> bool {
            self.seeks.push((at, rate));
            !(self.refuse_rate && (rate - 1.0).abs() > f64::EPSILON)
        }
    }

    #[test]
    fn a_rate_asked_for_while_loading_rides_the_preroll_seek() {
        let mut pipe = Pipeline::default();
        let mut playback = Playback::new(None);
        assert!(
            playback.set_rate(1.5, |_, _| panic!("no seek before the preroll")),
            "queued"
        );
        assert!(
            !playback.finish_preroll(|at, rate| pipe.seek(at, rate)),
            "not refused"
        );
        assert_eq!(pipe.seeks, [(0.0, 1.5)], "the preroll seeks at 1.5×");
    }

    #[test]
    fn a_rate_asked_for_after_the_preroll_seeks_at_once() {
        let mut pipe = Pipeline::default();
        let mut playback = Playback::new(Some(30.0));
        playback.finish_preroll(|at, rate| pipe.seek(at, rate));
        assert!(
            playback.set_rate(2.0, |rate, _| Some((31.0, pipe.seek(31.0, rate)))),
            "applied"
        );
        assert!(
            playback.set_rate(2.0, |_, _| panic!("the same rate again seeks nothing")),
            "still applied"
        );
        playback.seek(10.0, |rate| pipe.seek(10.0, rate));
        assert_eq!(
            pipe.seeks,
            [(30.0, 1.0), (31.0, 2.0), (10.0, 2.0)],
            "resume at 1×, then 2× from there on"
        );
    }

    #[test]
    fn a_refused_rate_keeps_the_old_one() {
        let mut pipe = Pipeline {
            refuse_rate: true,
            ..Pipeline::default()
        };
        let mut playback = Playback::new(None);
        playback.finish_preroll(|at, rate| pipe.seek(at, rate));
        assert!(
            !playback.set_rate(2.0, |rate, _| Some((5.0, pipe.seek(5.0, rate)))),
            "refused"
        );
        assert!(
            (playback.rate - 1.0).abs() < f64::EPSILON,
            "still 1×, not {}",
            playback.rate
        );
    }

    #[test]
    fn a_rate_refused_at_the_preroll_plays_at_1x_from_the_start() {
        let mut pipe = Pipeline {
            refuse_rate: true,
            ..Pipeline::default()
        };
        let mut playback = Playback::new(Some(30.0));
        playback.set_rate(2.0, |_, _| panic!("no seek before the preroll"));
        assert!(
            playback.finish_preroll(|at, rate| pipe.seek(at, rate)),
            "refused"
        );
        assert_eq!(pipe.seeks, [(30.0, 2.0), (30.0, 1.0)], "resumed at 1×");
        assert!((playback.rate - 1.0).abs() < f64::EPSILON, "plays at 1×");
    }

    #[test]
    fn a_rate_waits_for_a_replay_after_the_end() {
        let mut playback = Playback::new(None);
        playback.finish_preroll(|_, _| true);
        assert!(playback.set_rate(1.5, |_, _| None), "kept for the replay");
        let mut pipe = Pipeline::default();
        playback.seek(0.0, |rate| pipe.seek(0.0, rate));
        assert_eq!(pipe.seeks, [(0.0, 1.5)], "the replay seeks at 1.5×");
    }

    #[test]
    fn a_rate_right_after_a_seek_starts_where_that_seek_went() {
        let mut playback = Playback::new(Some(30.0));
        playback.finish_preroll(|_, _| true);
        let mut from = None;
        playback.set_rate(1.5, |_, last_seek| {
            from = Some(last_seek);
            Some((last_seek, true))
        });
        assert_eq!(from, Some(30.0), "the resume position");
        playback.seek(12.0, |_| true);
        playback.set_rate(2.0, |_, last_seek| {
            from = Some(last_seek);
            Some((last_seek, true))
        });
        assert_eq!(from, Some(12.0), "the latest seek's");
        // A speed change is a seek too: the next one, before it lands, starts where it went.
        playback.set_rate(1.25, |_, _| Some((60.0, true)));
        playback.set_rate(1.75, |_, last_seek| {
            from = Some(last_seek);
            Some((last_seek, true))
        });
        assert_eq!(from, Some(60.0), "the last speed change's");
    }

    #[test]
    fn seeks_while_loading_wait_for_the_preroll() {
        let mut pipe = Pipeline::default();
        let mut playback = Playback::new(None);
        playback.seek(5.0, |_| panic!("no seek before the preroll"));
        playback.finish_preroll(|at, rate| pipe.seek(at, rate));
        assert_eq!(pipe.seeks, [(5.0, 1.0)], "it lands after");
        let mut plain = Playback::new(None);
        plain.finish_preroll(|_, _| panic!("nothing owed"));
    }

    /// A decoder's buffer whose rows are wider than the caps say (its video meta gives the
    /// strides) is packed by those strides, not the caps'.
    #[test]
    fn frames_are_packed_by_their_own_strides() {
        gst::init().unwrap();
        let info = gst_video::VideoInfo::builder(gst_video::VideoFormat::Nv12, 4, 2)
            .build()
            .unwrap();
        // 8-byte rows: each row's first 4 bytes are the picture, the rest padding (0xff).
        let mut data = vec![0xff_u8; 8 * 2 + 8];
        for (row, start) in [(0_u8, 0), (1, 8), (2, 16)] {
            data[start..start + 4].fill(row + 1);
        }
        let mut buffer = gst::Buffer::from_mut_slice(data);
        gst_video::VideoMeta::add_full(
            buffer.get_mut().unwrap(),
            gst_video::VideoFrameFlags::empty(),
            gst_video::VideoFormat::Nv12,
            4,
            2,
            &[0, 16],
            &[8, 8],
        )
        .unwrap();
        let frame = gst_video::VideoFrameRef::from_buffer_ref_readable(&buffer, &info).unwrap();
        let packed = nv12_frame(&frame, &info).unwrap();
        assert_eq!(
            packed.planes[0],
            [1, 1, 1, 1, 2, 2, 2, 2],
            "luma without padding"
        );
        assert_eq!(packed.planes[1], [3, 3, 3, 3], "chroma without padding");
    }

    #[test]
    fn planes_are_packed_without_their_row_padding() {
        let padded = [1, 2, 0, 0, 3, 4, 0, 0, 5, 6];
        assert_eq!(
            pack_plane(&padded, 4, 2, 3),
            Some(vec![1, 2, 3, 4, 5, 6]),
            "padding dropped"
        );
        assert_eq!(pack_plane(&padded, 4, 2, 4), None, "a short plane");
    }

    /// Whether `GStreamer` and the given elements are installed; says which is missing if not, for
    /// the tests that need them to skip themselves (as on CI).
    fn have(elements: &[&str]) -> bool {
        gst::init().unwrap();
        let missing = elements
            .iter()
            .find(|e| gst::ElementFactory::find(e).is_none());
        if let Some(missing) = missing {
            eprintln!("skipped: GStreamer's {missing} isn't installed");
        }
        missing.is_none()
    }

    /// Writes `seconds` of a 440 Hz tone to a WAV file.
    fn tone(path: &std::path::Path, seconds: u32) {
        // audiotestsrc's buffers are 1024 samples at 44.1 kHz.
        let buffers = seconds * 44_100 / 1024;
        write(
            &format!("audiotestsrc num-buffers={buffers} freq=440 ! audioconvert ! wavenc"),
            path,
        );
    }

    /// Runs the pipeline `description`, ending in a file sink writing `path`, to its end. The path
    /// is set as a property, not written into the description, where Windows' `\` would be read
    /// as escapes.
    fn write(description: &str, path: &std::path::Path) {
        let description = format!("{description} ! filesink name=out");
        let pipeline = gst::parse::launch(&description)
            .unwrap()
            .downcast::<gst::Bin>()
            .unwrap();
        pipeline
            .by_name("out")
            .unwrap()
            .set_property("location", path.to_str().unwrap());
        pipeline.set_state(gst::State::Playing).unwrap();
        let bus = pipeline.bus().unwrap();
        let done = bus.timed_pop_filtered(
            gst::ClockTime::from_seconds(30),
            &[gst::MessageType::Eos, gst::MessageType::Error],
        );
        pipeline.set_state(gst::State::Null).unwrap();
        assert!(
            done.is_some_and(|m| m.type_() == gst::MessageType::Eos),
            "ran {description}"
        );
    }

    fn wait_for(player: &GstPlayer, status: &Status) {
        let until = Instant::now() + Duration::from_secs(10);
        while player.status() != *status {
            assert!(
                Instant::now() < until,
                "reached {status:?}, not {:?}",
                player.status()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// How far the media moves in `wall` of real time.
    fn advance(player: &GstPlayer, wall: Duration) -> f64 {
        let from = player.time();
        std::thread::sleep(wall);
        player.time() - from
    }

    /// Plays a tone at 2×, through a seek, and at 0.5× straight after another. Needs `GStreamer`'s base and good plugins
    /// and an audio output (`autoaudiosink` falls back to a silent one), so it's skipped without
    /// them, as on CI.
    #[test]
    fn speed_holds_through_seeks() {
        if !have(&["playbin", "audiotestsrc", "wavenc", "scaletempo"]) {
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

        // A speed changed before the seek lands carries on from where it went.
        player.seek(10.0);
        player.set_rate(0.5);
        std::thread::sleep(Duration::from_millis(300));
        let at = player.time();
        assert!((10.0..=11.0).contains(&at), "still near 10 s, not {at}");
        let slow = advance(&player, Duration::from_secs(2));
        assert!(
            (0.7..=1.3).contains(&slow),
            "0.5× plays 1 s in 2 s, not {slow}"
        );

        // Two speed changes in quick succession, the second before the first lands.
        let before = player.time();
        player.set_rate(1.25);
        let landing = player.time();
        assert!(
            (before..=before + 0.5).contains(&landing),
            "the time holds at {before} while the speed change lands, not {landing}"
        );
        player.set_rate(1.5);
        std::thread::sleep(Duration::from_millis(300));
        let at = player.time();
        assert!(
            (before..=before + 1.0).contains(&at),
            "carries on from {before}, not {at}"
        );
    }

    /// Plays a video of an odd size: its frames reach the surface as NV12, a row and a column
    /// short, as Rune takes only even sizes. Needs `GStreamer`'s base and good plugins; skipped
    /// without them.
    #[test]
    fn video_frames_reach_the_surface_as_nv12() {
        if !have(&["playbin", "videotestsrc", "matroskamux", "matroskademux"]) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("odd.mkv");
        write(
            "videotestsrc num-buffers=5 ! video/x-raw,width=321,height=241,framerate=30/1 \
             ! matroskamux",
            &file,
        );
        let player = GstPlayer::open(&Source::File(file), false, 0.0, None);
        let deadline = Instant::now() + Duration::from_secs(15);
        while player.surface().latest().is_none() {
            assert!(
                Instant::now() < deadline,
                "no frame arrived; the player is {:?}",
                player.status()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        let frame = player.surface().latest().unwrap();
        assert_eq!(frame.size, [320, 240], "cut to an even size");
        assert!(
            matches!(frame.format, Format::Nv12Video | Format::Nv12Full),
            "NV12, not {:?}",
            frame.format
        );
    }

    fn current_audio(player: &GstPlayer) -> i32 {
        player
            .playbin
            .as_ref()
            .map_or(-1, |p| p.property::<i32>("current-audio"))
    }

    fn wait_until(what: &str, done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Switches tracks within a file, before and after it has opened. Needs a file with at least
    /// three audio tracks in `JELLOCAL_TEST_MULTI_AUDIO` (the "Two Voices" sample from
    /// scripts/test-server.sh) and `GStreamer`'s plugins; skipped otherwise.
    #[test]
    fn switches_audio_tracks_within_the_file() {
        let Some(file) = std::env::var_os("JELLOCAL_TEST_MULTI_AUDIO") else {
            eprintln!("skipped: JELLOCAL_TEST_MULTI_AUDIO not set");
            return;
        };
        let player = GstPlayer::open(&Source::File(file.into()), true, 0.0, None);
        player.select_audio(2);
        wait_until("the file to open", || {
            matches!(player.status(), Status::Playing | Status::Paused)
        });
        assert_eq!(
            current_audio(&player),
            2,
            "a track chosen while opening applies once it's open"
        );
        player.select_audio(1);
        assert_eq!(current_audio(&player), 1, "and one chosen later at once");
        player.select_audio(9);
        assert_eq!(current_audio(&player), 1, "a track it hasn't is ignored");
    }
}
