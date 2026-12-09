//! What this build can decode, told to Jellyfin as a `DeviceProfile` so the server picks direct
//! play or a transcode it knows we can open.
//!
//! - `GStreamer` (Linux, and macOS or Windows with the `gstreamer` feature): the containers and
//!   codecs its installed plugins handle, looked up in its registry (see
//!   [`crate::player::formats`]), so a file needing a missing plugin is converted, not failed.
//! - Otherwise macOS plays through `AVFoundation`: MP4/MOV with H.264/HEVC, and HLS. No Matroska.
//! - Otherwise Windows plays through Media Foundation: MP4/MOV/MKV with H.264/HEVC.
//!
//! Rune's player always plays a file's default audio track, so with it another track is streamed
//! by the server (see [`super::Client::playback_info`]). `GStreamer` switches between a file's
//! tracks itself.

#[cfg(gst_player)]
use crate::player::formats::Formats;
use serde_json::{Value, json};

/// What the installed `GStreamer` plugins play.
#[cfg(all(gst_player, not(test)))]
fn installed() -> &'static Formats {
    crate::player::formats::installed()
}

/// Tests get the same formats whatever plugins the machine has (CI's Linux job has none).
#[cfg(all(gst_player, test))]
fn installed() -> &'static Formats {
    static FORMATS: std::sync::OnceLock<Formats> = std::sync::OnceLock::new();
    FORMATS.get_or_init(|| Formats {
        containers: vec![
            "mkv", "webm", "mp4", "m4v", "mov", "m4a", "mp3", "aac", "flac", "ogg", "wav",
        ],
        video: vec!["h264", "hevc", "vp9", "av1"],
        audio: vec!["aac", "mp3", "flac", "opus", "vorbis", "ac3", "eac3"],
        // As with `openh264dec` the only H.264 decoder.
        eight_bit_only: vec!["h264"],
    })
}

/// Containers this platform's player opens from a local file or a progressive HTTP stream.
#[cfg(gst_player)]
pub fn local_containers() -> &'static [&'static str] {
    &installed().containers
}

/// Containers this platform's player opens from a local file or a progressive HTTP stream.
#[cfg(not(gst_player))]
pub const fn local_containers() -> &'static [&'static str] {
    if cfg!(target_os = "macos") {
        &[
            "mp4", "m4v", "mov", "mp3", "aac", "m4a", "m4b", "flac", "wav", "aiff", "aif", "ogg",
            "alac",
        ]
    } else {
        &[
            "mp4", "m4v", "mov", "mkv", "mp3", "aac", "m4a", "m4b", "flac", "wav", "wma",
        ]
    }
}

/// What the server converts a file into when this player can't open it as it is (a stream or a
/// download): formats the server writes and this player reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversion {
    /// The container of a converted video.
    pub container: &'static str,
    /// The codecs a converted video may have, the preferred first; the server copies the
    /// original's when it's one of them.
    pub video: Vec<&'static str>,
    /// The codec of a converted video's sound.
    pub audio: &'static str,
}

/// Containers the server writes a progressive stream in, the preferred first.
#[cfg(gst_player)]
const CONVERTED_CONTAINERS: &[&str] = &["mkv", "mp4", "ts"];
/// Video codecs the server encodes, the most widely decoded first.
#[cfg(gst_player)]
const CONVERTED_VIDEO: &[&str] = &["h264", "hevc", "av1"];
/// Audio codecs the server encodes for video, the preferred first.
#[cfg(gst_player)]
const CONVERTED_AUDIO: &[&str] = &["aac", "opus", "ac3", "mp3", "flac"];
/// Music conversions the server makes, as (container, codec), the preferred first.
#[cfg(gst_player)]
const CONVERTED_MUSIC: &[(&str, &str)] = &[
    ("mp3", "mp3"),
    ("aac", "aac"),
    ("flac", "flac"),
    ("ogg", "opus"),
];

/// What the server converts to, for this player; `None` when nothing it writes can be played
/// here (with `GStreamer`, no plugin for any of it), so a file that can't play as it is doesn't.
#[cfg_attr(
    not(gst_player),
    expect(
        clippy::unnecessary_wraps,
        reason = "Rune's player always plays a conversion; GStreamer's may play none"
    )
)]
pub fn conversion() -> Option<Conversion> {
    #[cfg(gst_player)]
    {
        conversion_for(installed())
    }
    #[cfg(not(gst_player))]
    {
        Some(Conversion {
            container: if cfg!(target_os = "macos") {
                "mp4"
            } else {
                "mkv"
            },
            video: vec!["h264", "hevc"],
            audio: "aac",
        })
    }
}

