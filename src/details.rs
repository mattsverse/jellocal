//! What an item's page says about it, worked out from the item (and its download): the line of
//! facts under the title, the credits, its file, and where the user is in it. The view
//! (`ui::detail`) only lays these out.

use crate::downloads::format_bytes;
use crate::jellyfin::audio;
use crate::jellyfin::{BaseItem, MediaStream, Quality};
use crate::player::format_time;
use crate::store::DownloadRecord;
use rune::LocalTime;

/// "1h 52m", "45m": how long it runs, as a page heading says it. A track keeps its clock time
/// ("3:41").
pub fn runtime(item: &BaseItem) -> Option<String> {
    let secs = item.runtime_seconds()?;
    if item.is_audio() {
        return Some(format_time(secs));
    }
    Some(duration(secs))
}

/// "1h 52m", "45m", "1m": a stretch of time to the minute (at least one).
pub fn duration(secs: f64) -> String {
    let minutes = (secs / 60.0).round().max(1.0) as u64;
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

/// Where the user is in it, on its page.
#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    /// "Watched", "1h 7m left", "3 unwatched".
    pub label: String,
    /// How far in, for a bar, when it's partly watched.
    pub fraction: Option<f32>,
}

/// The position to resume `item` from, as playing it starts: its download's (kept up to date
/// offline) when it has one, else the server's. `record` is the download it plays from, if any.
/// A download watched to the end here starts over, unless the server has heard of it being
/// played since (on another device): as when syncing, whichever changed last wins.
pub fn resume_position(item: &BaseItem, record: Option<&DownloadRecord>) -> Option<f64> {
    match record {
        Some(r) if r.position > 0.0 => Some(r.position),
        Some(r) if r.played => item.resume_seconds().filter(|_| {
            item.user_data
                .as_ref()
                .and_then(|u| u.last_played_date.as_deref())
                .and_then(crate::util::parse_rfc3339)
                .is_some_and(|at| at > r.position_at)
        }),
        _ => item.resume_seconds(),
    }
}

/// The downloads left partway (those playing would resume, see [`resume_position`]), the most
/// recently watched first, as many as `limit`: "Continue watching" while offline.
pub fn in_progress<'a>(
    records: impl IntoIterator<Item = &'a DownloadRecord>,
    limit: usize,
) -> Vec<&'a DownloadRecord> {
    let mut started: Vec<_> = records
        .into_iter()
        .filter(|r| !r.item.is_audio() && resume_position(&r.item, Some(r)).is_some())
        .collect();
    started.sort_by_key(|r| std::cmp::Reverse(r.position_at));
    started.truncate(limit);
    started
}

/// Whether it's been watched (or listened) to the end: per its download, else the server.
fn played(item: &BaseItem, record: Option<&DownloadRecord>) -> bool {
    item.played() || record.is_some_and(|r| r.played)
}

pub fn progress(item: &BaseItem, record: Option<&DownloadRecord>) -> Option<Progress> {
    if !item.is_playable() {
        // A series or season counts what's left; a fully watched one says so.
        let user = item.user_data.as_ref()?;
        let label = match user.unplayed_item_count {
            _ if user.played => "Watched".to_owned(),
            Some(n) if n > 0 && matches!(item.kind.as_str(), "Series" | "Season") => {
                format!("{n} unwatched")
            }
            _ => return None,
        };
        return Some(Progress {
            label,
            fraction: None,
        });
    }
    if let Some(at) = resume_position(item, record) {
        let fraction = item
            .runtime_seconds()
            .map(|total| (at / total).clamp(0.0, 1.0) as f32);
        let label = item.runtime_seconds().map_or_else(
            || format!("Stopped at {}", format_time(at)),
            |total| format!("{} left", duration((total - at).max(0.0))),
        );
        return Some(Progress { label, fraction });
    }
    played(item, record).then(|| Progress {
        label: if item.is_audio() { "Played" } else { "Watched" }.to_owned(),
        fraction: None,
    })
}

/// When it would finish if played now (from where it was left), in milliseconds since the Unix
/// epoch, for a film or an episode. `now` is the wall clock, in the same.
pub fn end_time(item: &BaseItem, record: Option<&DownloadRecord>, now: i64) -> Option<i64> {
    if !item.is_playable() || item.is_audio() {
        return None;
    }
    let total = item.runtime_seconds()?;
    let left = total - resume_position(item, record).unwrap_or(0.0);
    Some(now + (left.max(0.0) * 1000.0) as i64)
}

