//! Chapters and skippable segments: which chapter a time falls in, where the previous and next
//! chapter keys go, which intro, recap or credits the player is inside, and what to do there.

use crate::jellyfin::{ChapterInfo, MediaSegment, SegmentKind};
use serde::{Deserialize, Serialize};

/// Further into a chapter than this, "previous chapter" goes back to its start; closer, to the
/// chapter before (as a CD player's back button does).
const RESTART_AFTER: f64 = 3.0;
/// A segment with less than this left isn't worth offering to skip (and an auto-skip that
/// lands just short of its end mustn't fire again).
const SEGMENT_TAIL: f64 = 1.0;

/// A chapter as the player shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Chapter {
    pub start: f64,
    pub title: String,
}

/// `info` in time order, named ("Chapter 3" when the server gives no name), leaving out any
/// that start past `duration`.
pub fn chapters(info: &[ChapterInfo], duration: Option<f64>) -> Vec<Chapter> {
    let mut list: Vec<Chapter> = info
        .iter()
        .enumerate()
        .map(|(i, c)| Chapter {
            start: c.start_seconds(),
            title: c
                .name
                .clone()
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| format!("Chapter {}", i + 1)),
        })
        .filter(|c| duration.is_none_or(|d| c.start < d))
        .collect();
    list.sort_by(|a, b| a.start.total_cmp(&b.start));
    list
}

/// The chapter `time` is in: the last one starting at or before it.
pub fn current(chapters: &[Chapter], time: f64) -> Option<usize> {
    chapters.iter().rposition(|c| c.start <= time)
}

/// Where "previous chapter" goes from `time`: this chapter's start, or the one before's when
/// `time` is close to it.
pub fn previous_start(chapters: &[Chapter], time: f64) -> Option<f64> {
    chapters
        .iter()
        .rev()
        .find(|c| c.start + RESTART_AFTER <= time)
        .map(|c| c.start)
        .or_else(|| (!chapters.is_empty()).then_some(0.0))
}

/// Where "next chapter" goes from `time`, if there's a chapter after it.
pub fn next_start(chapters: &[Chapter], time: f64) -> Option<f64> {
    // A little slack: after a seek to a chapter's start, the player may report a hair before it.
    chapters.iter().map(|c| c.start).find(|s| *s > time + 0.5)
}

/// What to do when playback reaches a kind of segment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentAction {
    /// Offer a "Skip intro" button while inside it.
    #[default]
    ShowButton,
    /// Jump past it without asking.
    Skip,
    /// Play it as any other part.
    Nothing,
}

impl SegmentAction {
    pub const ALL: [Self; 3] = [Self::ShowButton, Self::Skip, Self::Nothing];

    pub const fn label(self) -> &'static str {
        match self {
            Self::ShowButton => "Show button",
            Self::Skip => "Skip",
            Self::Nothing => "Do nothing",
        }
    }
}

/// The segment kinds the player acts on, in the order Settings lists them.
pub const SKIPPABLE: [SegmentKind; 5] = [
    SegmentKind::Intro,
    SegmentKind::Recap,
    SegmentKind::Outro,
    SegmentKind::Preview,
    SegmentKind::Commercial,
];

/// What to do at each kind of segment, as chosen in Settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkipSettings {
    pub intro: SegmentAction,
    pub recap: SegmentAction,
    pub outro: SegmentAction,
    pub preview: SegmentAction,
    pub commercial: SegmentAction,
}

impl SkipSettings {
    pub const fn action(self, kind: SegmentKind) -> SegmentAction {
        match kind {
            SegmentKind::Intro => self.intro,
            SegmentKind::Recap => self.recap,
            SegmentKind::Outro => self.outro,
            SegmentKind::Preview => self.preview,
            SegmentKind::Commercial => self.commercial,
            SegmentKind::Unknown => SegmentAction::Nothing,
        }
    }

    pub const fn set(&mut self, kind: SegmentKind, action: SegmentAction) {
        match kind {
            SegmentKind::Intro => self.intro = action,
            SegmentKind::Recap => self.recap = action,
            SegmentKind::Outro => self.outro = action,
            SegmentKind::Preview => self.preview = action,
            SegmentKind::Commercial => self.commercial = action,
            SegmentKind::Unknown => {}
        }
    }
}