/// The container and codec the server converts music into, for this player; `None` when it
/// reads none of them. Separate from [`conversion`]: a machine can play MP3 without any video
/// decoder the server writes for.
#[cfg_attr(
    not(gst_player),
    expect(
        clippy::unnecessary_wraps,
        clippy::missing_const_for_fn,
        reason = "Rune's player always plays MP3; GStreamer may play none of the server's music"
    )
)]
pub fn music_conversion() -> Option<(&'static str, &'static str)> {
    #[cfg(gst_player)]
    {
        music_for(installed())
    }
    #[cfg(not(gst_player))]
    {
        Some(("mp3", "mp3"))
    }
}

/// The video codecs this player's decoders take only in 8 bits (see `Formats::eight_bit_only`):
/// a 10-bit file of one is converted, never copied.
#[cfg(gst_player)]
pub fn eight_bit_only() -> &'static [&'static str] {
    &installed().eight_bit_only
}

/// Rune's player gives no such limit.
#[cfg(not(gst_player))]
pub const fn eight_bit_only() -> &'static [&'static str] {
    &[]
}

/// The conversion the installed `formats` play: the first container, codecs and music format
/// of the server's that a plugin reads.
#[cfg(gst_player)]
fn conversion_for(formats: &Formats) -> Option<Conversion> {
    let has = |list: &[&str], name: &str| list.contains(&name);
    let container = *CONVERTED_CONTAINERS
        .iter()
        .find(|c| has(&formats.containers, c))?;
    let video: Vec<&'static str> = CONVERTED_VIDEO
        .iter()
        .copied()
        .filter(|v| has(&formats.video, v))
        .collect();
    let audio = *CONVERTED_AUDIO.iter().find(|a| has(&formats.audio, a))?;
    (!video.is_empty()).then_some(Conversion {
        container,
        video,
        audio,
    })
}

/// The first music conversion of the server's that the installed `formats` play.
#[cfg(gst_player)]
fn music_for(formats: &Formats) -> Option<(&'static str, &'static str)> {
    CONVERTED_MUSIC
        .iter()
        .copied()
        .find(|(c, a)| formats.containers.contains(c) && formats.audio.contains(a))
}

/// The video ranges (Jellyfin's `VideoRangeType`) this player shows as they are; `None` for any.
/// With `GStreamer`, SDR and HDR alike: frames reach Rune with their colours (10-bit, PQ or HLG,
/// BT.2020), which it tone-maps to the display. Dolby Vision plays from its base layer (HDR10,
/// HLG or SDR); without one (profile 5, `DOVI`), its colours need Dolby's own processing, so it's
/// converted, as an unreadable one is.
pub const PLAYABLE_RANGES: Option<&[&str]> = if cfg!(gst_player) {
    Some(&[
        "SDR",
        "HDR10",
        "HDR10Plus",
        "HLG",
        "DOVIWithSDR",
        "DOVIWithHDR10",
        "DOVIWithHLG",
        "DOVIWithHDR10Plus",
        // Profile 7: an HDR10 base layer and an enhancement layer, which decoders skip.
        "DOVIWithEL",
        "DOVIWithELHDR10Plus",
    ])
} else {
    None
};

/// The extension to use for a source in `container` (which may list several): the first of this
/// platform's containers it names, so `"mov,mp4,m4a"` saves as `.mp4`.
pub fn preferred_ext(container: &str) -> Option<&'static str> {
    preferred_ext_in(local_containers(), container)
}

