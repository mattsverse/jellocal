//! What this build can decode, told to Jellyfin as a `DeviceProfile` so the server picks direct
//! play or a transcode it knows we can open.
//!
//! - `GStreamer` (Linux, and macOS or Windows with the `gstreamer` feature) takes nearly any
//!   container and codec when the usual plugin sets (good, bad, libav) are installed.
//! - Otherwise macOS plays through `AVFoundation`: MP4/MOV with H.264/HEVC, and HLS. No Matroska.
//! - Otherwise Windows plays through Media Foundation: MP4/MOV/MKV with H.264/HEVC.
//!
//! Rune's player always plays a file's default audio track, so with it another track is streamed
//! by the server (see [`super::Client::playback_info`]). `GStreamer` switches between a file's
//! tracks itself.

use serde_json::{Value, json};

/// Whether playback goes through `GStreamer` (see [`crate::player`]).
const GSTREAMER: bool = cfg!(gst_player);

/// Containers this platform's player opens from a local file or a progressive HTTP stream.
pub const fn local_containers() -> &'static [&'static str] {
    if GSTREAMER {
        &[
            "mkv", "webm", "mp4", "m4v", "mov", "avi", "ts", "m2ts", "mpegts", "wmv", "asf", "flv",
            "ogv", "3gp", "mp3", "aac", "m4a", "m4b", "flac", "wav", "ogg", "oga", "opus", "wma",
            "aiff", "aif", "alac",
        ]
    } else if cfg!(target_os = "macos") {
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
    if cfg!(target_os = "macos") && !GSTREAMER {
        "mp4"
    } else {
        "mkv"
    }
}

/// The extension to use for a source in `container` (which may list several): the first of this
/// platform's containers it names, so `"mov,mp4,m4a"` saves as `.mp4`.
pub fn preferred_ext(container: &str) -> Option<&'static str> {
    let listed: Vec<String> = container
        .split(',')
        .map(|c| c.trim().to_ascii_lowercase())
        .collect();
    local_containers()
        .iter()
        .copied()
        .find(|c| listed.iter().any(|l| l == c))
}

/// Whether Jellyfin's `container` field (which may list several, `"mov,mp4,m4a"`) names one
/// we open.
pub fn container_is_local(container: &str) -> bool {
    container
        .split(',')
        .map(str::trim)
        .any(|c| local_containers().contains(&c.to_ascii_lowercase().as_str()))
}

/// A progressive H.264/AAC Matroska stream, for players that open MKV over HTTP.
fn mkv_transcode() -> Value {
    json!({
        "Container": "mkv",
        "Type": "Video",
        "Protocol": "http",
        "VideoCodec": "h264",
        "AudioCodec": "aac",
        "Context": "Streaming",
        "MaxAudioChannels": "2",
    })
}

/// Whether this platform's player switches between the audio tracks within a file.
pub const SWITCHES_AUDIO_IN_FILE: bool = GSTREAMER;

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
    let (video_direct, audio_codecs, transcode) = if GSTREAMER {
        (
            // No codec lists: GStreamer decodes whatever its installed plugins cover.
            json!({"Container": local_containers().join(","), "Type": "Video"}),
            "",
            mkv_transcode(),
        )
    } else if cfg!(target_os = "macos") {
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
            mkv_transcode(),
        )
    };
    let mut audio_direct = json!({"Container": local_containers().join(","), "Type": "Audio"});
    if !audio_codecs.is_empty() {
        audio_direct["AudioCodec"] = json!(audio_codecs);
    }
    json!({
        "Name": "Jellocal",
        "MaxStreamingBitrate": 120_000_000,
        "MaxStaticBitrate": 120_000_000,
        "DirectPlayProfiles": [video_direct, audio_direct],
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
        "CodecProfiles": [],
        "SubtitleProfiles": subtitle_profiles(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mp4_plays_everywhere_and_multi_container_strings_match() {
        assert!(container_is_local("mp4"));
        assert!(container_is_local("mov,mp4,m4a,3gp,3g2,mj2"));
        assert!(!container_is_local("nonsense"));
        assert_eq!(preferred_ext("mov,mp4,m4a,3gp,3g2,mj2"), Some("mp4"));
        assert_eq!(preferred_ext("nonsense"), None);
    }

    #[test]
    fn profile_has_direct_and_transcode_entries() {
        let p = device_profile();
        assert_eq!(p["DirectPlayProfiles"].as_array().unwrap().len(), 2);
        assert_eq!(p["TranscodingProfiles"][0]["Type"], "Video");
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
