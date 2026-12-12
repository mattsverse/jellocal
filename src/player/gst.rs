//! Playback through `GStreamer`: `playbin` decodes and plays the sound; video frames arrive at an `appsink` as NV12 or 10-bit
//! P010, the layouts decoders give, and are pushed into a Rune `NativeSurface` with their colours
//! (HDR's included), which the view draws like any other video, turning them into RGB on the GPU
//! and tone-mapping HDR to the display. Where the hardware decoder's frame can be handed over as
//! it is (`VideoToolbox`'s on macOS), it is, without a copy. A bus thread keeps the status current
//! and wakes the UI.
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
use rune::native_surface::{ByteFrame, ColorGamut, ColorInfo, Format, Matrix, Transfer};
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
    /// Set at the video sink's flush boundary until the first new picture.
    waiting_for_frame: AtomicBool,
    stop: AtomicBool,
    waker: Mutex<Option<Waker>>,
    /// Frames shown without a copy (`push_in_place`), for the tests.
    in_place: AtomicU64,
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
    /// Whether that seek lands exactly (a scrub bar let go while loading) rather than on the
    /// nearest keyframe.
    accurate: bool,
    /// `GStreamer` takes the rate with each seek, and a seek without one goes back to 1×, so
    /// every seek passes this one.
    rate: f64,
    /// Where the last seek went: the position while it lands, when the pipeline can't say.
    last_seek: f64,
    /// Position the pipeline refused, for the app to retry as a segmented stream.
    refused_seek: Option<f64>,
}

impl Playback {
    const fn new(start: Option<f64>) -> Self {
        Self {
            prerolled: false,
            start,
            accurate: false,
            rate: 1.0,
            last_seek: 0.0,
            refused_seek: None,
        }
    }

    fn rate_set(&self) -> bool {
        (self.rate - 1.0).abs() > f64::EPSILON
    }

