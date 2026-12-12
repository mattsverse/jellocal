//! Styled ASS and SSA tracks keep their script for libass. Other text tracks arrive as
//! `WebVTT`. Bitmap tracks (PGS, DVD) are burned into a transcode by the server.

mod ass;
pub use ass::Ass;

use crate::jellyfin::MediaSourceInfo;
use serde::{Deserialize, Serialize};

/// Old download records predate native rendering and always hold `WebVTT`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    #[default]
    Vtt,
    /// A fallback where Jellyfin discarded the original ASS glyph positions.
    ConvertedAss,
    Ass,
    Ssa,
}

impl Format {
    fn for_stream(stream: &crate::jellyfin::MediaStream) -> Self {
        // Jellyfin can report both codecs as "ass". Requesting the wrong extension
        // for an external script can make the server rewrite all its styles.
        let extension = stream
            .path
            .as_deref()
            .filter(|_| stream.is_external)
            .and_then(|path| path.rsplit_once('.'))
            .map(|(_, ext)| ext);
        for name in [extension, stream.codec.as_deref()].into_iter().flatten() {
            if name.eq_ignore_ascii_case("ssa") {
                return Self::Ssa;
            }
            if name.eq_ignore_ascii_case("ass") {
                return Self::Ass;
            }
        }
        Self::Vtt
    }

    pub const fn styled(self) -> bool {
        matches!(self, Self::Ass | Self::Ssa)
    }

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Vtt | Self::ConvertedAss => "vtt",
            Self::Ass => "ass",
            Self::Ssa => "ssa",
        }
    }
}

/// A subtitle track an item offers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    /// The stream's index in its media source, which the server's subtitle URLs take.
    pub index: i32,
    pub label: String,
    /// An ISO 639-2 code (`eng`), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default)]
    pub forced: bool,
    /// The track the server picks for this user (their language and subtitle mode).
    #[serde(default)]
    pub default: bool,
    /// Text the app draws itself; otherwise bitmaps, which only a transcode can show.
    pub text: bool,
    #[serde(default)]
    pub format: Format,
    /// A download's copy of it, a file beside the media.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

/// The subtitle tracks of `source`, in its order.
pub fn tracks(source: &MediaSourceInfo) -> Vec<Track> {
    source
        .media_streams
        .iter()
        .filter(|s| s.is_subtitle())
        .map(|s| {
            let language = s
                .language
                .clone()
                .filter(|l| !l.is_empty() && !l.eq_ignore_ascii_case("und"));
            let label = [&s.display_title, &s.title, &language]
                .into_iter()
                .flatten()
                .find(|l| !l.trim().is_empty())
                .map_or_else(|| format!("Track {}", s.index), |l| l.trim().to_owned());
            Track {
                index: s.index,
                label,
                language,
                forced: s.is_forced,
                default: source.default_subtitle_stream_index == Some(s.index),
                text: s.is_text_subtitle_stream,
                format: Format::for_stream(s),
                file: None,
            }
        })
        .collect()
}

/// The subtitle track to name when asking the server how to play an item with `chosen` showing:
/// a bitmap track to burn in, or -1 (none) when the server would otherwise burn in its own
/// default bitmap track. `None` when the server's first answer stands.
pub fn burn_in_request(tracks: &[Track], chosen: Option<i32>) -> Option<i32> {
    let bitmap = |t: &&Track| !t.text;
    tracks
        .iter()
        .filter(bitmap)
        .find(|t| Some(t.index) == chosen)
        .map_or_else(
            || {
                tracks
                    .iter()
                    .filter(bitmap)
                    .any(|t| t.default)
                    .then_some(-1)
            },
            |t| Some(t.index),
        )
}

/// The player's subtitle list: "Off", then each track by its label, numbered where labels
/// repeat so every entry reads differently.
pub fn menu(tracks: &[Track]) -> Vec<(String, Option<i32>)> {
    let mut entries = vec![(OFF.to_owned(), None)];
    for track in tracks {
        let mut label = track.label.clone();
        let mut n = 1;
        while entries.iter().any(|(l, _)| *l == label) {
            n += 1;
            label = format!("{} ({n})", track.label);
        }
        entries.push((label, Some(track.index)));
    }
    entries
}