/// "Ends at 21:47": [`end_time`] on the clock.
pub fn ends_at(item: &BaseItem, record: Option<&DownloadRecord>, now: i64) -> Option<String> {
    let end = end_time(item, record, now)?;
    Some(format!("Ends at {}", clock(LocalTime::at(end))))
}

/// "21:47", on a 24-hour clock.
pub fn clock(t: LocalTime) -> String {
    format!("{:02}:{:02}", t.hour, t.minute)
}

/// The line under the title: the years, how long it runs, when it would end, and its ratings
/// from the community and critics. (The age rating is drawn apart, as a badge.)
pub fn facts_line(item: &BaseItem, record: Option<&DownloadRecord>, now: i64) -> Vec<String> {
    let mut facts = Vec::new();
    facts.extend(item.years());
    facts.extend(runtime(item));
    facts.extend(ends_at(item, record, now));
    if let Some(r) = item.community_rating.filter(|r| *r > 0.0) {
        facts.push(format!("★ {r:.1}"));
    }
    // A critics' score of 0% is a score; only a missing one is left out.
    if let Some(r) = item.critic_rating {
        facts.push(format!("{r:.0}% critics"));
    }
    facts
}

/// The credits beside the overview, as (heading, names): genres, directors, writers, studios.
pub fn credits(item: &BaseItem) -> Vec<(&'static str, String)> {
    let mut rows = Vec::new();
    let mut add = |one: &'static str, many: &'static str, names: Vec<&str>| {
        if !names.is_empty() {
            rows.push((if names.len() == 1 { one } else { many }, names.join(", ")));
        }
    };
    add(
        "Genre",
        "Genres",
        item.genres.iter().map(String::as_str).collect(),
    );
    add("Director", "Directors", item.credited("Director"));
    add("Writer", "Writers", item.credited("Writer"));
    add(
        "Studio",
        "Studios",
        item.studios.iter().map(|s| s.name.as_str()).collect(),
    );
    rows
}

/// What its file holds, as (heading, value) rows: the file, the video, each audio track. For a
/// download, the downloaded file, which may be a conversion; otherwise the server's first source
/// (the one that plays).
pub fn file_info(item: &BaseItem, record: Option<&DownloadRecord>) -> Vec<(&'static str, String)> {
    let mut rows = Vec::new();
    let source = if let Some(r) = record {
        let ext = std::path::Path::new(&r.file)
            .extension()
            .map(|e| e.to_string_lossy().to_uppercase());
        let file: Vec<String> = ext.into_iter().chain([format_bytes(r.size)]).collect();
        rows.push(("File", file.join(" · ")));
        // Music keeps its own file whatever the quality (a cap is for video).
        if r.quality != Quality::Original && !item.is_audio() {
            rows.push(("Quality", format!("Converted to {}", r.quality.label())));
        }
        r.item.media_sources.first()
    } else {
        let source = item.media_sources.first();
        if let Some(s) = source {
            let container = s
                .container
                .as_deref()
                .and_then(|c| c.split(',').next())
                .filter(|c| !c.is_empty())
                .map(str::to_uppercase);
            let file: Vec<String> = container
                .into_iter()
                .chain(s.size.map(format_bytes))
                .collect();
            if !file.is_empty() {
                rows.push(("File", file.join(" · ")));
            }
        }
        source
    };
    let Some(source) = source else {
        return rows;
    };
    if let Some(video) = source.video_stream() {
        rows.push(("Video", video_label(video)));
    }
    let tracks = audio::tracks(source);
    let many = tracks.len() > 1;
    for (n, track) in tracks.into_iter().enumerate() {
        let heading = match (many, n) {
            (false, _) => "Audio",
            (true, 0) => "Audio tracks",
            (true, _) => "",
        };
        rows.push((heading, track.label));
    }
    rows
}

/// "1080p · HEVC · HDR10 · 1920×1080".
fn video_label(v: &MediaStream) -> String {
    let mut parts = Vec::new();
    if let (Some(w), Some(h)) = (v.width, v.height) {
        parts.push(resolution(w, h).to_owned());
    }
    if let Some(codec) = v.codec.as_deref().filter(|c| !c.is_empty()) {
        parts.push(codec_name(codec));
    }
    if let Some(range) = v
        .video_range_type
        .as_deref()
        .filter(|r| !r.is_empty() && !r.eq_ignore_ascii_case("SDR") && *r != "Unknown")
    {
        parts.push(range_name(range).to_owned());
    }
    if let (Some(w), Some(h)) = (v.width, v.height) {
        parts.push(format!("{w}×{h}"));
    }
    parts.join(" · ")
}