    /// Seeks to `seconds` with `seek` (given the rate), or once the pipeline has prerolled,
    /// exactly when `accurate`.
    fn seek(&mut self, seconds: f64, accurate: bool, seek: impl FnOnce(f64) -> bool) {
        if self.prerolled {
            self.refused_seek = None;
            if seek(self.rate) {
                self.last_seek = seconds;
            } else if accurate {
                self.refused_seek = Some(seconds);
            }
        } else {
            self.start = Some(seconds);
            self.accurate = accurate;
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
        let mut accepted = seek(at, self.rate);
        let refused_rate = !accepted && self.rate_set();
        if refused_rate {
            self.rate = 1.0;
            if at > 0.0 {
                accepted = seek(at, 1.0);
            }
        }
        if accepted {
            self.last_seek = at;
        } else {
            self.refused_seek = start;
        }
        refused_rate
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

/// How Rune is to read a frame's colours, from what its caps say: BT.601, BT.709 or BT.2020
/// YCbCr, the SDR curve or HDR's PQ and HLG, and BT.709 (sRGB) or BT.2020 primaries.
fn color_info(info: &gst_video::VideoInfo) -> ColorInfo {
    use gst_video::{VideoColorMatrix as M, VideoColorPrimaries as P, VideoTransferFunction as T};
    let colorimetry = info.colorimetry();
    ColorInfo {
        matrix: match colorimetry.matrix() {
            // SD video is BT.601, as GStreamer guesses for a stream that doesn't say.
            M::Bt601 => Matrix::Bt601,
            M::Bt2020 => Matrix::Bt2020,
            _ => Matrix::Bt709,
        },
        transfer: match colorimetry.transfer() {
            T::Smpte2084 => Transfer::Pq,
            T::AribStdB67 => Transfer::Hlg,
            // BT.2020's 10- and 12-bit SDR curves are BT.709's.
            _ => Transfer::Bt709,
        },
        gamut: if colorimetry.primaries() == P::Bt2020 {
            ColorGamut::Bt2020
        } else {
            ColorGamut::Srgb
        },
    }
}

/// How bright an HDR stream's brightest pixel is meant to be, in nits, for Rune to tone-map it
/// to the display: its content light level if the caps carry one, else its mastering display's
/// peak.
fn peak_nits(caps: &gst::CapsRef) -> Option<f32> {
    let content = gst_video::VideoContentLightLevel::from_caps(caps)
        .ok()
        .map(|l| f32::from(l.max_content_light_level()));
    // The mastering display's luminance is in 0.0001 cd/m².
    let mastering = || {
        gst_video::VideoMasteringDisplayInfo::from_caps(caps)
            .ok()
            .map(|m| m.max_display_mastering_luminance() as f32 / 10_000.0)
    };
    content
        .filter(|n| *n > 0.0)
        .or_else(mastering)
        .filter(|n| *n > 0.0)
}

/// A frame's planes copied for Rune, NV12 or 10-bit P010, which it takes only in even sizes: an
/// odd last row or column is left out. `None` when the frame is too small, its planes are short
/// or it's in another format.
fn byte_frame(
    frame: &gst_video::VideoFrameRef<&gst::BufferRef>,
    info: &gst_video::VideoInfo,
    color: ColorInfo,
) -> Option<ByteFrame> {
    let full_range = info.colorimetry().range() == gst_video::VideoColorRange::Range0_255;
    let (format, bytes) = match (info.format(), full_range) {
        (gst_video::VideoFormat::Nv12, false) => (Format::Nv12Video, 1),
        (gst_video::VideoFormat::Nv12, true) => (Format::Nv12Full, 1),
        (gst_video::VideoFormat::P01010le, false) => (Format::P010Video, 2),
        (gst_video::VideoFormat::P01010le, true) => (Format::P010Full, 2),
        _ => return None,
    };
    let (w, h) = (info.width() & !1, info.height() & !1);
    if w == 0 || h == 0 {
        return None;
    }
    // The mapped frame's strides: a decoder may lay its planes out wider than the caps say
    // (VideoToolbox does), and says so in the buffer's video meta.
    let strides = frame.plane_stride();
    let stride = |i: usize| strides.get(i).and_then(|s| usize::try_from(*s).ok());
    let row = w as usize * bytes;
    let luma = pack_plane(frame.plane_data(0).ok()?, stride(0)?, row, h as usize)?;
    let chroma = pack_plane(frame.plane_data(1).ok()?, stride(1)?, row, h as usize / 2)?;
    Some(ByteFrame {
        width: w,
        height: h,
        format,
        color,
        planes: [luma, chroma],
    })
}

/// Shows `buffer` without copying it, where the hardware decoder's frame can be handed to Rune
/// as it is: on macOS, `VideoToolbox`'s (see `gpu_frame`). False when it can't be, so it's copied.
#[cfg(target_os = "macos")]
fn push_in_place(
    surface: &NativeSurface,
    buffer: &gst::BufferRef,
    color: ColorInfo,
    peak: Option<f32>,
    id: u64,
) -> bool {
    use rune::native_surface::macos::PixelBuffer;
    use rune::native_surface::{GpuFrame, GpuFrameHandle};
    let Some(pixels) = super::gpu_frame::pixel_buffer(buffer) else {
        return false;
    };
    // An odd-sized frame, or one Rune can't read in place: copied instead.
    let Ok(pixels) = PixelBuffer::new_with_color(pixels, color) else {
        return false;
    };
    let mut frame = GpuFrame::new(GpuFrameHandle::from(pixels)).with_color(color);
    if let Some(nits) = peak {
        frame = frame.with_hdr_peak_nits(nits);
    }
    surface.push_gpu_frame(frame, id).is_ok()
}

#[cfg(not(target_os = "macos"))]
const fn push_in_place(
    _surface: &NativeSurface,
    _buffer: &gst::BufferRef,
    _color: ColorInfo,
    _peak: Option<f32>,
    _id: u64,
) -> bool {
    false
}

/// What the `appsink` takes: NV12, or 10-bit P010 (HDR's), the layouts decoders give, so a
/// hardware decoder's frames arrive as it made them and can be shown in place. Once the stream's
/// depth is known (`ten_bit`), only the matching one: see [`prefer_the_streams_depth`].
fn frame_caps(ten_bit: Option<bool>) -> gst::Caps {
    let (nv12, p010) = (
        gst_video::VideoFormat::Nv12,
        gst_video::VideoFormat::P01010le,
    );
    let caps = gst_video::VideoCapsBuilder::new();
    match ten_bit {
        None => caps.format_list([nv12, p010]),
        Some(true) => caps.format(p010),
        Some(false) => caps.format(nv12),
    }
    .build()
}

/// Whether the coded video `caps` describe is deeper than 8 bits, as parsers say it; `None` when
/// they don't say.
fn is_ten_bit(caps: &gst::CapsRef) -> Option<bool> {
    let s = caps.structure(0)?;
    if let Ok(bits) = s.get::<u32>("bit-depth-luma") {
        return Some(bits > 8);
    }
    s.get::<&str>("profile")
        .ok()
        .filter(|p| p.contains("10"))
        .map(|_| true)
}

/// Has `sink` take only the format matching the depth of the video being decoded. A hardware
/// decoder (`vtdec`, the D3D11 ones) picks from its own list of formats, NV12 first, whatever
/// the stream: offered both, it would cut 10-bit HDR to 8 bits. So the moment a video decoder
/// learns what it's decoding, before it chooses its output, `sink` is set to take only P010 for
/// 10-bit video and only NV12 for 8-bit (both when the stream doesn't say, as software decoders
/// choose by depth themselves); the `videoconvert` `playbin` puts before it converts whatever
/// else a decoder gives.
fn prefer_the_streams_depth(playbin: &gst::Element, sink: &gst_app::AppSink) {
    let sink = sink.downgrade();
    playbin.connect("element-setup", false, move |args| {
        let element = args.get(1).and_then(|a| a.get::<gst::Element>().ok())?;
        let decodes_video = element.factory().is_some_and(|f| {
            f.has_type(gst::ElementFactoryType::DECODER | gst::ElementFactoryType::MEDIA_VIDEO)
        });
        let pad = element.static_pad("sink").filter(|_| decodes_video)?;
        let sink = sink.clone();
        pad.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
            if let Some(gst::PadProbeData::Event(event)) = &info.data
                && let gst::EventView::Caps(caps) = event.view()
                && let Some(sink) = sink.upgrade()
            {
                sink.set_caps(Some(&frame_caps(is_ten_bit(caps.caps()))));
            }
            gst::PadProbeReturn::Ok
        });
        None
    });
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
    // A streaming Matroska demuxer can accept a seek event even when its HTTP source
    // can't read ranges. In that case the clock just continues from the old position.
    let mut query = gst::query::Seeking::new(gst::Format::Time);
    if pipeline.query(&mut query) && !query.result().0 {
        return false;
    }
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
    pub audio_only: bool,
}

impl GstPlayer {
    pub fn open(source: &Source, audio_only: bool, start: f64, waker: Option<Waker>) -> Self {
        let playback = Playback::new((start > 1.0).then_some(start));
        Self::open_on(
            source,
            audio_only,
            playback,
            true,
            NativeSurface::new(),
            waker,
        )
    }

