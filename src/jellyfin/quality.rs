//! Streaming and download quality: the original file, or a cap the server transcodes down to.
//!
//! A cap is a bitrate and a height. Streaming passes the bitrate to `PlaybackInfo` as the most
//! the client takes, so the server direct-plays a source under it and transcodes anything over
//! it, and the size caps the transcode's resolution. A capped download is always converted at
//! that bitrate and size.
//!
//! Jellyfin sizes a transcode by its maximum *width* and ignores a maximum height on its own
//! (checked against Jellyfin 12.4: `maxHeight=360` alone still gave 960×540, `maxWidth=640` gave
//! 640×360), so both are sent, the width being the height's 16:9 width.

use serde::{Deserialize, Serialize};

/// The most the client asks for when playing the original: high enough that the server never
/// transcodes for bitrate alone.
pub const ORIGINAL_BITRATE: u32 = 120_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Quality {
    /// The source as it is (transcoded only when this platform can't play it).
    #[default]
    Original,
    #[serde(rename = "1080p-20")]
    Hd1080High,
    #[serde(rename = "1080p-10")]
    Hd1080,
    #[serde(rename = "720p-4")]
    Hd720,
    #[serde(rename = "480p-1.5")]
    Sd480,
    #[serde(rename = "360p-0.7")]
    Sd360,
}

impl Quality {
    pub const ALL: [Self; 6] = [
        Self::Original,
        Self::Hd1080High,
        Self::Hd1080,
        Self::Hd720,
        Self::Sd480,
        Self::Sd360,
    ];

    /// The cap: total bitrate in bits per second, and the tallest picture. `None` for the original.
    pub const fn cap(self) -> Option<(u32, u32)> {
        match self {
            Self::Original => None,
            Self::Hd1080High => Some((20_000_000, 1080)),
            Self::Hd1080 => Some((10_000_000, 1080)),
            Self::Hd720 => Some((4_000_000, 720)),
            Self::Sd480 => Some((1_500_000, 480)),
            Self::Sd360 => Some((720_000, 360)),
        }
    }

    /// The widest picture: the cap's height at 16:9, rounded to an even number of pixels.
    pub fn max_width(self) -> Option<u32> {
        self.cap()
            .map(|(_, height)| (height * 16).div_ceil(9).next_multiple_of(2))
    }

    /// The most the client takes when streaming at this quality.
    pub fn max_bitrate(self) -> u32 {
        self.cap().map_or(ORIGINAL_BITRATE, |(bitrate, _)| bitrate)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Original => "Original",
            Self::Hd1080High => "1080p · 20 Mbps",
            Self::Hd1080 => "1080p · 10 Mbps",
            Self::Hd720 => "720p · 4 Mbps",
            Self::Sd480 => "480p · 1.5 Mbps",
            Self::Sd360 => "360p · 720 kbps",
        }
    }

    /// The bitrate to ask the video encoder for: the cap less room for stereo AAC.
    pub fn video_bitrate(self) -> Option<u32> {
        self.cap()
            .map(|(bitrate, _)| bitrate.saturating_sub(AUDIO_BITRATE).max(200_000))
    }
}

/// The audio bitrate capped streams and downloads are converted at.
pub const AUDIO_BITRATE: u32 = 192_000;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qualities_are_saved_by_a_stable_name() {
        assert_eq!(
            serde_json::to_string(&Quality::Hd720).unwrap(),
            "\"720p-4\""
        );
        assert_eq!(
            serde_json::to_string(&Quality::Original).unwrap(),
            "\"original\""
        );
        for q in Quality::ALL {
            let round: Quality = serde_json::from_str(&serde_json::to_string(&q).unwrap()).unwrap();
            assert_eq!(round, q, "{q:?}");
        }
    }

    #[test]
    fn caps_go_down_the_list() {
        let caps: Vec<u32> = Quality::ALL.iter().map(|q| q.max_bitrate()).collect();
        assert!(
            caps.windows(2).all(|w| w[0] > w[1]),
            "each step is lower: {caps:?}"
        );
        assert_eq!(Quality::Original.cap(), None);
        let widths: Vec<_> = Quality::ALL.iter().map(|q| q.max_width()).collect();
        assert_eq!(
            widths,
            [
                None,
                Some(1920),
                Some(1920),
                Some(1280),
                Some(854),
                Some(640)
            ]
        );
        assert_eq!(
            Quality::Hd720.video_bitrate(),
            Some(4_000_000 - AUDIO_BITRATE)
        );
    }
}