/// The usual name for a picture size. Widescreen films are short for their width (1920×800 is
/// still 1080p), so either side can decide.
const fn resolution(width: u32, height: u32) -> &'static str {
    if width >= 3200 || height >= 2000 {
        "4K"
    } else if width >= 2400 || height >= 1400 {
        "1440p"
    } else if width >= 1800 || height >= 1000 {
        "1080p"
    } else if width >= 1200 || height >= 700 {
        "720p"
    } else {
        "SD"
    }
}

fn codec_name(codec: &str) -> String {
    match codec.to_ascii_lowercase().as_str() {
        "h264" | "avc" => "H.264".to_owned(),
        "hevc" | "h265" => "HEVC".to_owned(),
        "mpeg2video" => "MPEG-2".to_owned(),
        "mpeg4" => "MPEG-4".to_owned(),
        other => other.to_uppercase(),
    }
}

fn range_name(range: &str) -> &str {
    match range {
        "DOVI" | "DOVIWithHDR10" | "DOVIWithHLG" | "DOVIWithSDR" => "Dolby Vision",
        "HDR10Plus" => "HDR10+",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jellyfin::{NamedItem, Person, UserItemData};

    fn movie() -> BaseItem {
        serde_json::from_value(serde_json::json!({
            "Id": "m", "Name": "Heat", "Type": "Movie", "ProductionYear": 1995,
            "RunTimeTicks": 102_000_000_000_i64,
            "CommunityRating": 8.27, "CriticRating": 88.0, "OfficialRating": "R",
            "Genres": ["Action", "Crime"],
            "Studios": [{"Name": "Warner Bros.", "Id": "s1"}],
            "People": [
                {"Id": "p1", "Name": "Al Pacino", "Role": "Vincent Hanna", "Type": "Actor", "PrimaryImageTag": "t"},
                {"Id": "p2", "Name": "Michael Mann", "Type": "Director"},
                {"Id": "p3", "Name": "Michael Mann", "Type": "Writer"},
            ],
            "MediaSources": [{
                "Id": "ms", "Container": "mkv,webm", "Size": 4_509_715_660_u64,
                "MediaStreams": [
                    {"Index": 0, "Type": "Video", "Codec": "hevc", "Width": 1920, "Height": 800, "VideoRangeType": "HDR10"},
                    {"Index": 1, "Type": "Audio", "Codec": "eac3", "Language": "eng", "Channels": 6, "IsDefault": true},
                    {"Index": 2, "Type": "Audio", "Codec": "aac", "Language": "fre", "Channels": 2},
                    {"Index": 3, "Type": "Subtitle", "Codec": "srt", "Language": "eng"},
                ],
            }],
        }))
        .unwrap()
    }

    #[test]
    fn durations_read_as_hours_and_minutes() {
        assert_eq!(duration(10_200.0), "2h 50m");
        assert_eq!(duration(3_600.0), "1h");
        assert_eq!(duration(2_700.0), "45m");
        assert_eq!(duration(5.0), "1m", "never zero");
        let mut track = movie();
        track.kind = "Audio".into();
        track.run_time_ticks = Some(2_210_000_000);
        assert_eq!(
            runtime(&track).as_deref(),
            Some("3:41"),
            "a track keeps its clock time"
        );
    }

    #[test]
    fn the_facts_line_has_years_runtime_end_and_ratings() {
        let item = movie();
        let now = 1_700_000_000_000;
        let facts = facts_line(&item, None, now);
        assert_eq!(facts[0], "1995");
        assert_eq!(facts[1], "2h 50m");
        let end = LocalTime::at(now + 10_200_000);
        assert_eq!(facts[2], format!("Ends at {}", clock(end)));
        assert_eq!(&facts[3..], ["★ 8.3", "88% critics"]);
        let mut panned = item;
        panned.critic_rating = Some(0.0);
        assert_eq!(
            facts_line(&panned, None, now).last().map(String::as_str),
            Some("0% critics")
        );
    }

    #[test]
    fn ends_at_counts_from_where_it_was_left() {
        let mut item = movie();
        item.user_data = Some(UserItemData {
            playback_position_ticks: 100_000_000_000,
            ..Default::default()
        });
        let now = 1_700_000_000_000;
        // 2 minutes left of 170.
        let end = LocalTime::at(now + 200_000);
        assert_eq!(
            ends_at(&item, None, now),
            Some(format!("Ends at {}", clock(end)))
        );
        let mut song = movie();
        song.kind = "Audio".into();
        assert_eq!(ends_at(&song, None, now), None, "music has no end time");
    }

    #[test]
    fn clocks_are_24_hour() {
        let t = LocalTime::at_offset(0, 3600 * 9 + 60 * 5);
        assert_eq!(clock(t), "09:05");
    }

    #[test]
    fn series_run_from_start_to_end() {
        let mut series = BaseItem {
            kind: "Series".into(),
            production_year: Some(2008),
            end_date: Some("2013-09-29T00:00:00.0000000Z".into()),
            status: Some("Ended".into()),
            ..BaseItem::default()
        };
        assert_eq!(series.years().as_deref(), Some("2008–2013"));
        series.status = Some("Continuing".into());
        assert_eq!(series.years().as_deref(), Some("2008–present"));
        series.status = None;
        series.end_date = None;
        assert_eq!(series.years().as_deref(), Some("2008"));
    }

    #[test]
    fn credits_name_genres_crew_and_studios() {
        let rows = credits(&movie());
        assert_eq!(
            rows,
            [
                ("Genres", "Action, Crime".to_owned()),
                ("Director", "Michael Mann".to_owned()),
                ("Writer", "Michael Mann".to_owned()),
                ("Studio", "Warner Bros.".to_owned()),
            ]
        );
        let mut item = movie();
        item.studios.push(NamedItem {
            name: "Forward Pass".into(),
            id: String::new(),
        });
        assert_eq!(credits(&item)[3].0, "Studios");
    }

    #[test]
    fn people_are_credited_with_their_part_or_job() {
        let item = movie();
        assert_eq!(item.people[0].credit().as_deref(), Some("Vincent Hanna"));
        assert_eq!(item.people[1].credit().as_deref(), Some("Director"));
        let actor = Person {
            kind: "Actor".into(),
            role: Some("  ".into()),
            ..Person::default()
        };
        assert_eq!(
            actor.credit(),
            None,
            "an actor with no part named says nothing"
        );
    }

    #[test]
    fn file_info_describes_the_source_that_plays() {
        let rows = file_info(&movie(), None);
        assert_eq!(rows[0], ("File", "MKV · 4.2 GB".to_owned()));
        assert_eq!(
            rows[1],
            ("Video", "1080p · HEVC · HDR10 · 1920×800".to_owned())
        );
        assert_eq!(rows[2].0, "Audio tracks");
        assert!(rows[2].1.starts_with("English"), "{rows:?}");
        assert_eq!(rows[3].0, "");
        assert_eq!(rows.len(), 4, "subtitles aren't listed: {rows:?}");
    }

    #[test]
    fn file_info_describes_a_download_as_it_was_kept() {
        let item = movie();
        let mut kept = item.media_sources[0].without_subtitles();
        kept.media_streams
            .retain(|s| s.kind != "Video" && s.index != 2);
        let record = DownloadRecord {
            item: BaseItem {
                media_sources: vec![kept],
                ..item.clone()
            },
            server_id: "srv".into(),
            file: "srv_m.mp4".into(),
            size: 1_073_741_824,
            image: None,
            position: 0.0,
            completed_at: 0,
            quality: Quality::ALL[2],
            dir: None,
            played: false,
            position_at: 0,
            pending_sync: false,
            audio: Some(1),
            subtitles: Vec::new(),
            segments: Vec::new(),
        };
        let rows = file_info(&item, Some(&record));
        assert_eq!(rows[0], ("File", "MP4 · 1.0 GB".to_owned()));
        assert_eq!(rows[1].0, "Quality");
        assert!(rows[1].1.starts_with("Converted to "), "{rows:?}");
        assert_eq!(
            rows[2].0, "Audio",
            "one track, no re-encoded video: {rows:?}"
        );
        assert_eq!(rows.len(), 3);
        let song = BaseItem {
            kind: "Audio".into(),
            ..item
        };
        assert!(
            file_info(&song, Some(&record))
                .iter()
                .all(|r| r.0 != "Quality"),
            "a song isn't converted to a video quality"
        );
    }

    #[test]
    fn progress_says_whats_left_or_watched() {
        let mut item = movie();
        assert_eq!(progress(&item, None), None);
        item.user_data = Some(UserItemData {
            playback_position_ticks: 60_000_000_000,
            ..Default::default()
        });
        let p = progress(&item, None).unwrap();
        assert_eq!(p.label, "1h 10m left");
        assert!((p.fraction.unwrap() - 100.0 / 170.0).abs() < 1e-3);
        item.user_data = Some(UserItemData {
            played: true,
            ..Default::default()
        });
        assert_eq!(progress(&item, None).unwrap().label, "Watched");

        let series = BaseItem {
            kind: "Series".into(),
            user_data: Some(UserItemData {
                unplayed_item_count: Some(3),
                ..Default::default()
            }),
            ..BaseItem::default()
        };
        assert_eq!(progress(&series, None).unwrap().label, "3 unwatched");
    }

    fn record_of(item: BaseItem) -> DownloadRecord {
        DownloadRecord {
            file: format!("srv_{}.mkv", item.id),
            item,
            server_id: "srv".into(),
            size: 1,
            image: None,
            position: 0.0,
            completed_at: 0,
            quality: Quality::Original,
            dir: None,
            played: false,
            position_at: 0,
            pending_sync: false,
            audio: None,
            subtitles: Vec::new(),
            segments: Vec::new(),
        }
    }

    #[test]
    fn offline_continue_watching_is_the_downloads_left_partway() {
        let at = |id: &str, kind: &str, position: f64, played: bool, position_at: u64| {
            let mut r = record_of(BaseItem {
                id: id.into(),
                kind: kind.into(),
                ..movie()
            });
            r.position = position;
            r.played = played;
            r.position_at = position_at;
            r
        };
        let records = [
            at("old", "Movie", 60.0, false, 100),
            at("new", "Episode", 30.0, false, 300),
            at("unstarted", "Movie", 0.0, false, 400),
            at("finished", "Movie", 0.0, true, 500),
            at("song", "Audio", 20.0, false, 600),
            at("middle", "Movie", 10.0, false, 200),
        ];
        let ids = |limit| -> Vec<String> {
            in_progress(&records, limit)
                .into_iter()
                .map(|r| r.item.id.clone())
                .collect()
        };
        assert_eq!(
            ids(10),
            ["new", "middle", "old"],
            "started, not music, the latest first"
        );
        assert_eq!(ids(2), ["new", "middle"]);
    }

    #[test]
    fn a_download_resumes_where_playing_it_would() {
        let mut item = movie();
        item.user_data = Some(UserItemData {
            playback_position_ticks: 600_000_000,
            ..Default::default()
        });
        let mut record = record_of(item.clone());
        assert_eq!(
            resume_position(&item, Some(&record)),
            Some(60.0),
            "a download not started yet resumes from the server's position"
        );
        record.position = 90.0;
        assert_eq!(resume_position(&item, Some(&record)), Some(90.0));
        record.position = 0.0;
        record.played = true;
        assert_eq!(
            resume_position(&item, Some(&record)),
            None,
            "one finished here starts over, though the server hasn't heard yet"
        );
        assert_eq!(progress(&item, Some(&record)).unwrap().label, "Watched");
        // Watched part of it again on another device since it finished here: that's newer.
        record.position_at = 1_796_234_400;
        let played_at = |stamp: &str| {
            Some(UserItemData {
                playback_position_ticks: 600_000_000,
                last_played_date: Some(stamp.into()),
                ..Default::default()
            })
        };
        item.user_data = played_at("2026-12-02T18:05:00Z");
        assert_eq!(resume_position(&item, Some(&record)), Some(60.0));
        item.user_data = played_at("2026-12-02T17:55:00Z");
        assert_eq!(
            resume_position(&item, Some(&record)),
            None,
            "finishing it here was later"
        );
    }

    #[test]
    fn resolutions_follow_the_wider_side() {
        assert_eq!(resolution(3840, 1600), "4K");
        assert_eq!(resolution(1920, 800), "1080p");
        assert_eq!(resolution(1280, 534), "720p");
        assert_eq!(resolution(720, 480), "SD");
        assert_eq!(range_name("DOVIWithHDR10"), "Dolby Vision");
        assert_eq!(codec_name("h264"), "H.264");
    }
}