    /// Keep the paused picture in the surface until the replacement stream delivers
    /// its first frame at the target. Queue the exact seek before starting the pipeline.
    pub fn reopen_for_seek(&self, source: &Source, at: f64, resume: bool) -> Self {
        let mut playback = Playback::new(Some(at));
        playback.accurate = true;
        let waker = lock(&self.shared.waker).clone();
        Self::open_on(
            source,
            self.audio_only,
            playback,
            resume,
            self.surface.clone(),
            waker,
        )
    }

    fn open_on(
        source: &Source,
        audio_only: bool,
        playback: Playback,
        resume: bool,
        surface: NativeSurface,
        waker: Option<Waker>,
    ) -> Self {
        if let Some(w) = &waker {
            surface.set_waker(Arc::clone(w));
        }
        let shared = Arc::new(Shared {
            status: Mutex::new(Status::Loading),
            size: Mutex::new(None),
            playback: Mutex::new(playback),
            pending_audio: Mutex::new(None),
            prerolled: AtomicBool::new(false),
            want_playing: AtomicBool::new(resume),
            waiting_for_frame: AtomicBool::new(surface.latest().is_some()),
            stop: AtomicBool::new(false),
            waker: Mutex::new(waker),
            in_place: AtomicU64::new(0),
        });
        let mut player = Self {
            playbin: None,
            audio_only,
            surface,
            shared,
        };
        match player.build(source) {
            Ok(playbin) => player.playbin = Some(playbin),
            Err(e) => player.shared.set_status(Status::Failed(e)),
        }
        player
    }

