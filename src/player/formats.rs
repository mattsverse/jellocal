//! What the installed `GStreamer` plugins play, in Jellyfin's names: the containers its demuxers
//! and parsers open and the codecs its decoders decode. The device profile lists exactly these,
//! so a file needing a missing plugin is converted by the server instead of failing to play.
//!
//! Each name is checked against the sink caps of the plugins in `GStreamer`'s registry, so a
//! hardware decoder (`vtdec`, the D3D11/D3D12 ones, VA-API, NVDEC) counts as much as `gst-libav`.

use gstreamer as gst;
use std::sync::OnceLock;

/// Containers, with the caps a demuxer or parser for them takes.
const CONTAINERS: &[(&str, &str)] = &[
    ("mkv", "video/x-matroska"),
    ("mka", "audio/x-matroska"),
    ("webm", "video/webm"),
    ("mp4", "video/quicktime"),
    ("m4v", "video/quicktime"),
    ("mov", "video/quicktime"),
    ("m4a", "video/quicktime"),
    ("m4b", "video/quicktime"),
    ("3gp", "video/quicktime"),
    ("avi", "video/x-msvideo"),
    ("ts", "video/mpegts"),
    ("m2ts", "video/mpegts"),
    ("mpegts", "video/mpegts"),
    ("wmv", "video/x-ms-asf"),
    ("asf", "video/x-ms-asf"),
    ("wma", "video/x-ms-asf"),
    ("flv", "video/x-flv"),
    ("ogg", "application/ogg"),
    ("ogv", "application/ogg"),
    ("oga", "application/ogg"),
    ("opus", "application/ogg"),
    ("wav", "audio/x-wav"),
    ("aiff", "audio/x-aiff"),
    ("aif", "audio/x-aiff"),
    ("mp3", "audio/mpeg, mpegversion=(int)1"),
    ("aac", "audio/mpeg, mpegversion=(int)4"),
    ("flac", "audio/x-flac"),
];

/// Video codecs, with the caps a decoder for them takes.
const VIDEO: &[(&str, &str)] = &[
    ("h264", "video/x-h264"),
    ("hevc", "video/x-h265"),
    ("av1", "video/x-av1"),
    ("vp9", "video/x-vp9"),
    ("vp8", "video/x-vp8"),
    (
        "mpeg2video",
        "video/mpeg, mpegversion=(int)2, systemstream=(boolean)false",
    ),
    (
        "mpeg1video",
        "video/mpeg, mpegversion=(int)1, systemstream=(boolean)false",
    ),
    (
        "mpeg4",
        "video/mpeg, mpegversion=(int)4, systemstream=(boolean)false",
    ),
    ("vc1", "video/x-wmv, wmvversion=(int)3, format=(string)WVC1"),
    (
        "wmv3",
        "video/x-wmv, wmvversion=(int)3, format=(string)WMV3",
    ),
    ("theora", "video/x-theora"),
    ("mjpeg", "image/jpeg"),
];

/// Video codecs with a 10-bit variant some decoders refuse (`openh264dec` takes no High 10), with
/// the caps of that variant. A codec whose decoders all refuse it is listed 8-bit only.
const TEN_BIT: &[(&str, &str)] = &[
    ("h264", "video/x-h264, profile=(string)high-10"),
    ("hevc", "video/x-h265, profile=(string)main-10"),
    ("vp9", "video/x-vp9, profile=(string)2"),
];

/// Audio codecs, with the caps a decoder for them takes.
const AUDIO: &[(&str, &str)] = &[
    ("aac", "audio/mpeg, mpegversion=(int)4"),
    ("mp3", "audio/mpeg, mpegversion=(int)1, layer=(int)3"),
    ("mp2", "audio/mpeg, mpegversion=(int)1, layer=(int)2"),
    ("flac", "audio/x-flac"),
    ("opus", "audio/x-opus"),
    ("vorbis", "audio/x-vorbis"),
    ("ac3", "audio/x-ac3"),
    ("eac3", "audio/x-eac3"),
    ("dts", "audio/x-dts"),
    ("truehd", "audio/x-true-hd"),
    ("alac", "audio/x-alac"),
    ("wmav2", "audio/x-wma, wmaversion=(int)2"),
    ("wmapro", "audio/x-wma, wmaversion=(int)3"),
];

/// PCM needs no decoder: demuxers give it as raw audio.
const PCM: &[&str] = &[
    "pcm_s16le",
    "pcm_s24le",
    "pcm_s16be",
    "pcm_s24be",
    "pcm_f32le",
];

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Formats {
    pub containers: Vec<&'static str>,
    pub video: Vec<&'static str>,
    pub audio: Vec<&'static str>,
    /// Of `video`, the codecs no installed decoder takes in 10 bits.
    pub eight_bit_only: Vec<&'static str>,
    /// Whether `hlsdemux` and an MPEG-TS demuxer are installed, to play (and seek in) the
    /// server's conversions as HLS. Only the legacy `hlsdemux` counts: `hlsdemux2` takes the
    /// same streams but needs `playbin3`, and the player is a `playbin`.
    pub hls: bool,
}