const OFF: &str = "Off";

/// Which subtitles a new item starts with, kept in the settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preference {
    /// Whatever the server picks for the user (Jellyfin's own subtitle settings).
    #[default]
    Auto,
    Off,
    /// A track in this language (ISO 639-2), when the item has one; none otherwise.
    Language(String),
}

impl Preference {
    /// The track a new item starts with.
    pub fn choose(&self, tracks: &[Track]) -> Option<i32> {
        match self {
            Self::Off => None,
            Self::Auto => tracks.iter().find(|t| t.default).map(|t| t.index),
            // A full track before a forced one (only the foreign lines), text before bitmaps
            // (no transcode), then the server's own pick.
            Self::Language(lang) => tracks
                .iter()
                .filter(|t| {
                    t.language
                        .as_deref()
                        .is_some_and(|l| l.eq_ignore_ascii_case(lang))
                })
                .min_by_key(|t| (t.forced, !t.text, !t.default))
                .map(|t| t.index),
        }
    }

    /// What picking `track` (`None`: off) in the player says for later items. A track with no
    /// language says nothing, so the preference stays as it was.
    pub fn after_picking(track: Option<&Track>) -> Option<Self> {
        track.map_or(Some(Self::Off), |t| t.language.clone().map(Self::Language))
    }
}

/// One timed line (or lines) of a text track.
#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// A text track's cues, by start time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cues {
    cues: Vec<Cue>,
    /// The longest cue, which bounds how far back a cue still showing can have started.
    longest: f64,
}

impl Cues {
    /// Reads `WebVTT` or SRT. Styling (`<i>`, `{\an8}`) is dropped; cues that can't be read are
    /// skipped.
    pub fn parse(format: Format, source: &str) -> Self {
        let source = source.trim_start_matches('\u{feff}').replace("\r\n", "\n");
        let source = source.replace('\r', "\n");
        let mut cues = Vec::new();
        for block in source.split("\n\n") {
            let mut lines = block.lines().skip_while(|l| !l.contains("-->"));
            let Some((start, end)) = lines.next().and_then(timing) else {
                continue;
            };
            let text = lines
                .map(clean_line)
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            if end > start && !text.is_empty() {
                cues.push(Cue { start, end, text });
            }
        }
        cues.sort_by(|a, b| a.start.total_cmp(&b.start));
        if format == Format::ConvertedAss {
            remove_letter_effects(&mut cues);
        }
        let longest = cues.iter().map(|c| c.end - c.start).fold(0.0, f64::max);
        Self { cues, longest }
    }

    #[cfg(test)]
    pub const fn len(&self) -> usize {
        self.cues.len()
    }

    /// The text showing at `time` seconds: every cue on screen then, earliest first.
    pub fn text_at(&self, time: f64) -> Option<String> {
        let upto = self.cues.partition_point(|c| c.start <= time);
        let from = self.cues[..upto].partition_point(|c| c.start < time - self.longest);
        let showing: Vec<&str> = self.cues[from..upto]
            .iter()
            .filter(|c| c.end > time)
            .map(|c| c.text.as_str())
            .collect();
        (!showing.is_empty()).then(|| showing.join("\n"))
    }

    /// When, after `time`, the text on screen next changes.
    pub fn next_change(&self, time: f64) -> Option<f64> {
        let upto = self.cues.partition_point(|c| c.start <= time);
        let from = self.cues[..upto].partition_point(|c| c.start < time - self.longest);
        let next_start = self.cues.get(upto).map(|c| c.start);
        self.cues[from..upto]
            .iter()
            .map(|c| c.end)
            .filter(|end| *end > time)
            .chain(next_start)
            .reduce(f64::min)
    }
}