/// What the skip button says for a kind of segment.
pub const fn skip_label(kind: SegmentKind) -> &'static str {
    match kind {
        SegmentKind::Intro => "Skip intro",
        SegmentKind::Recap => "Skip recap",
        SegmentKind::Outro => "Skip credits",
        SegmentKind::Preview => "Skip preview",
        SegmentKind::Commercial => "Skip commercial",
        SegmentKind::Unknown => "Skip",
    }
}

/// A kind of segment as Settings names it.
pub const fn kind_label(kind: SegmentKind) -> &'static str {
    match kind {
        SegmentKind::Intro => "Intros",
        SegmentKind::Recap => "Recaps",
        SegmentKind::Outro => "Credits",
        SegmentKind::Preview => "Previews",
        SegmentKind::Commercial => "Commercials",
        SegmentKind::Unknown => "Other",
    }
}

/// The segments (by index) `time` is inside whose kind is set to `action`, with more than a
/// moment left. Segments may overlap, so each kind's setting is looked at on its own: a recap
/// that's played doesn't hide the intro inside it.
fn inside(
    segments: &[MediaSegment],
    settings: SkipSettings,
    action: SegmentAction,
    time: f64,
) -> impl Iterator<Item = usize> + '_ {
    segments.iter().enumerate().filter_map(move |(i, s)| {
        let within = s.start_seconds() <= time && time < s.end_seconds() - SEGMENT_TAIL;
        (within && settings.action(s.kind) == action).then_some(i)
    })
}

/// The segment (by index) to offer a skip button for at `time`.
pub fn button_index(segments: &[MediaSegment], settings: SkipSettings, time: f64) -> Option<usize> {
    inside(segments, settings, SegmentAction::ShowButton, time).next()
}

/// The segment to offer a skip button for at `time`.
pub fn button(
    segments: &[MediaSegment],
    settings: SkipSettings,
    time: f64,
) -> Option<&MediaSegment> {
    button_index(segments, settings, time).map(|i| &segments[i])
}