    fn build(&self, source: &Source) -> Result<gst::Element, String> {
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

        // Jellyfin remuxes into MPEG-TS with a five-second mux delay. Using the
        // transport clock (PCR) makes the sinks wait that long at startup and
        // after each seek. Let tsdemux align the presentation timestamps with HLS.
        if matches!(source, Source::Url(url) if super::is_hls(url)) {
            playbin.connect("element-setup", false, |args| {
                let element = args.get(1)?.get::<gst::Element>().ok()?;
                if element.factory()?.name() == "tsdemux" && element.has_property("ignore-pcr") {
                    element.set_property("ignore-pcr", true);
                }
                None
            });
        }

        // Keeps the pitch when the speed changes: playbin alone would resample the sound, raising
        // it at 2× and lowering it at 0.5×. `scaletempo` comes with the good plugins.
        if let Ok(tempo) = gst::ElementFactory::make("scaletempo").build() {
            playbin.set_property("audio-filter", &tempo);
        }

        // Tests play tones and test streams: silently, at the pace speakers would take them (so
        // timing checks still hold), rather than out loud.
        #[cfg(test)]
        if let Ok(silent) = gst::ElementFactory::make("fakesink")
            .property("sync", true)
            .build()
        {
            playbin.set_property("audio-sink", &silent);
        }

        if self.audio_only {
            let fake = gst::ElementFactory::make("fakesink")
                .build()
                .map_err(|e| e.to_string())?;
            playbin.set_property("video-sink", &fake);
        } else {
            let sink = gst_app::AppSink::builder()
                .caps(&frame_caps(None))
                .max_buffers(2)
                .drop(true)
                .build();
            // FlushStop is serialized with samples. A final frame already in flight
            // when the user clicked cannot clear the wait for the next segment.
            if let Some(pad) = sink.static_pad("sink") {
                let state = Arc::clone(&self.shared);
                pad.add_probe(
                    gst::PadProbeType::EVENT_DOWNSTREAM | gst::PadProbeType::EVENT_FLUSH,
                    move |_, info| {
                        if info.event().is_some_and(|event| {
                            matches!(event.view(), gst::EventView::FlushStop(_))
                        }) {
                            state.waiting_for_frame.store(true, Ordering::Release);
                            state.wake();
                        }
                        gst::PadProbeReturn::Ok
                    },
                );
            }
            let surface = self.surface.clone();
            let shared = Arc::clone(&self.shared);
            let next_id = surface.latest().map_or(0, |frame| frame.id.wrapping_add(1));
            let frame_id = Arc::new(AtomicU64::new(next_id));
            let show = move |sample: gst::Sample| {
                let (Some(buffer), Some(caps)) = (sample.buffer(), sample.caps()) else {
                    return Err(gst::FlowError::Error);
                };
                let info =
                    gst_video::VideoInfo::from_caps(caps).map_err(|_| gst::FlowError::Error)?;
                let (w, h) = (info.width(), info.height());
                let color = color_info(&info);
                let peak = peak_nits(caps);
                let id = frame_id.fetch_add(1, Ordering::Relaxed);
                if push_in_place(&surface, buffer, color, peak, id) {
                    shared.in_place.fetch_add(1, Ordering::Relaxed);
                } else {
                    let frame = gst_video::VideoFrameRef::from_buffer_ref_readable(buffer, &info)
                        .map_err(|_| gst::FlowError::Error)?;
                    let bytes = byte_frame(&frame, &info, color).ok_or(gst::FlowError::Error)?;
                    let pushed = match peak {
                        Some(nits) => surface.push_bytes_with_peak_nits(bytes, id, nits),
                        None => surface.push_bytes(bytes, id),
                    };
                    crate::util::best_effort("showing a video frame", pushed);
                }
                let landed = shared.waiting_for_frame.swap(false, Ordering::AcqRel);
                let mut size = lock(&shared.size);
                if landed || *size != Some((w, h)) {
                    *size = Some((w, h));
                    drop(size);
                    shared.wake();
                }
                Ok(gst::FlowSuccess::Ok)
            };
            let show_paused = show.clone();
            let state = Arc::clone(&self.shared);
            sink.set_callbacks(
                gst_app::AppSinkCallbacks::builder()
                    // Paused seeks only deliver a preroll. When playing, the same frame
                    // arrives as a regular sample, so leave it to that callback.
                    .new_preroll(move |sink| {
                        // An initial preroll before a queued seek is from the start of
                        // the file. Even while paused, wait for the seek's own preroll.
                        if state.want_playing.load(Ordering::Relaxed)
                            || (!state.prerolled.load(Ordering::SeqCst)
                                && lock(&state.playback).start.is_some())
                        {
                            return Ok(gst::FlowSuccess::Ok);
                        }
                        show_paused(sink.pull_preroll().map_err(|_| gst::FlowError::Eos)?)
                    })
                    .new_sample(move |sink| {
                        show(sink.pull_sample().map_err(|_| gst::FlowError::Eos)?)
                    })
                    .build(),
            );
            playbin.set_property("video-sink", &sink);
            prefer_the_streams_depth(&playbin, &sink);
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

    pub fn waiting_for_frame(&self) -> bool {
        self.shared.waiting_for_frame.load(Ordering::Acquire)
    }

    pub fn wants_playback(&self) -> bool {
        self.shared.want_playing.load(Ordering::Relaxed)
    }

    pub fn play(&self) {
        self.shared.want_playing.store(true, Ordering::Relaxed);
        // During loading the bus applies this intent after any queued seek.
        if !self.shared.prerolled.load(Ordering::SeqCst) {
            return;
        }
        if let Some(p) = &self.playbin {
            if self.status() == Status::Ended {
                self.seek(0.0, false);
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

    /// Seeks to `seconds`: exactly when `accurate`, otherwise to the nearest keyframe, which is
    /// quicker (while scrubbing).
    pub fn seek(&self, seconds: f64, accurate: bool) {
        let Some(p) = &self.playbin else { return };
        lock(&self.shared.playback).seek(seconds, accurate, |rate| {
            seek_at_rate(p, seconds, rate, accurate)
        });
    }

    pub fn take_refused_seek(&self) -> Option<f64> {
        lock(&self.shared.playback).refused_seek.take()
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
        // A position query can block the UI while the source is opening.
        if !self.shared.prerolled.load(Ordering::SeqCst) {
            let playback = lock(&self.shared.playback);
            return playback.start.unwrap_or(playback.last_seek);
        }
        self.position()
            .unwrap_or_else(|| lock(&self.shared.playback).last_seek)
    }

    /// The position, when the pipeline can say (not while a seek lands).
    fn position(&self) -> Option<f64> {
        let pipeline = self.playbin.as_ref()?;
        // A flushing seek takes the pipeline back through PAUSED. Querying the audio
        // clock during that transition can block or still give the old position.
        // On macOS the audio clock can also block a position query for half a
        // second after PLAYING. Wait for this pipeline's first picture.
        if pipeline.pending_state() != gst::State::VoidPending
            || (!self.audio_only
                && lock(&self.shared.size).is_none()
                && pipeline.property::<i32>("n-video") > 0)
        {
            return None;
        }
        pipeline
            .query_position::<gst::ClockTime>()
            .map(|t| t.nseconds() as f64 / 1e9)
    }

    pub fn duration(&self) -> Option<f64> {
        if !self.shared.prerolled.load(Ordering::SeqCst) {
            return None;
        }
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
                // Some servers give a length but ignore the subsequent range request.
                // In that case the seek was accepted and the refusal arrives here.
                if prerolled && err.error().matches(gst::ResourceError::Seek) {
                    let mut playback = lock(&shared.playback);
                    playback.refused_seek = Some(playback.last_seek);
                    *lock(&shared.status) = Status::Failed(detail);
                    drop(playback);
                    shared.wake();
                } else {
                    shared.set_status(Status::Failed(format!("{detail}{hint}")));
                }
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
                let mut playback = lock(&shared.playback);
                let accurate = playback.accurate;
                let refused =
                    playback.finish_preroll(|at, rate| seek_at_rate(&pipeline, at, rate, accurate));
                drop(playback);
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
        ColorGamut, ColorInfo, Format, GstPlayer, Matrix, Playback, Source, Status, Transfer,
        byte_frame, color_info, frame_caps, gst, gst_video, is_ten_bit, pack_plane, peak_nits,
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
        playback.seek(10.0, false, |rate| pipe.seek(10.0, rate));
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
        playback.seek(0.0, false, |rate| pipe.seek(0.0, rate));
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
        playback.seek(12.0, false, |_| true);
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
    fn refused_seeks_survive_until_the_app_can_retry_them() {
        let mut playback = Playback::new(None);
        playback.seek(12.0, true, |_| panic!("still loading"));
        playback.finish_preroll(|_, _| false);
        assert_eq!(playback.refused_seek.take(), Some(12.0));
        playback.seek(25.0, true, |_| false);
        assert_eq!(playback.refused_seek, Some(25.0));
        playback.seek(30.0, true, |_| true);
        assert_eq!(
            playback.refused_seek, None,
            "a later seek supersedes a refusal"
        );
    }

    #[test]
    fn seeks_while_loading_wait_for_the_preroll() {
        let mut pipe = Pipeline::default();
        let mut playback = Playback::new(None);
        // A drag (keyframe seeks), then letting go, while it loads.
        playback.seek(3.0, false, |_| panic!("no seek before the preroll"));
        playback.seek(5.0, true, |_| panic!("no seek before the preroll"));
        assert!(
            playback.accurate,
            "a scrub let go while loading lands exactly"
        );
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
        let packed = byte_frame(&frame, &info, ColorInfo::default()).unwrap();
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
        assert!(try_write(description, path), "ran {description}");
    }

    /// [`write`], saying whether it worked, for media not every machine can encode.
    fn try_write(description: &str, path: &std::path::Path) -> bool {
        let description = format!("{description} ! filesink name=out");
        let pipeline = gst::parse::launch(&description)
            .unwrap()
            .downcast::<gst::Bin>()
            .unwrap();
        pipeline
            .by_name("out")
            .unwrap()
            .set_property("location", path.to_str().unwrap());
        if pipeline.set_state(gst::State::Playing).is_err() {
            crate::util::best_effort("stopping", pipeline.set_state(gst::State::Null));
            return false;
        }
        let bus = pipeline.bus().unwrap();
        let done = bus.timed_pop_filtered(
            gst::ClockTime::from_seconds(30),
            &[gst::MessageType::Eos, gst::MessageType::Error],
        );
        pipeline.set_state(gst::State::Null).unwrap();
        done.is_some_and(|m| m.type_() == gst::MessageType::Eos)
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

    /// Plays a tone (silently, as every test does) at 2×, through a seek, and at 0.5× straight
    /// after another. Needs `GStreamer`'s base and good plugins, so it's skipped without them, as
    /// on CI.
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

        player.seek(20.0, true);
        std::thread::sleep(Duration::from_millis(300));
        let after_seek = advance(&player, Duration::from_secs(2));
        assert!(
            (3.4..=4.6).contains(&after_seek),
            "a seek keeps 2×, not {after_seek}"
        );

        // A speed changed before the seek lands carries on from where it went.
        player.seek(10.0, true);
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

    /// Plays 8-bit video of an odd size: its frames reach the surface as NV12 (not 10-bit P010,
    /// which would double what's copied for nothing), a row and a column short, as Rune takes
    /// only even sizes. Needs `GStreamer`'s base and good plugins; skipped
    /// without them.
    #[test]
    fn video_frames_reach_the_surface_as_nv12() {
        if !have(&["playbin", "videotestsrc", "matroskamux", "matroskademux"]) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("odd.mkv");
        write(
            "videotestsrc num-buffers=5 ! video/x-raw,format=I420,width=321,height=241,framerate=30/1 \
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

    #[test]
    fn matroska_without_http_ranges_reports_a_refused_seek() {
        use std::io::{BufRead, BufReader, Write};
        if !have(&[
            "playbin",
            "videotestsrc",
            "matroskamux",
            "matroskademux",
            "souphttpsrc",
        ]) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("stream.mkv");
        write(
            "videotestsrc num-buffers=300 ! video/x-raw,format=I420,width=128,height=128,framerate=30/1 ! matroskamux",
            &file,
        );
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/stream.mkv", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let length = std::fs::metadata(&file).unwrap().len();
            // The first response has a length but says nothing about ranges.
            // Answer a subsequent range request with the entire file, too.
            for stream in listener.incoming().take(2) {
                let mut socket = stream.unwrap();
                let mut reader = BufReader::new(&socket);
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap() > 2 {
                    line.clear();
                }
                write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: video/x-matroska\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n").unwrap();
                drop(std::io::copy(
                    &mut std::fs::File::open(&file).unwrap(),
                    &mut socket,
                ));
            }
        });
        let player = GstPlayer::open(&Source::Url(url), false, 0.0, None);
        wait_until("first frame", || player.surface().latest().is_some());
        player.seek(6.0, true);
        let start = Instant::now();
        while player.take_refused_seek() != Some(6.0) {
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "refusal reported, status {:?}",
                player.status()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn seeking_while_paused_shows_the_new_frame() {
        if !have(&["playbin", "videotestsrc", "matroskamux", "matroskademux"]) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("paused.mkv");
        write(
            "videotestsrc num-buffers=120 ! video/x-raw,format=I420,width=64,height=64,framerate=30/1 ! matroskamux",
            &file,
        );
        let player = GstPlayer::open(&Source::File(file), false, 0.0, None);
        wait_until("first frame", || player.surface().latest().is_some());
        player.pause();
        wait_for(&player, &Status::Paused);
        let before = player.surface().latest().unwrap();
        player.seek(2.0, true);
        wait_until("new frame after seeking", || {
            player
                .surface()
                .latest()
                .is_some_and(|frame| !std::sync::Arc::ptr_eq(&before, &frame))
        });
        assert_eq!(player.status(), Status::Paused);
        assert!((player.time() - 2.0).abs() < 0.05, "paused at the target");
    }

    fn info(caps: &str) -> gst_video::VideoInfo {
        gst::init().unwrap();
        gst_video::VideoInfo::from_caps(&caps.parse::<gst::Caps>().unwrap()).unwrap()
    }

    #[test]
    fn colours_come_from_the_caps() {
        let caps = "video/x-raw,format=P010_10LE,width=64,height=64,framerate=30/1";
        let pq = color_info(&info(&format!("{caps},colorimetry=bt2100-pq")));
        assert_eq!(
            (pq.matrix, pq.transfer, pq.gamut),
            (Matrix::Bt2020, Transfer::Pq, ColorGamut::Bt2020),
            "HDR10"
        );
        let hlg = color_info(&info(&format!("{caps},colorimetry=bt2100-hlg")));
        assert_eq!(hlg.transfer, Transfer::Hlg, "HLG");
        let hd = color_info(&info(&format!("{caps},colorimetry=bt709")));
        assert_eq!(
            (hd.matrix, hd.transfer, hd.gamut),
            (Matrix::Bt709, Transfer::Bt709, ColorGamut::Srgb),
            "SDR HD"
        );
        let sd = color_info(&info(&format!("{caps},colorimetry=bt601")));
        assert_eq!(sd.matrix, Matrix::Bt601, "SD");
    }

    #[test]
    fn the_peak_is_the_content_light_level_else_the_mastering_displays() {
        gst::init().unwrap();
        let caps = |extra: &str| format!("video/x-raw{extra}").parse::<gst::Caps>().unwrap();
        // Primaries and white point, then the peak and floor in 0.0001 cd/m².
        let mastering = ",mastering-display-info=(string)35400:14600:8500:39850:6550:2300:15635:16450:40000000:50";
        assert_eq!(
            peak_nits(&caps(&format!(
                ",content-light-level=(string)1000:400{mastering}"
            ))),
            Some(1000.0),
            "MaxCLL first"
        );
        assert_eq!(peak_nits(&caps(mastering)), Some(4000.0), "the display's");
        assert_eq!(peak_nits(&caps("")), None, "SDR says nothing");
    }

    #[test]
    fn the_sink_takes_the_streams_depth_once_known() {
        gst::init().unwrap();
        let caps = |c: &str| c.parse::<gst::Caps>().unwrap();
        assert_eq!(
            is_ten_bit(&caps("video/x-h265,bit-depth-luma=(uint)10")),
            Some(true)
        );
        assert_eq!(
            is_ten_bit(&caps("video/x-h264,profile=high-10")),
            Some(true)
        );
        assert_eq!(
            is_ten_bit(&caps("video/x-h264,bit-depth-luma=(uint)8,profile=high")),
            Some(false)
        );
        assert_eq!(is_ten_bit(&caps("video/x-ffv")), None, "unsaid");
        let formats = |ten_bit| {
            let caps = frame_caps(ten_bit);
            let s = caps.structure(0).unwrap();
            s.get::<gst::List>("format").map_or_else(
                |_| vec![s.get::<String>("format").unwrap()],
                |l| l.iter().map(|v| v.get::<String>().unwrap()).collect(),
            )
        };
        assert_eq!(formats(None), ["NV12", "P010_10LE"], "either, at first");
        assert_eq!(formats(Some(true)), ["P010_10LE"]);
        assert_eq!(formats(Some(false)), ["NV12"]);
    }

    /// Plays 10-bit HDR10 video: its frames reach the surface as P010, read as PQ and BT.2020.
    /// Needs `FFmpeg`'s FFV1 codec (gst-libav) besides the base and good plugins; skipped without.
    #[test]
    fn hdr_reaches_the_surface_as_10_bit_with_its_colours() {
        if !have(&[
            "playbin",
            "videotestsrc",
            "matroskamux",
            "avenc_ffv1",
            "avdec_ffv1",
        ]) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("hdr10.mkv");
        write(
            "videotestsrc num-buffers=5 ! video/x-raw,width=320,height=240,framerate=30/1 \
             ! videoconvert ! video/x-raw,format=I420_10LE,colorimetry=bt2100-pq \
             ! avenc_ffv1 ! matroskamux",
            &file,
        );
        let player = GstPlayer::open(&Source::File(file), false, 0.0, None);
        wait_until("a frame", || player.surface().latest().is_some());
        let frame = player.surface().latest().unwrap();
        assert!(
            matches!(frame.format, Format::P010Video | Format::P010Full),
            "P010, not {:?}",
            frame.format
        );
        assert_eq!(
            (frame.color.matrix, frame.color.transfer, frame.color.gamut),
            (Matrix::Bt2020, Transfer::Pq, ColorGamut::Bt2020)
        );
    }

    /// Plays H.264 decoded by `VideoToolbox`: its frames reach the surface as the decoder made
    /// them, without a copy. Needs `vtdec` (gst-plugins-bad's applemedia) and an H.264 encoder;
    /// skipped without.
    #[cfg(target_os = "macos")]
    #[test]
    fn hardware_decoded_frames_are_shown_without_a_copy() {
        if !have(&["playbin", "videotestsrc", "matroskamux", "x264enc", "vtdec"]) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("h264.mkv");
        write(
            "videotestsrc num-buffers=10 ! video/x-raw,width=320,height=240,framerate=30/1 \
             ! x264enc ! h264parse ! matroskamux",
            &file,
        );
        let player = GstPlayer::open(&Source::File(file), false, 0.0, None);
        // Counted just after Rune has the frame: waiting for the count waits for both.
        wait_until("a frame shown in place", || {
            player
                .shared
                .in_place
                .load(std::sync::atomic::Ordering::Relaxed)
                > 0
        });
        let frame = player.surface().latest().unwrap();
        assert_eq!(frame.size, [320, 240]);
    }

    /// Plays HDR10 HEVC decoded by `VideoToolbox`: 10-bit frames, read as PQ and BT.2020, shown
    /// without a copy. Needs `vtdec` and `vtenc_h265`; skipped without them, or where
    /// `VideoToolbox` can't encode 10-bit HEVC.
    #[cfg(target_os = "macos")]
    #[test]
    fn hardware_decoded_hdr_is_shown_without_a_copy() {
        if !have(&[
            "playbin",
            "videotestsrc",
            "matroskamux",
            "vtenc_h265",
            "vtdec",
        ]) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("hdr10.mkv");
        let encoded = try_write(
            "videotestsrc num-buffers=10 ! video/x-raw,width=320,height=240,framerate=30/1 \
             ! videoconvert ! video/x-raw,format=P010_10LE,colorimetry=bt2100-pq \
             ! vtenc_h265 ! video/x-h265,profile=main-10 ! h265parse ! matroskamux",
            &file,
        );
        if !encoded {
            eprintln!("skipped: VideoToolbox can't encode 10-bit HEVC here");
            return;
        }
        let player = GstPlayer::open(&Source::File(file), false, 0.0, None);
        // Counted just after Rune has the frame: waiting for the count waits for both.
        wait_until("a frame shown in place", || {
            player
                .shared
                .in_place
                .load(std::sync::atomic::Ordering::Relaxed)
                > 0
        });
        let frame = player.surface().latest().unwrap();
        assert!(
            matches!(frame.format, Format::P010Video | Format::P010Full),
            "10-bit, not {:?}",
            frame.format
        );
        assert_eq!(
            (frame.color.matrix, frame.color.transfer, frame.color.gamut),
            (Matrix::Bt2020, Transfer::Pq, ColorGamut::Bt2020)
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