/// Jellyfin exports positioned ASS animations as overlapping single letters in animation
/// order. `WebVTT` has lost the positions needed to read them. Drop each glyph's whole cue
/// when three or more coincide, so the first and last letters don't flash on their own.
/// Ordinary short replies, even a pair of overlapping ones, stay intact.
fn remove_letter_effects(cues: &mut Vec<Cue>) {
    let mut active: Vec<usize> = Vec::new();
    for i in 0..cues.len() {
        if cues[i].text.chars().nth(1).is_some() {
            continue;
        }
        active.retain(|&j| cues[j].end > cues[i].start);
        active.push(i);
        if active.len() == 3 {
            for &j in &active {
                cues[j].text.clear();
            }
            // Only the two latest endings matter for detecting the next overlap.
            active.sort_unstable_by(|&a, &b| cues[b].end.total_cmp(&cues[a].end));
            active.pop();
        }
    }
    cues.retain(|cue| !cue.text.is_empty());
}

/// A cue's timing line, `00:01:02.500 --> 00:01:04.000 align:start` (or SRT's commas).
fn timing(line: &str) -> Option<(f64, f64)> {
    let (start, rest) = line.split_once("-->")?;
    let end = rest.split_whitespace().next()?;
    Some((timestamp(start.trim())?, timestamp(end)?))
}

/// `hh:mm:ss.fff` or `mm:ss.fff`, with a dot or a comma, in seconds.
fn timestamp(stamp: &str) -> Option<f64> {
    let stamp = stamp.replace(',', ".");
    let mut parts = stamp.rsplit(':');
    let seconds: f64 = parts.next()?.parse().ok()?;
    let minutes: u32 = parts.next()?.parse().ok()?;
    let hours: u32 = parts.next().map_or(Some(0), |h| h.parse().ok())?;
    if parts.next().is_some() || !seconds.is_finite() || seconds < 0.0 {
        return None;
    }
    Some(
        f64::from(hours)
            .mul_add(60.0, f64::from(minutes))
            .mul_add(60.0, seconds),
    )
}

