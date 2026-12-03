//! One playback API over two engines: Rune's `Player` (`AVFoundation` on macOS, Media Foundation
//! on Windows) and, on Linux where Rune has no player yet, `GStreamer` drawing into a Rune
//! `NativeSurface`.

#[cfg(target_os = "linux")]
mod gst;
mod speed;

pub use speed::Speed;

use rune::{El, SurfaceFit, Waker};

/// Whether this platform's engine can change the playback speed. Rune's Windows backend plays
/// sound only at 1× (its audio output stops whenever the clock runs at any other rate), so a
/// faster or slower item would play silently there; the control is left out instead.
pub const SPEED_SUPPORTED: bool = cfg!(not(windows));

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
    #[cfg(not(target_os = "linux"))]
    inner: rune::Player,
    #[cfg(target_os = "linux")]
    inner: gst::GstPlayer,
    audio_only: bool,
}

impl MediaPlayer {
    /// Opens `source` and starts playing from `start` seconds.
    pub fn open(source: &Source, audio_only: bool, start: f64, waker: Option<Waker>) -> Self {
        #[cfg(not(target_os = "linux"))]
        {
            let media: rune::MediaSource = match source {
                Source::File(p) => p.clone().into(),
                Source::Url(u) => u.clone().into(),
            };
            let inner = if audio_only {
                rune::Player::audio(media)
            } else {
                rune::Player::new(media)
            };
            // Rune starts video muted (autoplay-style); a media player wants sound.
            inner.set_muted(false);
            if let Some(w) = waker {
                inner.set_waker(w);
            }
            if start > 1.0 {
                inner.seek(start);
            }
            inner.play();
            Self { inner, audio_only }
        }
        #[cfg(target_os = "linux")]
        {
            let inner = gst::GstPlayer::open(source, audio_only, start, waker);
            Self { inner, audio_only }
        }
    }

    pub const fn is_audio(&self) -> bool {
        self.audio_only
    }

    pub fn status(&self) -> Status {
        #[cfg(not(target_os = "linux"))]
        {
            use rune::PlayerState;
            match self.inner.state() {
                PlayerState::Loading => Status::Loading,
                PlayerState::Playing => Status::Playing,
                PlayerState::Ended => Status::Ended,
                PlayerState::Failed(e) => Status::Failed(e),
                _ => Status::Paused,
            }
        }
        #[cfg(target_os = "linux")]
        {
            self.inner.status()
        }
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
    pub fn seek(&self, seconds: f64) {
        let end = self.duration().unwrap_or(f64::MAX);
        self.inner.seek(seconds.clamp(0.0, end));
    }
    /// A quick, keyframe-accurate seek for scrubbing; `seek` lands exactly on release.
    pub fn seek_fast(&self, seconds: f64) {
        #[cfg(not(target_os = "linux"))]
        self.inner.seek_fast(seconds.max(0.0));
        #[cfg(target_os = "linux")]
        self.inner.seek(seconds.max(0.0));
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
    /// Plays at `speed` from now on, keeping the pitch: `AVFoundation` and `GStreamer`'s
    /// `scaletempo` stretch the sound rather than resample it. Positions and the duration stay in
    /// the media's own seconds. False, at the speed it had, where the speed can't change: where
    /// [`SPEED_SUPPORTED`] is false, or on Linux a stream the server can't seek in.
    pub fn set_speed(&self, speed: Speed) -> bool {
        if !SPEED_SUPPORTED {
            return false;
        }
        #[cfg(not(target_os = "linux"))]
        {
            self.inner.set_rate(speed.factor());
            true
        }
        #[cfg(target_os = "linux")]
        {
            self.inner.set_rate(speed.factor())
        }
    }

    /// The speed it plays at.
    pub fn speed(&self) -> Speed {
        Speed::from((self.inner.rate() * 100.0).round() as u16)
    }

    /// Plays the file's `nth` audio track (0 for the first), where the player switches tracks
    /// within a file (see [`crate::jellyfin::profile::SWITCHES_AUDIO_IN_FILE`]); elsewhere the
    /// track is chosen by asking the server for a stream with it, and this does nothing.
    #[cfg(not(target_os = "linux"))]
    #[expect(
        clippy::unused_self,
        reason = "Rune's player plays the file's default track; the server picks the track"
    )]
    pub const fn select_audio(&self, _nth: usize) {}
    #[cfg(target_os = "linux")]
    pub fn select_audio(&self, nth: usize) {
        self.inner.select_audio(nth);
    }

    /// Draws the video into `el`.
    pub fn attach(&self, el: El, fit: SurfaceFit) -> El {
        #[cfg(not(target_os = "linux"))]
        {
            el.video(&self.inner, fit)
        }
        #[cfg(target_os = "linux")]
        {
            el.native_surface(self.inner.surface(), fit)
        }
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
