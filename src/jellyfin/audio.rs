//! Audio tracks: naming them for the menus, and choosing one by the user's preferred language.
//!
//! A track is known by its Jellyfin stream index (what `AudioStreamIndex` takes). Languages are
//! compared by name, so the two ISO 639-2 codes some languages have (`fre`/`fra`) and the
//! two-letter ones (`fr`) count as the same.

use super::types::{MediaSourceInfo, MediaStream};

/// One audio track as the menus show it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioTrack {
    /// The stream's index in the file, as Jellyfin numbers streams.
    pub index: i32,
    /// "English · AC3 5.1 · Commentary". Unique within a source's tracks.
    pub label: String,
    pub language: Option<String>,
}

/// `source`'s audio tracks in the file's order, each with a label no other track has.
pub fn tracks(source: &MediaSourceInfo) -> Vec<AudioTrack> {
    let streams = source.audio_streams();
    let labels: Vec<String> = streams.iter().map(|s| label(s)).collect();
    streams
        .iter()
        .zip(&labels)
        .enumerate()
        .map(|(n, (s, l))| {
            let repeated = labels.iter().filter(|other| *other == l).count() > 1;
            AudioTrack {
                index: s.index,
                label: if repeated {
                    format!("{l} · Track {}", n + 1)
                } else {
                    l.clone()
                },
                language: known_language(s).map(str::to_owned),
            }
        })
        .collect()
}

/// The track to play or keep: the first in `preferred` language (the one flagged default when
/// several are), else the one the server would play.
pub fn pick(source: &MediaSourceInfo, preferred: Option<&str>) -> Option<i32> {
    let audio = source.audio_streams();
    let server_default = source
        .default_audio_stream_index
        .filter(|i| audio.iter().any(|s| s.index == *i))
        .or_else(|| source.file_default_audio());
    if let Some(want) = preferred {
        let matching: Vec<&&MediaStream> = audio
            .iter()
            .filter(|s| known_language(s).is_some_and(|l| same_language(l, want)))
            .collect();
        let best = matching
            .iter()
            .find(|s| Some(s.index) == server_default)
            .or_else(|| matching.iter().find(|s| s.is_default))
            .or_else(|| matching.first());
        if let Some(s) = best {
            return Some(s.index);
        }
    }
    server_default
}

/// Where the track with stream `index` comes among the file's audio tracks (0 for the first),
/// which is how players that switch within the file number them.
pub fn ordinal(source: &MediaSourceInfo, index: i32) -> Option<usize> {
    source.audio_streams().iter().position(|s| s.index == index)
}

/// The language a stream is tagged with, unless it's missing or "undetermined".
fn known_language(s: &MediaStream) -> Option<&str> {
    s.language
        .as_deref()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.eq_ignore_ascii_case("und"))
}

pub fn same_language(a: &str, b: &str) -> bool {
    match (language_name(a), language_name(b)) {
        (Some(x), Some(y)) => x == y,
        _ => a.eq_ignore_ascii_case(b),
    }
}

/// "English · AC3 5.1 · Commentary": language, codec and channels, and the track's own title
/// when it says something more.
fn label(s: &MediaStream) -> String {
    let language = known_language(s).map_or_else(
        || "Unknown language".to_owned(),
        |code| language_name(code).map_or_else(|| code.to_ascii_uppercase(), str::to_owned),
    );
    let mut parts = vec![language.clone()];
    let tech: Vec<String> = [s.codec.as_deref().map(codec_name), channels(s)]
        .into_iter()
        .flatten()
        .collect();
    if !tech.is_empty() {
        parts.push(tech.join(" "));
    }
    if let Some(title) = s
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case(&language))
    {
        parts.push(title.to_owned());
    }
    parts.join(" · ")
}

fn codec_name(codec: &str) -> String {
    let lower = codec.to_ascii_lowercase();
    match lower.as_str() {
        "eac3" => "E-AC3".to_owned(),
        "truehd" => "TrueHD".to_owned(),
        "opus" => "Opus".to_owned(),
        "vorbis" => "Vorbis".to_owned(),
        c if c.starts_with("pcm") => "PCM".to_owned(),
        _ => codec.to_ascii_uppercase(),
    }
}

fn channels(s: &MediaStream) -> Option<String> {
    let layout = s
        .channel_layout
        .as_deref()
        .map(|l| l.split('(').next().unwrap_or(l).trim().to_ascii_lowercase());
    match (layout.as_deref(), s.channels) {
        (Some("mono"), _) | (None, Some(1)) => Some("Mono".to_owned()),
        (Some("stereo"), _) | (None, Some(2)) => Some("Stereo".to_owned()),
        (Some(l), _) if l.contains('.') => Some(l.to_owned()),
        (_, Some(6)) => Some("5.1".to_owned()),
        (_, Some(8)) => Some("7.1".to_owned()),
        (_, Some(n)) if n > 0 => Some(format!("{n} ch")),
        _ => None,
    }
}

