//! Playback: `GStreamer` decodes and draws into a Rune `NativeSurface` (see [`gst`]), on every
//! platform.

pub mod formats;
#[cfg(target_os = "macos")]
mod gpu_frame;
mod gst;
mod speed;

pub use speed::Speed;

use rune::{El, SurfaceFit, Waker};

static HDR_VIDEO_RUNNING: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// Records whether this run's window shows HDR video at full brightness; set once, at start,
/// since the window's colour can't change while it's open.
pub fn set_hdr_video_running(on: bool) {
    // Set only once; a second call changes nothing.
    let _ = HDR_VIDEO_RUNNING.set(on);
}

/// Whether this run's window shows HDR video at full brightness (see [`set_hdr_video_running`]).
pub fn hdr_video_running() -> bool {
    HDR_VIDEO_RUNNING.get().copied().unwrap_or(false)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    File(std::path::PathBuf),
    Url(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Loading,
    Playing,
    Paused,
    Ended,
    Failed(String),
}

pub struct MediaPlayer {
    inner: gst::GstPlayer,
    audio_only: bool,
}

impl MediaPlayer {
    /// Opens `source` and starts playing from `start` seconds.
    pub fn open(source: &Source, audio_only: bool, start: f64, waker: Option<Waker>) -> Self {
        let inner = gst::GstPlayer::open(source, audio_only, start, waker);
        Self { inner, audio_only }
    }

    pub const fn is_audio(&self) -> bool {
        self.audio_only
    }

    pub fn status(&self) -> Status {
        self.inner.status()
    }

    pub fn is_playing(&self) -> bool {
        self.inner.is_playing()
    }
    pub fn play(&self) {
        self.inner.play();
    }
    pub fn pause(&self) {
        self.inner.pause();
    }
    pub fn toggle(&self) {
        if self.is_playing() {
            self.pause();
        } else {
            self.play();
        }
    }
    /// Lands exactly on `seconds`.
    pub fn seek(&self, seconds: f64) {
        let end = self.duration().unwrap_or(f64::MAX);
        self.inner.seek(seconds.clamp(0.0, end), true);
    }
    /// A quick seek to the keyframe nearest `seconds`, for scrubbing; `seek` lands exactly on
    /// release.
    pub fn seek_fast(&self, seconds: f64) {
        self.inner.seek(seconds.max(0.0), false);
    }
    pub fn time(&self) -> f64 {
        self.inner.time()
    }
    pub fn duration(&self) -> Option<f64> {
        self.inner.duration().filter(|d| d.is_finite() && *d > 0.0)
    }
    pub fn set_volume(&self, v: f32) {
        self.inner.set_volume(v.clamp(0.0, 1.0));
    }
    pub fn muted(&self) -> bool {
        self.inner.muted()
    }
    pub fn set_muted(&self, m: bool) {
        self.inner.set_muted(m);
    }
    /// Plays at `speed` from now on, keeping the pitch: `scaletempo` stretches the sound rather
    /// than resample it. Positions and the duration stay in the media's own seconds. False, at
    /// the speed it had, for a stream the server can't seek in.
    pub fn set_speed(&self, speed: Speed) -> bool {
        self.inner.set_rate(speed.factor())
    }

    /// The speed it plays at.
    pub fn speed(&self) -> Speed {
        Speed::from((self.inner.rate() * 100.0).round() as u16)
    }

    /// Plays the file's `nth` audio track (0 for the first).
    pub fn select_audio(&self, nth: usize) {
        self.inner.select_audio(nth);
    }

    /// Draws the video into `el`.
    pub fn attach(&self, el: El, fit: SurfaceFit) -> El {
        el.native_surface(self.inner.surface(), fit)
    }
}

pub fn format_time(seconds: f64) -> String {
    let s = seconds.max(0.0).round() as u64;
    let (h, m, s) = (s / 3600, (s / 60) % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn formats_times() {
        assert_eq!(super::format_time(0.0), "0:00");
        assert_eq!(super::format_time(75.4), "1:15");
        assert_eq!(super::format_time(3725.0), "1:02:05");
    }
}