/// What this machine's plugins play, looked up once. Empty when `GStreamer` isn't available.
pub fn installed() -> &'static Formats {
    static FORMATS: OnceLock<Formats> = OnceLock::new();
    FORMATS.get_or_init(|| {
        if let Err(e) = gst::init() {
            eprintln!("jellocal: GStreamer isn't available, so nothing plays directly: {e}");
            return Formats::default();
        }
        let sinks = |kind: gst::ElementFactoryType| {
            gst::ElementFactory::factories_with_type(kind, gst::Rank::MARGINAL)
                .iter()
                .flat_map(|f| {
                    f.static_pad_templates()
                        .iter()
                        .filter(|t| t.direction() == gst::PadDirection::Sink)
                        .map(gst::StaticPadTemplate::caps)
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        };
        let openers = sinks(gst::ElementFactoryType::DEMUXER | gst::ElementFactoryType::PARSER);
        let decoders = sinks(gst::ElementFactoryType::DECODER);
        // Ranked as `playbin` takes it: one turned off with a rank of NONE isn't plugged in.
        let hlsdemux = gst::ElementFactory::find("hlsdemux")
            .is_some_and(|f| gst::prelude::PluginFeatureExtManual::rank(&f) >= gst::Rank::MARGINAL);
        detect(|c| takes(&openers, c), |c| takes(&decoders, c), hlsdemux)
    })
}

/// Whether one of `sinks` takes `caps`.
fn takes(sinks: &[gst::Caps], caps: &str) -> bool {
    caps.parse::<gst::Caps>()
        .is_ok_and(|probe| sinks.iter().any(|s| s.can_intersect(&probe)))
}

/// The formats `opens` (a container's caps) and `decodes` (a codec's caps) say are installed,
/// with `hlsdemux` there or not.
fn detect(opens: impl Fn(&str) -> bool, decodes: impl Fn(&str) -> bool, hlsdemux: bool) -> Formats {
    let pick = |table: &[(&'static str, &str)], has: &dyn Fn(&str) -> bool| {
        table
            .iter()
            .filter(|(_, caps)| has(caps))
            .map(|(name, _)| *name)
            .collect::<Vec<_>>()
    };
    let mut audio = pick(AUDIO, &decodes);
    audio.extend_from_slice(PCM);
    let video = pick(VIDEO, &decodes);
    let eight_bit_only = TEN_BIT
        .iter()
        .filter(|(name, caps)| video.contains(name) && !decodes(caps))
        .map(|(name, _)| *name)
        .collect();
    Formats {
        containers: pick(CONTAINERS, &opens),
        video,
        audio,
        eight_bit_only,
        hls: hlsdemux && opens("video/mpegts"),
    }
}

#[cfg(test)]
mod tests {
    use super::{detect, installed};

    #[test]
    fn only_what_a_plugin_takes_is_listed() {
        let formats = detect(
            |caps| caps.starts_with("video/x-matroska"),
            |caps| caps == "video/x-h264" || caps.starts_with("audio/x-opus"),
            false,
        );
        assert_eq!(formats.containers, ["mkv"], "only Matroska opens");
        assert_eq!(formats.video, ["h264"], "only H.264 decodes");
        assert_eq!(formats.audio.first(), Some(&"opus"), "Opus decodes");
        assert!(formats.audio.contains(&"pcm_s16le"), "PCM needs no decoder");
        assert!(!formats.audio.contains(&"aac"), "no AAC decoder");
        assert_eq!(formats.eight_bit_only, ["h264"], "no High 10 decoder");
        assert!(!formats.hls, "no HLS demuxer");
    }

    #[test]
    fn hls_needs_hlsdemux_and_mpeg_ts() {
        let mpeg_ts = |caps: &str| caps == "video/mpegts";
        assert!(
            !detect(|_| false, |_| true, true).hls,
            "HLS segments are MPEG-TS"
        );
        assert!(!detect(mpeg_ts, |_| true, false).hls, "no hlsdemux");
        assert!(detect(mpeg_ts, |_| true, true).hls);
    }

    #[test]
    fn a_decoder_taking_10_bit_lifts_the_8_bit_limit() {
        let formats = detect(|_| true, |caps| caps.starts_with("video/x-h264"), false);
        assert!(formats.video.contains(&"h264"));
        assert!(formats.eight_bit_only.is_empty(), "{formats:?}");
    }

    #[test]
    fn nothing_installed_lists_nothing_but_pcm() {
        let formats = detect(|_| false, |_| false, false);
        assert!(formats.containers.is_empty(), "no containers");
        assert!(formats.video.is_empty(), "no video codecs");
        assert!(
            formats.audio.iter().all(|a| a.starts_with("pcm_")),
            "PCM only"
        );
    }

    /// Reads the real registry. With `GStreamer`'s base and good plugins installed, Matroska and
    /// FLAC are there at least; skipped without them, as on CI's Linux job.
    #[test]
    fn the_registry_lists_the_good_plugins() {
        let formats = installed();
        if !formats.containers.contains(&"mkv") {
            eprintln!("skipped: GStreamer's good plugins aren't installed");
            return;
        }
        assert!(formats.audio.contains(&"flac"), "flacdec: {formats:?}");
        assert!(formats.containers.contains(&"wav"), "wavparse: {formats:?}");
    }
}