fn preferred_ext_in(ours: &[&'static str], container: &str) -> Option<&'static str> {
    let listed: Vec<String> = container
        .split(',')
        .map(|c| c.trim().to_ascii_lowercase())
        .collect();
    ours.iter().copied().find(|c| listed.iter().any(|l| l == c))
}

/// Whether Jellyfin's `container` field (which may list several, `"mov,mp4,m4a"`) names one
/// we open.
pub fn container_is_local(container: &str) -> bool {
    container_is_local_in(local_containers(), container)
}

fn container_is_local_in(ours: &[&str], container: &str) -> bool {
    container
        .split(',')
        .map(str::trim)
        .any(|c| ours.contains(&c.to_ascii_lowercase().as_str()))
}

/// A progressive stream converted as `conversion` says, with up to `channels` audio channels, for
/// players that open it over HTTP.
fn progressive_transcode(conversion: &Conversion, channels: u8) -> Value {
    json!({
        "Container": conversion.container,
        "Type": "Video",
        "Protocol": "http",
        "VideoCodec": conversion.video.join(","),
        "AudioCodec": conversion.audio,
        "Context": "Streaming",
        "MaxAudioChannels": channels.to_string(),
    })
}

/// Converted music in `music`'s container and codec, if this player reads any the server makes.
fn music_transcode(music: Option<(&str, &str)>) -> Option<Value> {
    let (container, codec) = music?;
    Some(json!({
        "Container": container,
        "Type": "Audio",
        "Protocol": "http",
        "AudioCodec": codec,
        "Context": "Streaming",
        "MaxAudioChannels": "2",
    }))
}

/// Whether this platform's player switches between the audio tracks within a file.
pub const SWITCHES_AUDIO_IN_FILE: bool = cfg!(gst_player);

/// Subtitle formats the server sends as a file (converted to `WebVTT`), which the app draws itself.
const TEXT_SUBTITLES: &[&str] = &[
    "srt", "subrip", "vtt", "webvtt", "ass", "ssa", "mov_text", "ttml", "smi", "sami", "microdvd",
];
/// Bitmap subtitle formats, which only show burned into a transcode.
const IMAGE_SUBTITLES: &[&str] = &["pgs", "pgssub", "dvdsub", "dvbsub", "vobsub", "sub", "idx"];

fn subtitle_profiles() -> Value {
    let text = TEXT_SUBTITLES
        .iter()
        .map(|f| json!({"Format": f, "Method": "External"}));
    let image = IMAGE_SUBTITLES
        .iter()
        .map(|f| json!({"Format": f, "Method": "Encode"}));
    Value::Array(text.chain(image).collect())
}

pub fn device_profile() -> Value {
    #[cfg(gst_player)]
    {
        gstreamer_profile(installed())
    }
    #[cfg(not(gst_player))]
    {
        rune_profile()
    }
}

/// The profile around this player's direct play, conversions and codec conditions.
fn profile(direct: &[Value], transcodes: &[Value], codecs: &[Value]) -> Value {
    json!({
        "Name": "Jellocal",
        "MaxStreamingBitrate": 120_000_000,
        "MaxStaticBitrate": 120_000_000,
        "DirectPlayProfiles": direct,
        "TranscodingProfiles": transcodes,
        "ContainerProfiles": [],
        "CodecProfiles": codecs,
        "SubtitleProfiles": subtitle_profiles(),
    })
}

/// `GStreamer`: what its plugins handle (and only the ranges in [`PLAYABLE_RANGES`]), converted
/// into what they handle otherwise.
#[cfg(gst_player)]
fn gstreamer_profile(formats: &Formats) -> Value {
    let containers = formats.containers.join(",");
    let audio = formats.audio.join(",");
    let mut direct = Vec::new();
    // An empty list would mean "any" to the server: with nothing installed, nothing is listed.
    if !formats.containers.is_empty() && !formats.video.is_empty() {
        direct.push(json!({
            "Container": containers,
            "Type": "Video",
            "VideoCodec": formats.video.join(","),
            "AudioCodec": audio,
        }));
    }
    if !formats.containers.is_empty() {
        direct.push(json!({"Container": containers, "Type": "Audio", "AudioCodec": audio}));
    }
    let mut codecs = vec![json!({
        "Type": "Video",
        "Conditions": [{
            "Condition": "EqualsAny",
            "Property": "VideoRangeType",
            "Value": PLAYABLE_RANGES.unwrap_or_default().join("|"),
            // A server too old to know the range lets the video play as it is.
            "IsRequired": false,
        }],
    })];
    // A codec whose installed decoders take only 8 bits: a 10-bit file of it is converted.
    codecs.extend(formats.eight_bit_only.iter().map(|codec| {
        json!({
            "Type": "Video",
            "Codec": codec,
            "Conditions": [{
                "Condition": "LessThanEqual",
                "Property": "VideoBitDepth",
                "Value": "8",
                "IsRequired": false,
            }],
        })
    }));
    let conversion = conversion_for(formats);
    // GStreamer downmixes to the output device itself, so a conversion keeps 5.1.
    let transcodes: Vec<Value> = conversion
        .iter()
        .map(|c| progressive_transcode(c, 6))
        .chain(music_transcode(music_for(formats)))
        .collect();
    profile(&direct, &transcodes, &codecs)
}

/// Rune's `Player`: what `AVFoundation` or Media Foundation plays.
#[cfg(not(gst_player))]
fn rune_profile() -> Value {
    let (video_direct, audio_codecs, transcode) = if cfg!(target_os = "macos") {
        (
            json!({
                "Container": "mp4,m4v,mov",
                "Type": "Video",
                "VideoCodec": "h264,hevc",
                "AudioCodec": "aac,ac3,eac3,mp3,alac,flac",
            }),
            "aac,mp3,alac,flac",
            // AVPlayer seeks HLS natively, so streams that need converting arrive as HLS.
            json!({
                "Container": "ts",
                "Type": "Video",
                "Protocol": "hls",
                "VideoCodec": "h264",
                "AudioCodec": "aac",
                "Context": "Streaming",
                "MaxAudioChannels": "2",
                "BreakOnNonKeyFrames": true,
            }),
        )
    } else {
        (
            json!({
                "Container": "mp4,m4v,mov,mkv",
                "Type": "Video",
                "VideoCodec": "h264,hevc",
                "AudioCodec": "aac,ac3,eac3,mp3,flac",
            }),
            "aac,mp3,flac,wma",
            conversion().map_or(Value::Null, |c| progressive_transcode(&c, 2)),
        )
    };
    let audio_direct = json!({
        "Container": local_containers().join(","),
        "Type": "Audio",
        "AudioCodec": audio_codecs,
    });
    let music = music_transcode(music_conversion());
    profile(
        &[video_direct, audio_direct],
        &[Some(transcode), music]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>(),
        &[],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_container_strings_match() {
        let ours = ["mkv", "mp4"];
        assert!(container_is_local_in(&ours, "mp4"), "one named");
        assert!(
            container_is_local_in(&ours, "mov,MP4,m4a,3gp,3g2,mj2"),
            "one of several, any case"
        );
        assert!(!container_is_local_in(&ours, "nonsense"), "none");
        assert_eq!(
            preferred_ext_in(&ours, "mov,mp4,m4a,3gp,3g2,mj2"),
            Some("mp4")
        );
        assert_eq!(preferred_ext_in(&ours, "nonsense"), None);
    }

    #[test]
    fn profile_has_transcode_entries() {
        let p = device_profile();
        assert_eq!(p["TranscodingProfiles"][0]["Type"], "Video");
        assert_eq!(p["TranscodingProfiles"][1]["Type"], "Audio");
        assert!(conversion().is_some());
    }

    #[cfg(not(gst_player))]
    #[test]
    fn rune_plays_mp4_directly() {
        assert!(container_is_local("mp4"), "MP4 opens");
        let p = device_profile();
        assert_eq!(p["DirectPlayProfiles"].as_array().unwrap().len(), 2);
    }

    #[cfg(gst_player)]
    fn formats(containers: &[&'static str], video: &[&'static str]) -> Formats {
        Formats {
            containers: containers.to_vec(),
            video: video.to_vec(),
            audio: vec!["opus", "pcm_s16le"],
            eight_bit_only: vec![],
        }
    }

    #[cfg(gst_player)]
    #[test]
    fn gstreamer_lists_what_its_plugins_play() {
        let p = gstreamer_profile(&formats(&["mkv", "webm"], &["av1", "vp9"]));
        let video = &p["DirectPlayProfiles"][0];
        assert_eq!(video["Type"], "Video");
        assert_eq!(video["Container"], "mkv,webm");
        assert_eq!(video["VideoCodec"], "av1,vp9");
        assert_eq!(video["AudioCodec"], "opus,pcm_s16le");
        assert_eq!(p["DirectPlayProfiles"][1]["Type"], "Audio");
        assert_eq!(p["TranscodingProfiles"][0]["MaxAudioChannels"], "6");
    }

    #[cfg(gst_player)]
    #[test]
    fn gstreamer_with_nothing_installed_plays_nothing_directly() {
        let p = gstreamer_profile(&formats(&[], &[]));
        assert_eq!(
            p["DirectPlayProfiles"],
            json!([]),
            "no empty lists, which mean any"
        );
        let p = gstreamer_profile(&formats(&["mka"], &[]));
        let direct = p["DirectPlayProfiles"].as_array().unwrap();
        assert_eq!(direct.len(), 1, "audio only");
        assert_eq!(direct[0]["Type"], "Audio");
    }

    #[cfg(gst_player)]
    #[test]
    fn gstreamer_plays_hdr_and_converts_dolby_vision_without_a_base_layer() {
        let p = gstreamer_profile(&formats(&["mkv"], &["hevc"]));
        let condition = &p["CodecProfiles"][0]["Conditions"][0];
        assert_eq!(p["CodecProfiles"][0]["Type"], "Video");
        assert_eq!(condition["Property"], "VideoRangeType");
        assert_eq!(condition["Condition"], "EqualsAny");
        let ranges: Vec<&str> = condition["Value"].as_str().unwrap().split('|').collect();
        for playable in [
            "SDR",
            "HDR10",
            "HDR10Plus",
            "HLG",
            "DOVIWithHDR10",
            "DOVIWithSDR",
        ] {
            assert!(ranges.contains(&playable), "{playable} plays: {ranges:?}");
        }
        for playable in ["DOVIWithEL", "DOVIWithELHDR10Plus"] {
            assert!(
                ranges.contains(&playable),
                "{playable} plays its base layer"
            );
        }
        for converted in ["DOVI", "DOVIInvalid"] {
            assert!(!ranges.contains(&converted), "{converted} is converted");
        }
    }

    #[cfg(gst_player)]
    #[test]
    fn gstreamer_converts_only_into_what_it_plays() {
        // VP9 and Opus in WebM, as the good plugins alone play: nothing the server writes.
        let good_only = formats(&["mkv", "webm"], &["vp9"]);
        assert_eq!(
            conversion_for(&good_only),
            None,
            "no H.264, HEVC or AV1 decoder"
        );
        let p = gstreamer_profile(&good_only);
        assert_eq!(p["TranscodingProfiles"], json!([]), "no conversion offered");
        // With libav: H.264 and AAC, written in Matroska.
        let mut libav = formats(&["mkv", "mp4", "mp3"], &["h264", "hevc", "vp9"]);
        libav.audio = vec!["aac", "mp3"];
        let conversion = conversion_for(&libav).unwrap();
        assert_eq!(conversion.container, "mkv");
        assert_eq!(conversion.video, ["h264", "hevc"]);
        assert_eq!(conversion.audio, "aac");
        assert_eq!(music_for(&libav), Some(("mp3", "mp3")));
        let p = gstreamer_profile(&libav);
        assert_eq!(p["TranscodingProfiles"][0]["VideoCodec"], "h264,hevc");
        assert_eq!(p["TranscodingProfiles"][0]["MaxAudioChannels"], "6");
        assert_eq!(p["TranscodingProfiles"][1]["Container"], "mp3");
    }

    /// The good plugins alone: MP3 plays, no video the server writes does. Music still converts.
    #[cfg(gst_player)]
    #[test]
    fn music_converts_without_any_video_decoder() {
        let mut good_only = formats(&["mkv", "webm", "mp3"], &["vp9"]);
        good_only.audio = vec!["mp3", "opus"];
        assert_eq!(conversion_for(&good_only), None);
        assert_eq!(music_for(&good_only), Some(("mp3", "mp3")));
        let p = gstreamer_profile(&good_only);
        let transcodes = p["TranscodingProfiles"].as_array().unwrap();
        assert_eq!(transcodes.len(), 1, "music only");
        assert_eq!(transcodes[0]["Type"], "Audio");
        assert_eq!(transcodes[0]["Container"], "mp3");
    }

    #[cfg(gst_player)]
    #[test]
    fn gstreamer_converts_10_bit_its_decoders_refuse() {
        let mut openh264 = formats(&["mkv"], &["h264"]);
        openh264.eight_bit_only = vec!["h264"];
        let p = gstreamer_profile(&openh264);
        let limit = &p["CodecProfiles"][1];
        assert_eq!(limit["Codec"], "h264");
        assert_eq!(limit["Conditions"][0]["Property"], "VideoBitDepth");
        assert_eq!(limit["Conditions"][0]["Condition"], "LessThanEqual");
        assert_eq!(limit["Conditions"][0]["Value"], "8");
    }

    #[test]
    fn text_subtitles_arrive_as_files_and_bitmaps_are_burned_in() {
        let p = device_profile();
        let method = |format: &str| {
            p["SubtitleProfiles"]
                .as_array()
                .unwrap()
                .iter()
                .find(|s| s["Format"] == format)
                .map(|s| s["Method"].as_str().unwrap().to_owned())
        };
        assert_eq!(method("subrip").as_deref(), Some("External"));
        assert_eq!(method("ass").as_deref(), Some("External"));
        assert_eq!(method("pgssub").as_deref(), Some("Encode"));
        assert_eq!(method("dvdsub").as_deref(), Some("Encode"));
    }
}