/// The segment to skip by itself at `time`, as its index and where to jump to. Each is skipped
/// once (`done` holds those already skipped), so going back into one plays it.
pub fn auto_skip(
    segments: &[MediaSegment],
    settings: SkipSettings,
    time: f64,
    done: &[usize],
) -> Option<(usize, f64)> {
    inside(segments, settings, SegmentAction::Skip, time)
        .find(|i| !done.contains(i))
        .map(|i| (i, segments[i].end_seconds()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jellyfin::TICKS_PER_SECOND;

    fn info(start: f64, name: Option<&str>) -> ChapterInfo {
        ChapterInfo {
            start_position_ticks: (start * TICKS_PER_SECOND) as i64,
            name: name.map(Into::into),
        }
    }

    fn segment(kind: SegmentKind, start: f64, end: f64) -> MediaSegment {
        MediaSegment {
            kind,
            start_ticks: (start * TICKS_PER_SECOND) as i64,
            end_ticks: (end * TICKS_PER_SECOND) as i64,
        }
    }

    #[test]
    fn chapters_are_sorted_named_and_kept_within_the_runtime() {
        let list = chapters(
            &[
                info(600.0, Some("Middle")),
                info(0.0, None),
                info(1200.0, Some("  ")),
                info(5000.0, Some("After the end")),
            ],
            Some(3600.0),
        );
        let titles: Vec<&str> = list.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["Chapter 2", "Middle", "Chapter 3"]);
        assert!(
            chapters(&[info(5000.0, None)], None).len() == 1,
            "no runtime: kept"
        );
    }

    #[test]
    fn finds_the_current_chapter() {
        let list = chapters(
            &[info(0.0, None), info(60.0, None), info(120.0, None)],
            None,
        );
        assert_eq!(current(&list, 0.0), Some(0));
        assert_eq!(current(&list, 59.9), Some(0));
        assert_eq!(current(&list, 60.0), Some(1));
        assert_eq!(current(&list, 500.0), Some(2));
        let late = chapters(&[info(30.0, None)], None);
        assert_eq!(current(&late, 10.0), None, "before the first chapter");
    }

    #[test]
    fn previous_restarts_the_chapter_then_goes_back_one() {
        let list = chapters(
            &[info(0.0, None), info(60.0, None), info(120.0, None)],
            None,
        );
        assert_eq!(
            previous_start(&list, 100.0),
            Some(60.0),
            "back to this chapter"
        );
        assert_eq!(
            previous_start(&list, 61.0),
            Some(0.0),
            "just started: the one before"
        );
        assert_eq!(
            previous_start(&list, 1.0),
            Some(0.0),
            "the first: its start"
        );
        assert_eq!(previous_start(&[], 50.0), None, "no chapters, no jump");
    }

    #[test]
    fn next_goes_to_the_following_chapter() {
        let list = chapters(
            &[info(0.0, None), info(60.0, None), info(120.0, None)],
            None,
        );
        assert_eq!(next_start(&list, 0.0), Some(60.0));
        assert_eq!(
            next_start(&list, 59.8),
            Some(120.0),
            "a hair before a start counts as at it"
        );
        assert_eq!(next_start(&list, 130.0), None, "the last chapter");
    }

    #[test]
    fn finds_the_segment_playback_is_in() {
        let segments = [
            segment(SegmentKind::Unknown, 0.0, 1000.0),
            segment(SegmentKind::Intro, 10.0, 90.0),
            segment(SegmentKind::Outro, 1300.0, 1400.0),
        ];
        let settings = SkipSettings::default();
        let at = |time| button_index(&segments, settings, time);
        assert_eq!(at(5.0), None, "an unknown kind is played");
        assert_eq!(at(10.0), Some(1));
        assert_eq!(at(88.5), Some(1));
        assert_eq!(at(89.5), None, "too little left to skip");
        assert_eq!(at(1350.0), Some(2));
    }

    #[test]
    fn an_overlapping_segment_does_not_hide_another_kind() {
        // A recap that's played, with the intro inside it.
        let segments = [
            segment(SegmentKind::Recap, 0.0, 120.0),
            segment(SegmentKind::Intro, 30.0, 90.0),
        ];
        let settings = SkipSettings {
            recap: SegmentAction::Nothing,
            ..SkipSettings::default()
        };
        assert_eq!(button_index(&segments, settings, 40.0), Some(1));
        let skipping = SkipSettings {
            intro: SegmentAction::Skip,
            ..settings
        };
        assert_eq!(auto_skip(&segments, skipping, 40.0, &[]), Some((1, 90.0)));
        let both = SkipSettings {
            recap: SegmentAction::Skip,
            ..skipping
        };
        assert_eq!(
            auto_skip(&segments, both, 40.0, &[0]),
            Some((1, 90.0)),
            "the recap skipped already, the intro inside it still is"
        );
    }

    #[test]
    fn each_kind_follows_its_setting() {
        let segments = [
            segment(SegmentKind::Intro, 10.0, 90.0),
            segment(SegmentKind::Recap, 100.0, 160.0),
            segment(SegmentKind::Outro, 1300.0, 1400.0),
        ];
        let settings = SkipSettings {
            recap: SegmentAction::Skip,
            outro: SegmentAction::Nothing,
            ..SkipSettings::default()
        };
        assert_eq!(
            button(&segments, settings, 20.0).map(|s| s.kind),
            Some(SegmentKind::Intro)
        );
        assert_eq!(auto_skip(&segments, settings, 20.0, &[]), None);
        assert!(button(&segments, settings, 120.0).is_none());
        assert_eq!(auto_skip(&segments, settings, 120.0, &[]), Some((1, 160.0)));
        assert_eq!(
            auto_skip(&segments, settings, 120.0, &[1]),
            None,
            "skipped once already: going back plays it"
        );
        assert!(button(&segments, settings, 1350.0).is_none());
        assert_eq!(auto_skip(&segments, settings, 1350.0, &[]), None);
    }

    #[test]
    fn skip_settings_round_trip_and_default_to_the_button() {
        let mut settings = SkipSettings::default();
        assert_eq!(
            settings.action(SegmentKind::Intro),
            SegmentAction::ShowButton
        );
        settings.set(SegmentKind::Outro, SegmentAction::Skip);
        settings.set(SegmentKind::Unknown, SegmentAction::Skip);
        assert_eq!(settings.action(SegmentKind::Outro), SegmentAction::Skip);
        assert_eq!(
            settings.action(SegmentKind::Unknown),
            SegmentAction::Nothing
        );
        let json = serde_json::to_string(&settings).unwrap();
        assert!(json.contains("\"outro\":\"skip\""), "{json}");
        let back: SkipSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(back, settings);
        let partial: SkipSettings = serde_json::from_str(r#"{"recap":"nothing"}"#).unwrap();
        assert_eq!(partial.recap, SegmentAction::Nothing);
        assert_eq!(partial.intro, SegmentAction::ShowButton);
    }
}
