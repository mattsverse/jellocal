//! What plays next: the episode after this one (across seasons) or the album's next track, and
//! when the "Up next" card shows and counts down.
//!
//! The order comes from the server when it can be reached, else from the downloads. Either way,
//! only items that can play right now are offered: with no server, only downloaded ones.

use crate::jellyfin::{BaseItem, MediaSegment, SegmentKind};
use crate::store::DownloadIndex;

/// How long the "Up next" card counts down before the next item starts, in seconds of playback
/// (pausing pauses it).
pub const COUNTDOWN_SECS: f64 = 20.0;

/// When the "Up next" card shows and when the next item starts, in seconds of playback.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UpNext {
    pub show_at: f64,
    pub advance_at: f64,
}

/// The card shows when the credits start, if the server marked them, else [`COUNTDOWN_SECS`]
/// before the end; the next item starts once the countdown runs out, or at the end.
pub fn up_next(duration: f64, outro: Option<f64>) -> Option<UpNext> {
    if !duration.is_finite() || duration <= 0.0 {
        return None;
    }
    let show_at = outro
        .filter(|o| *o > 0.0 && *o < duration)
        .unwrap_or_else(|| (duration - COUNTDOWN_SECS).max(0.0));
    Some(UpNext {
        show_at,
        advance_at: (show_at + COUNTDOWN_SECS).min(duration),
    })
}

/// Where the credits start, when the server (or the download) has them marked.
pub fn credits_start(segments: &[MediaSegment]) -> Option<f64> {
    segments
        .iter()
        .filter(|s| s.kind == SegmentKind::Outro)
        .map(MediaSegment::start_seconds)
        .reduce(f64::min)
}

/// The playable items either side of `id` in `list`, skipping what can't play.
pub fn adjacent<'a>(
    list: &'a [BaseItem],
    id: &str,
    can_play: impl Fn(&BaseItem) -> bool,
) -> (Option<&'a BaseItem>, Option<&'a BaseItem>) {
    let Some(at) = list.iter().position(|i| i.id == id) else {
        return (None, None);
    };
    let (before, after) = list.split_at(at);
    (
        before.iter().rev().find(|i| can_play(i)),
        after.iter().skip(1).find(|i| can_play(i)),
    )
}