/// The English name of a language from its ISO 639-1 or 639-2 code, for the common ones.
pub fn language_name(code: &str) -> Option<&'static str> {
    const NAMES: &[(&[&str], &str)] = &[
        (&["eng", "en"], "English"),
        (&["fre", "fra", "fr"], "French"),
        (&["ger", "deu", "de"], "German"),
        (&["spa", "es"], "Spanish"),
        (&["ita", "it"], "Italian"),
        (&["por", "pt"], "Portuguese"),
        (&["dut", "nld", "nl"], "Dutch"),
        (&["jpn", "ja"], "Japanese"),
        (&["kor", "ko"], "Korean"),
        (&["chi", "zho", "zh"], "Chinese"),
        (&["rus", "ru"], "Russian"),
        (&["ukr", "uk"], "Ukrainian"),
        (&["pol", "pl"], "Polish"),
        (&["cze", "ces", "cs"], "Czech"),
        (&["hun", "hu"], "Hungarian"),
        (&["gre", "ell", "el"], "Greek"),
        (&["tur", "tr"], "Turkish"),
        (&["ara", "ar"], "Arabic"),
        (&["heb", "he"], "Hebrew"),
        (&["hin", "hi"], "Hindi"),
        (&["tha", "th"], "Thai"),
        (&["swe", "sv"], "Swedish"),
        (&["nor", "nob", "nno", "no", "nb", "nn"], "Norwegian"),
        (&["dan", "da"], "Danish"),
        (&["fin", "fi"], "Finnish"),
        (&["ice", "isl", "is"], "Icelandic"),
        (&["rum", "ron", "ro"], "Romanian"),
        (&["cat", "ca"], "Catalan"),
        (&["vie", "vi"], "Vietnamese"),
        (&["ind", "id"], "Indonesian"),
    ];
    let code = code.trim().to_ascii_lowercase();
    NAMES
        .iter()
        .find(|(codes, _)| codes.contains(&code.as_str()))
        .map(|(_, name)| *name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(index: i32, language: Option<&str>, default: bool) -> MediaStream {
        MediaStream {
            index,
            kind: "Audio".into(),
            codec: Some("ac3".into()),
            language: language.map(Into::into),
            channels: Some(6),
            is_default: default,
            ..Default::default()
        }
    }

    fn source(streams: Vec<MediaStream>) -> MediaSourceInfo {
        let mut all = vec![MediaStream {
            index: 0,
            kind: "Video".into(),
            ..Default::default()
        }];
        all.extend(streams);
        MediaSourceInfo {
            id: "ms".into(),
            media_streams: all,
            ..Default::default()
        }
    }

    #[test]
    fn labels_say_language_codec_channels_and_title() {
        let s = source(vec![
            stream(1, Some("eng"), true),
            MediaStream {
                title: Some("Director's Commentary".into()),
                codec: Some("aac".into()),
                channels: Some(2),
                ..stream(2, Some("eng"), false)
            },
            MediaStream {
                title: Some("Français".into()),
                channel_layout: Some("5.1(side)".into()),
                ..stream(3, Some("fre"), false)
            },
            MediaStream {
                codec: Some("truehd".into()),
                channels: Some(8),
                ..stream(4, Some("und"), false)
            },
            MediaStream {
                title: Some("English".into()),
                ..stream(5, Some("en"), false)
            },
        ]);
        let labels: Vec<String> = tracks(&s).into_iter().map(|t| t.label).collect();
        assert_eq!(
            labels,
            [
                "English · AC3 5.1 · Track 1",
                "English · AAC Stereo · Director's Commentary",
                "French · AC3 5.1 · Français",
                "Unknown language · TrueHD 7.1",
                "English · AC3 5.1 · Track 5",
            ],
            "a title only shows when it adds something, and repeats are told apart"
        );
    }

    #[test]
    fn picks_the_preferred_language_else_the_server_default() {
        let mut s = source(vec![
            stream(1, Some("eng"), true),
            stream(2, Some("fra"), false),
            stream(3, Some("fre"), false),
        ]);
        assert_eq!(pick(&s, None), Some(1), "the file's default");
        assert_eq!(
            pick(&s, Some("fre")),
            Some(2),
            "fra and fre are one language"
        );
        assert_eq!(pick(&s, Some("fr")), Some(2));
        assert_eq!(pick(&s, Some("jpn")), Some(1), "no Japanese: the default");
        s.default_audio_stream_index = Some(3);
        assert_eq!(pick(&s, None), Some(3), "the server's choice for this user");
        assert_eq!(
            pick(&s, Some("fre")),
            Some(3),
            "of two French tracks, the one the server would play"
        );
        assert_eq!(ordinal(&s, 3), Some(2));
        assert_eq!(ordinal(&s, 0), None, "the video isn't an audio track");
        assert_eq!(pick(&source(Vec::new()), Some("eng")), None);
    }

    #[test]
    fn external_audio_is_not_a_track_of_the_file() {
        let s = source(vec![
            stream(1, Some("eng"), false),
            MediaStream {
                is_external: true,
                ..stream(2, Some("ger"), false)
            },
        ]);
        assert_eq!(tracks(&s).len(), 1);
        assert_eq!(pick(&s, Some("ger")), Some(1));
        assert_eq!(
            s.file_default_audio(),
            Some(1),
            "the first when none is flagged"
        );
    }
}
