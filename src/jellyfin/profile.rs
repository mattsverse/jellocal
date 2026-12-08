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
use crate::player::formats::{self, Formats};
use serde_json::{Value, json};

/// Containers this platform's player opens from a local file or a progressive HTTP stream.
#[cfg(all(gst_player, not(test)))]
pub fn local_containers() -> &'static [&'static str] {
    &formats::installed().containers
}

/// Tests get the same containers whatever plugins the machine has (CI's Linux job has none).
#[cfg(all(gst_player, test))]
pub const fn local_containers() -> &'static [&'static str] {
    &[
        "mkv", "webm", "mp4", "m4v", "mov", "m4a", "mp3", "aac", "flac", "ogg", "wav",
    ]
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

/// The container a transcoded *file* (an offline download Jellyfin has to convert) is written in.
pub const fn download_transcode_container() -> &'static str {
    if cfg!(target_os = "macos") && !cfg!(gst_player) {
        "mp4"
    } else {
        "mkv"
    }
}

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

/// A progressive H.264/AAC Matroska stream of up to `channels` audio channels, for players that
/// open MKV over HTTP.
fn mkv_transcode(channels: u8) -> Value {
    json!({
        "Container": "mkv",
        "Type": "Video",
        "Protocol": "http",
        "VideoCodec": "h264",
        "AudioCodec": "aac",
        "Context": "Streaming",
        "MaxAudioChannels": channels.to_string(),
    })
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
        gstreamer_profile(formats::installed())
    }
    #[cfg(not(gst_player))]
    {
        rune_profile()
    }
}

/// The profile around this player's direct play, video transcode and codec conditions.
fn profile(direct: &[Value], transcode: &Value, codecs: &[Value]) -> Value {
    json!({
        "Name": "Jellocal",
        "MaxStreamingBitrate": 120_000_000,
        "MaxStaticBitrate": 120_000_000,
        "DirectPlayProfiles": direct,
        "TranscodingProfiles": [
            transcode,
            {
                "Container": "mp3",
                "Type": "Audio",
                "Protocol": "http",
                "AudioCodec": "mp3",
                "Context": "Streaming",
                "MaxAudioChannels": "2",
            },
        ],
        "ContainerProfiles": [],
        "CodecProfiles": codecs,
        "SubtitleProfiles": subtitle_profiles(),
    })
}

/// `GStreamer`: what its plugins handle, and only SDR video, since frames reach Rune as 8-bit
/// BT.601/709 and HDR would show washed out. HDR is converted, which tone-maps it when the
/// server has tone mapping on. A Dolby Vision file with an SDR base layer plays as SDR.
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
    let sdr_only = json!({
        "Type": "Video",
        "Conditions": [{
            "Condition": "EqualsAny",
            "Property": "VideoRangeType",
            "Value": "SDR|DOVIWithSDR",
            // A server too old to know the range lets the video play as it is.
            "IsRequired": false,
        }],
    });
    // GStreamer downmixes to the output device itself, so a conversion keeps 5.1.
    profile(&direct, &mkv_transcode(6), &[sdr_only])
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
            mkv_transcode(2),
        )
    };
    let audio_direct = json!({
        "Container": local_containers().join(","),
        "Type": "Audio",
        "AudioCodec": audio_codecs,
    });
    profile(&[video_direct, audio_direct], &transcode, &[])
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
    fn gstreamer_asks_for_hdr_to_be_converted() {
        let p = gstreamer_profile(&formats(&["mkv"], &["hevc"]));
        let condition = &p["CodecProfiles"][0]["Conditions"][0];
        assert_eq!(p["CodecProfiles"][0]["Type"], "Video");
        assert_eq!(condition["Property"], "VideoRangeType");
        assert_eq!(condition["Condition"], "EqualsAny");
        assert_eq!(condition["Value"], "SDR|DOVIWithSDR");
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