/// The downloads from `server_id` in the same series or album as `item`, in the order they
/// play, with `item` among them (downloaded or not, so what's either side of it can be found).
/// Just `item` for anything else.
pub fn downloaded_sequence(
    downloads: &DownloadIndex,
    server_id: &str,
    item: &BaseItem,
) -> Vec<BaseItem> {
    let same = |a: &Option<String>, b: &Option<String>| a.is_some() && a == b;
    let mut list: Vec<BaseItem> = downloads
        .items
        .values()
        .filter(|r| r.server_id == server_id)
        .map(|r| &r.item)
        .filter(|other| {
            other.kind == item.kind
                && match item.kind.as_str() {
                    // Downloads from before album ids were kept match by name.
                    "Episode" => {
                        same(&other.series_id, &item.series_id)
                            || (other.series_id.is_none() || item.series_id.is_none())
                                && same(&other.series_name, &item.series_name)
                    }
                    "Audio" => {
                        same(&other.album_id, &item.album_id)
                            || (other.album_id.is_none() || item.album_id.is_none())
                                && same(&other.album, &item.album)
                    }
                    _ => false,
                }
        })
        .cloned()
        .collect();
    if !list.iter().any(|i| i.id == item.id) {
        list.push(item.clone());
    }
    list.sort_by_key(|i| {
        (
            i.parent_index_number.unwrap_or(0),
            i.index_number.unwrap_or(0),
            i.name.to_lowercase(),
        )
    });
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::DownloadRecord;

    fn ep(id: &str, series: &str, season: i32, n: i32) -> BaseItem {
        BaseItem {
            id: id.into(),
            name: format!("Episode {n}"),
            kind: "Episode".into(),
            series_id: Some(series.into()),
            series_name: Some(format!("Show {series}")),
            parent_index_number: Some(season),
            index_number: Some(n),
            ..BaseItem::default()
        }
    }

    fn track(id: &str, album: Option<&str>, name: &str, n: i32) -> BaseItem {
        BaseItem {
            id: id.into(),
            name: format!("Track {n}"),
            kind: "Audio".into(),
            album_id: album.map(Into::into),
            album: Some(name.into()),
            index_number: Some(n),
            ..BaseItem::default()
        }
    }

    fn index(items: Vec<BaseItem>) -> DownloadIndex {
        let mut index = DownloadIndex::default();
        for item in items {
            index.items.insert(
                crate::store::DownloadKey::new("s", &item.id),
                DownloadRecord {
                    item,
                    server_id: "s".into(),
                    file: String::new(),
                    size: 0,
                    image: None,
                    position: 0.0,
                    completed_at: 0,
                    quality: crate::jellyfin::Quality::Original,
                    dir: None,
                    played: false,
                    position_at: 0,
                    pending_sync: false,
                    audio: None,
                    subtitles: Vec::new(),
                    segments: Vec::new(),
                },
            );
        }
        index
    }

    fn ids(list: &[BaseItem]) -> Vec<&str> {
        list.iter().map(|i| i.id.as_str()).collect()
    }

    #[test]
    fn the_card_shows_at_the_credits_or_before_the_end() {
        assert_eq!(
            up_next(1800.0, None),
            Some(UpNext {
                show_at: 1780.0,
                advance_at: 1800.0
            }),
            "unmarked: the countdown runs to the end"
        );
        assert_eq!(
            up_next(1800.0, Some(1700.0)),
            Some(UpNext {
                show_at: 1700.0,
                advance_at: 1720.0
            }),
            "marked credits: the countdown starts with them and skips the rest"
        );
        assert_eq!(
            up_next(1800.0, Some(1795.0)),
            Some(UpNext {
                show_at: 1795.0,
                advance_at: 1800.0
            }),
            "short credits: never past the end"
        );
        assert_eq!(
            up_next(10.0, None),
            Some(UpNext {
                show_at: 0.0,
                advance_at: 10.0
            })
        );
        assert_eq!(
            up_next(1800.0, Some(2000.0)).map(|u| u.show_at),
            Some(1780.0),
            "an outro past the end is ignored"
        );
        assert_eq!(up_next(0.0, None), None, "no duration yet");
        assert_eq!(up_next(f64::NAN, None), None);
    }

    #[test]
    fn the_credits_start_at_the_first_outro() {
        let segment = |kind, start: i64| MediaSegment {
            kind,
            start_ticks: start * 10_000_000,
            end_ticks: (start + 30) * 10_000_000,
        };
        assert_eq!(credits_start(&[]), None);
        assert_eq!(
            credits_start(&[segment(SegmentKind::Intro, 10)]),
            None,
            "an intro isn't the credits"
        );
        assert_eq!(
            credits_start(&[
                segment(SegmentKind::Intro, 10),
                segment(SegmentKind::Outro, 1750),
                segment(SegmentKind::Outro, 1700),
            ]),
            Some(1700.0)
        );
    }

    #[test]
    fn adjacent_skips_what_cannot_play() {
        let list = vec![
            ep("a", "s", 1, 1),
            ep("b", "s", 1, 2),
            ep("c", "s", 2, 1),
            ep("d", "s", 2, 2),
        ];
        let all = |_: &BaseItem| true;
        let (prev, next) = adjacent(&list, "b", all);
        assert_eq!(
            (prev.map(|i| i.id.as_str()), next.map(|i| i.id.as_str())),
            (Some("a"), Some("c")),
            "across the season boundary"
        );
        let (prev, next) = adjacent(&list, "d", all);
        assert_eq!(prev.map(|i| i.id.as_str()), Some("c"));
        assert_eq!(next, None, "the last episode has no next");

        let only_d = |i: &BaseItem| i.id == "d";
        let (prev, next) = adjacent(&list, "a", only_d);
        assert_eq!(prev, None);
        assert_eq!(
            next.map(|i| i.id.as_str()),
            Some("d"),
            "skips episodes that can't play"
        );
        assert_eq!(adjacent(&list, "zzz", all), (None, None), "not in the list");
    }

    #[test]
    fn downloaded_episodes_follow_their_series_in_order() {
        let downloads = index(vec![
            ep("s2e1", "x", 2, 1),
            ep("s1e2", "x", 1, 2),
            ep("s1e1", "x", 1, 1),
            ep("other", "y", 1, 1),
            track("t1", Some("al"), "Album", 1),
        ]);
        let list = downloaded_sequence(&downloads, "s", &ep("s1e2", "x", 1, 2));
        assert_eq!(ids(&list), ["s1e1", "s1e2", "s2e1"]);
        let streamed = downloaded_sequence(&downloads, "s", &ep("s1e3", "x", 1, 3));
        assert_eq!(
            ids(&streamed),
            ["s1e1", "s1e2", "s1e3", "s2e1"],
            "a streamed episode is placed among the downloads"
        );
        let (prev, next) = adjacent(&streamed, "s1e3", |i| i.id != "s1e3");
        assert_eq!(
            (prev.map(|i| i.id.as_str()), next.map(|i| i.id.as_str())),
            (Some("s1e2"), Some("s2e1")),
            "so the downloads either side of it play next"
        );
    }

    #[test]
    fn downloaded_tracks_follow_their_album_and_older_ones_match_by_name() {
        let downloads = index(vec![
            track("t2", Some("al"), "Album", 2),
            track("t1", None, "Album", 1),
            track("t3", Some("al"), "Album", 3),
            track("o1", Some("other"), "Other", 1),
            track("o2", Some("other2"), "Album", 1),
        ]);
        let list = downloaded_sequence(&downloads, "s", &track("t2", Some("al"), "Album", 2));
        assert_eq!(
            ids(&list),
            ["t1", "t2", "t3"],
            "an album id that differs is another album with the same name"
        );
        let movie = BaseItem {
            id: "m".into(),
            kind: "Movie".into(),
            ..BaseItem::default()
        };
        assert_eq!(
            ids(&downloaded_sequence(&downloads, "s", &movie)),
            ["m"],
            "movies have nothing either side"
        );
    }

    #[test]
    fn another_servers_downloads_are_not_up_next() {
        let mut downloads = index(vec![ep("e1", "x", 1, 1), ep("e3", "x", 1, 3)]);
        let mut elsewhere = downloads.items.values().next().cloned().unwrap();
        elsewhere.server_id = "t".into();
        elsewhere.item.id = "e2".into();
        elsewhere.item.index_number = Some(2);
        downloads
            .items
            .insert(crate::store::DownloadKey::new("t", "e2"), elsewhere);
        assert_eq!(
            ids(&downloaded_sequence(&downloads, "s", &ep("e1", "x", 1, 1))),
            ["e1", "e3"],
            "the same series on another server isn't this one"
        );
    }
}