/// A line of cue text without its markup: tags (`<i>`, `<c.yellow>`, `<00:01.000>`), ASS
/// overrides (`{\an8}`), and the common character references.
fn clean_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut skip_until = None;
    for c in line.chars() {
        match (skip_until, c) {
            (Some(end), c) if c == end => skip_until = None,
            (Some(_), _) => {}
            (None, '<') => skip_until = Some('>'),
            (None, '{') => skip_until = Some('}'),
            (None, c) => out.push(c),
        }
    }
    out.replace("\\N", " ")
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&lrm;", "\u{200e}")
        .replace("&rlm;", "\u{200f}")
        .replace("&amp;", "&")
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jellyfin::MediaStream;

    const VTT: &str = "WEBVTT\n\nNOTE this --> is not a cue\n\n\
        1\n00:00:01.000 --> 00:00:04.000 align:start\n<i>Hello</i> &amp; welcome\n\n\
        00:00:03.500 --> 00:00:06.000\n{\\an8}Overlap\nsecond line\n\n\
        01:00:00.000 --> 01:00:02.000\nAn hour in\n";

    #[test]
    fn reads_webvtt_cues_without_markup() {
        let cues = Cues::parse(Format::Vtt, VTT);
        assert_eq!(cues.len(), 3, "{cues:?}");
        assert_eq!(cues.text_at(0.5), None);
        assert_eq!(cues.text_at(1.0).as_deref(), Some("Hello & welcome"));
        assert_eq!(
            cues.text_at(3.75).as_deref(),
            Some("Hello & welcome\nOverlap\nsecond line"),
            "overlapping cues both show, earliest first"
        );
        assert_eq!(cues.text_at(4.0).as_deref(), Some("Overlap\nsecond line"));
        assert_eq!(cues.text_at(6.0), None, "a cue ends at its end time");
        assert_eq!(cues.text_at(3601.0).as_deref(), Some("An hour in"));
    }

    #[test]
    fn animated_letters_do_not_scramble_the_lyric() {
        let lyric = "I'll be your contradiction";
        let mut vtt = format!("WEBVTT\n\n00:01.000 --> 00:06.000\n{lyric}\n\n");
        for letter in "NATITAIDICCOICODRIOAAITRDOONNNTDIONRATCNTTOI".chars() {
            vtt.push_str("00:02.000 --> 00:05.000\n");
            vtt.push(letter);
            vtt.push_str("\n\n");
        }
        let cues = Cues::parse(Format::ConvertedAss, &vtt);
        assert_eq!(cues.text_at(3.0).as_deref(), Some(lyric));
        assert_eq!(cues.next_change(1.0), Some(6.0), "ignore animation timing");
    }

    #[test]
    fn staggered_letters_do_not_flash_as_the_effect_starts_or_ends() {
        let vtt = "WEBVTT\n\n00:01.000 --> 00:05.000\nn\n\n\
            00:01.100 --> 00:05.100\no\n\n\
            00:01.200 --> 00:05.200\nw\n\n\
            00:01.100 --> 00:05.100\nYou got me speechless";
        let plain = Cues::parse(Format::Vtt, vtt);
        assert_eq!(plain.len(), 4, "keep every cue in native WebVTT");
        let cues = Cues::parse(Format::ConvertedAss, vtt);
        assert_eq!(cues.text_at(1.05), None);
        for at in [1.15, 2.0, 5.05] {
            assert_eq!(cues.text_at(at).as_deref(), Some("You got me speechless"));
        }
        assert_eq!(cues.text_at(5.15), None);
    }

    #[test]
    fn short_dialogue_keeps_its_line_breaks() {
        let cues = Cues::parse(
            Format::ConvertedAss,
            "00:00.000 --> 00:02.000\nえ\n\n00:00.500 --> 00:03.000\n?\n\n00:01.000 --> 00:03.000\nHello",
        );
        assert_eq!(cues.text_at(1.0).as_deref(), Some("え\n?\nHello"));
    }

    #[test]
    fn consecutive_single_characters_are_not_an_effect() {
        let cues = Cues::parse(
            Format::ConvertedAss,
            "00:00.000 --> 00:01.000\n3\n\n00:01.000 --> 00:02.000\n2\n\n00:02.000 --> 00:03.000\n1",
        );
        assert_eq!(cues.text_at(0.5).as_deref(), Some("3"));
        assert_eq!(cues.text_at(1.0).as_deref(), Some("2"));
        assert_eq!(cues.text_at(2.0).as_deref(), Some("1"));
    }

    #[test]
    fn reads_srt_with_crlf_and_a_bom() {
        let srt = "\u{feff}1\r\n00:00:02,500 --> 00:00:03,000\r\nOne\r\n\r\n\
            2\r\n00:01:00,000 --> 00:01:01,250\r\nTwo <b>bold</b>\r\n";
        let cues = Cues::parse(Format::Vtt, srt);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues.text_at(2.75).as_deref(), Some("One"));
        assert_eq!(cues.text_at(61.0).as_deref(), Some("Two bold"));
    }

    #[test]
    fn skips_cues_it_cannot_read() {
        let cues = Cues::parse(
            Format::Vtt,
            "WEBVTT\n\nxx:00 --> 00:01.000\nbad\n\n00:05.000 --> 00:04.000\nbackwards\n\n00:00.000 --> 00:01.000\n<i></i>\n",
        );
        assert_eq!(cues.len(), 0, "{cues:?}");
        assert_eq!(Cues::parse(Format::Vtt, "").text_at(0.0), None);
    }

    #[test]
    fn says_when_the_text_next_changes() {
        let cues = Cues::parse(Format::Vtt, VTT);
        assert_eq!(cues.next_change(0.0), Some(1.0));
        assert_eq!(cues.next_change(1.0), Some(3.5));
        assert_eq!(cues.next_change(3.6), Some(4.0));
        assert_eq!(cues.next_change(5.0), Some(6.0));
        assert_eq!(cues.next_change(7.0), Some(3600.0));
        assert_eq!(cues.next_change(3602.0), None);
    }

    fn stream(index: i32, lang: Option<&str>, text: bool, forced: bool) -> MediaStream {
        MediaStream {
            index,
            kind: "Subtitle".into(),
            language: lang.map(Into::into),
            display_title: lang.map(|l| format!("{l} - Subtitle")),
            is_text_subtitle_stream: text,
            is_forced: forced,
            ..Default::default()
        }
    }

    #[test]
    fn lists_subtitle_tracks_with_the_servers_default() {
        let source = MediaSourceInfo {
            media_streams: vec![
                MediaStream {
                    index: 0,
                    kind: "Video".into(),
                    ..Default::default()
                },
                stream(2, Some("eng"), true, false),
                stream(3, Some("und"), false, false),
            ],
            default_subtitle_stream_index: Some(2),
            ..Default::default()
        };
        let tracks = tracks(&source);
        assert_eq!(tracks.len(), 2, "only subtitle streams");
        assert_eq!(tracks[0].label, "eng - Subtitle");
        assert!(tracks[0].default && tracks[0].text);
        assert_eq!(tracks[1].language, None, "`und` is no language");
        assert_eq!(tracks[1].label, "und - Subtitle");
        let bare = MediaSourceInfo {
            media_streams: vec![stream(5, None, true, false)],
            ..Default::default()
        };
        assert_eq!(super::tracks(&bare)[0].label, "Track 5");
    }

    #[test]
    fn preference_picks_a_track() {
        let source = MediaSourceInfo {
            media_streams: vec![
                stream(2, Some("eng"), true, true),
                stream(3, Some("fre"), false, false),
                stream(4, Some("eng"), false, false),
                stream(5, Some("eng"), true, false),
                stream(6, Some("fre"), true, false),
            ],
            default_subtitle_stream_index: Some(6),
            ..Default::default()
        };
        let tracks = tracks(&source);
        assert_eq!(Preference::Auto.choose(&tracks), Some(6));
        assert_eq!(Preference::Off.choose(&tracks), None);
        assert_eq!(
            Preference::Language("ENG".into()).choose(&tracks),
            Some(5),
            "full text before bitmaps before forced"
        );
        assert_eq!(Preference::Language("ger".into()).choose(&tracks), None);
        assert_eq!(Preference::Auto.choose(&[]), None);

        assert_eq!(Preference::after_picking(None), Some(Preference::Off));
        assert_eq!(
            Preference::after_picking(Some(&tracks[1])),
            Some(Preference::Language("fre".into()))
        );
        let unnamed = Track {
            language: None,
            ..tracks[0].clone()
        };
        assert_eq!(Preference::after_picking(Some(&unnamed)), None);
    }

    #[test]
    fn asks_for_burn_in_only_when_the_servers_answer_would_be_wrong() {
        let source = |default| MediaSourceInfo {
            media_streams: vec![
                stream(2, Some("eng"), true, false),
                stream(3, Some("fre"), false, false),
            ],
            default_subtitle_stream_index: default,
            ..Default::default()
        };
        let text_default = tracks(&source(Some(2)));
        assert_eq!(burn_in_request(&text_default, Some(2)), None);
        assert_eq!(burn_in_request(&text_default, None), None);
        assert_eq!(burn_in_request(&text_default, Some(3)), Some(3));
        // The server would burn in its bitmap default whatever is shown, so it's told.
        let bitmap_default = tracks(&source(Some(3)));
        assert_eq!(burn_in_request(&bitmap_default, None), Some(-1));
        assert_eq!(burn_in_request(&bitmap_default, Some(2)), Some(-1));
        assert_eq!(burn_in_request(&bitmap_default, Some(3)), Some(3));
    }

    #[test]
    fn menu_entries_read_differently() {
        let track = |index: i32, label: &str| Track {
            index,
            label: label.into(),
            language: None,
            forced: false,
            default: false,
            text: true,
            format: Format::Vtt,
            file: None,
        };
        let menu = menu(&[track(2, "English"), track(3, "English"), track(4, "Off")]);
        let labels: Vec<&str> = menu.iter().map(|(l, _)| l.as_str()).collect();
        assert_eq!(labels, ["Off", "English", "English (2)", "Off (2)"]);
        assert_eq!(menu[0].1, None);
        assert_eq!(menu[2].1, Some(3));
    }

    #[test]
    fn preference_round_trips_through_json() {
        for p in [
            Preference::Auto,
            Preference::Off,
            Preference::Language("eng".into()),
        ] {
            let json = serde_json::to_string(&p).unwrap();
            assert_eq!(serde_json::from_str::<Preference>(&json).unwrap(), p);
        }
    }
}
