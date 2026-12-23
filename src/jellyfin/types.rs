//! The subset of Jellyfin's API shapes this client reads. Jellyfin serialises `PascalCase` and
//! omits most fields when empty, so everything optional defaults.

use serde::{Deserialize, Serialize};

pub const TICKS_PER_SECOND: f64 = 10_000_000.0;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct PublicSystemInfo {
    pub server_name: String,
    pub version: String,
    pub id: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct QuickConnectResult {
    pub secret: String,
    pub code: String,
    pub authenticated: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct AuthenticationResult {
    pub user: UserDto,
    pub access_token: String,
    pub server_id: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct UserDto {
    pub id: String,
    pub name: String,
    pub policy: Option<UserPolicy>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct UserPolicy {
    pub enable_content_downloading: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct ItemsResult {
    pub items: Vec<BaseItem>,
    pub total_record_count: usize,
}

/// A library, folder, movie, series, episode, album or track.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct BaseItem {
    pub id: String,
    /// The server it's on. Jellyfin sends it with every item; a download keeps it, so the item
    /// says where it came from offline. Empty when unknown (the server in use, then).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub server_id: String,
    pub name: String,
    #[serde(rename = "Type")]
    pub kind: String,
    pub collection_type: Option<String>,
    pub is_folder: bool,
    pub overview: Option<String>,
    pub production_year: Option<i32>,
    /// A series' last air date, in RFC 3339, once it has ended.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_date: Option<String>,
    /// A series' `Continuing` or `Ended`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    pub run_time_ticks: Option<i64>,
    pub series_name: Option<String>,
    pub series_id: Option<String>,
    pub season_id: Option<String>,
    pub season_name: Option<String>,
    pub album: Option<String>,
    pub album_id: Option<String>,
    pub album_artist: Option<String>,
    pub index_number: Option<i32>,
    pub parent_index_number: Option<i32>,
    pub media_type: Option<String>,
    pub container: Option<String>,
    pub image_tags: std::collections::HashMap<String, String>,
    /// Its own backdrops' tags (the first is shown).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub backdrop_image_tags: Vec<String>,
    /// For an item with no backdrop of its own, an episode say: the item whose backdrop stands in
    /// (its series), and that backdrop's tags.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_backdrop_item_id: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parent_backdrop_image_tags: Vec<String>,
    /// The details below come with an item's details (`/Items/{id}`), and are kept with a
    /// download so its page reads the same offline.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub taglines: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub genres: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub studios: Vec<NamedItem>,
    /// Cast and crew, in the server's order (the leads first).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub people: Vec<Person>,
    /// The age rating, "PG-13" or "TV-MA".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub official_rating: Option<String>,
    /// Out of 10, as the metadata provider rates it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub community_rating: Option<f32>,
    /// Rotten Tomatoes' score, out of 100.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub critic_rating: Option<f32>,
    pub user_data: Option<UserItemData>,
    /// Asked for on an item's details (`fields=MediaSources`): its files and their streams.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub media_sources: Vec<MediaSourceInfo>,
    /// Chapter starts, in the order the server lists them (only `/Items/{id}` sends these).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub chapters: Vec<ChapterInfo>,
}

/// A studio (or anything else the server names with an id).
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", default)]
pub struct NamedItem {
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
}

/// Someone in the cast or crew. People are items of their own, so a photo is fetched by `id`.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", default)]
pub struct Person {
    pub id: String,
    pub name: String,
    /// The character an actor plays.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// `Actor`, `Director`, `Writer`, `Producer`, `GuestStar`, `Composer`, ...
    #[serde(rename = "Type")]
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary_image_tag: Option<String>,
}

impl Person {
    /// What they did: the part an actor plays, else the job ("Director").
    pub fn credit(&self) -> Option<String> {
        if let Some(role) = self.role.as_deref().filter(|r| !r.trim().is_empty()) {
            return Some(role.trim().to_owned());
        }
        match self.kind.as_str() {
            "" | "Actor" => None,
            "GuestStar" => Some("Guest star".to_owned()),
            kind => Some(kind.to_owned()),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", default)]
pub struct ChapterInfo {
    pub start_position_ticks: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl ChapterInfo {
    pub fn start_seconds(&self) -> f64 {
        self.start_position_ticks.max(0) as f64 / TICKS_PER_SECOND
    }
}

/// What a media segment (Jellyfin 10.10+) covers. Types this client doesn't know are `Unknown`.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, Hash)]
pub enum SegmentKind {
    Commercial,
    Preview,
    Recap,
    Outro,
    Intro,
    #[default]
    #[serde(other)]
    Unknown,
}

/// A stretch of an item to skip: an intro, the credits, a recap.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", default)]
pub struct MediaSegment {
    #[serde(rename = "Type")]
    pub kind: SegmentKind,
    pub start_ticks: i64,
    pub end_ticks: i64,
}

impl MediaSegment {
    pub fn start_seconds(&self) -> f64 {
        self.start_ticks.max(0) as f64 / TICKS_PER_SECOND
    }

    pub fn end_seconds(&self) -> f64 {
        self.end_ticks.max(0) as f64 / TICKS_PER_SECOND
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct MediaSegmentsResult {
    pub items: Vec<MediaSegment>,
}

/// An item's chapters and media segments, as the server has them; `None` where asking failed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Markers {
    pub chapters: Option<Vec<ChapterInfo>>,
    pub segments: Option<Vec<MediaSegment>>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", default)]
pub struct UserItemData {
    pub playback_position_ticks: i64,
    pub played: bool,
    /// When it was last played, in RFC 3339 (absent if never).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_played_date: Option<String>,
    /// For a series, season or album: how many of its items haven't been played.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unplayed_item_count: Option<u32>,
}

impl BaseItem {
    /// Movies, episodes, music videos, plain videos and audio tracks play; everything else browses.
    pub fn is_playable(&self) -> bool {
        matches!(
            self.kind.as_str(),
            "Movie" | "Episode" | "Video" | "MusicVideo" | "Audio" | "AudioBook"
        )
    }

    pub fn is_audio(&self) -> bool {
        self.media_type.as_deref() == Some("Audio")
            || matches!(self.kind.as_str(), "Audio" | "AudioBook")
    }

    pub fn runtime_seconds(&self) -> Option<f64> {
        self.run_time_ticks
            .filter(|t| *t > 0)
            .map(|t| t as f64 / TICKS_PER_SECOND)
    }

    pub fn resume_seconds(&self) -> Option<f64> {
        let ticks = self.user_data.as_ref()?.playback_position_ticks;
        (ticks > 0).then(|| ticks as f64 / TICKS_PER_SECOND)
    }

    pub fn primary_image_tag(&self) -> Option<&str> {
        self.image_tags.get("Primary").map(String::as_str)
    }

    /// The backdrop to show behind its page, as (the item it belongs to, its tag): its own, else
    /// its parent's (an episode's series').
    pub fn backdrop(&self) -> Option<(&str, &str)> {
        if let Some(tag) = self.backdrop_image_tags.first() {
            return Some((&self.id, tag));
        }
        let parent = self.parent_backdrop_item_id.as_deref()?;
        let tag = self.parent_backdrop_image_tags.first()?;
        Some((parent, tag))
    }

    pub fn tagline(&self) -> Option<&str> {
        self.taglines
            .iter()
            .map(|t| t.trim())
            .find(|t| !t.is_empty())
    }

    /// When it came out: the year, or for a series the years it ran ("2008–2013", or
    /// "2019–present" while it continues).
    pub fn years(&self) -> Option<String> {
        let start = self.production_year?;
        if self.kind != "Series" {
            return Some(start.to_string());
        }
        let end = self
            .end_date
            .as_deref()
            .and_then(|d| d.get(..4))
            .and_then(|y| y.parse::<i32>().ok());
        Some(match (self.status.as_deref(), end) {
            (Some("Continuing"), _) => format!("{start}–present"),
            (_, Some(end)) if end > start => format!("{start}–{end}"),
            _ => start.to_string(),
        })
    }

    /// The names of the people credited as `kind` ("Director", "Writer"), in order.
    pub fn credited(&self, kind: &str) -> Vec<&str> {
        self.people
            .iter()
            .filter(|p| p.kind == kind)
            .map(|p| p.name.as_str())
            .collect()
    }

    pub fn played(&self) -> bool {
        self.user_data.as_ref().is_some_and(|u| u.played)
    }

    /// "S1E3 · Name" for episodes, "3. Name" for tracks, the name otherwise.
    pub fn display_title(&self) -> String {
        match (
            self.kind.as_str(),
            self.parent_index_number,
            self.index_number,
        ) {
            ("Episode", Some(s), Some(e)) => format!("S{s}E{e} · {}", self.name),
            ("Episode", None, Some(e)) => format!("E{e} · {}", self.name),
            ("Audio", _, Some(n)) => format!("{n}. {}", self.name),
            _ => self.name.clone(),
        }
    }

    /// A short secondary line: the series for an episode, the artist for a track, the year.
    pub fn subtitle(&self) -> Option<String> {
        match self.kind.as_str() {
            "Episode" => self.series_name.clone(),
            "Audio" | "MusicAlbum" => self.album_artist.clone(),
            _ => self.production_year.map(|y| y.to_string()),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct PlaybackInfoResponse {
    pub media_sources: Vec<MediaSourceInfo>,
    pub play_session_id: Option<String>,
    pub error_code: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", default)]
pub struct MediaSourceInfo {
    pub id: String,
    pub container: Option<String>,
    pub size: Option<u64>,
    pub supports_direct_play: bool,
    pub supports_direct_stream: bool,
    pub supports_transcoding: bool,
    /// Carries the access token, so it's never written to disk with a download's record.
    #[serde(skip_serializing)]
    pub transcoding_url: Option<String>,
    /// Video, audio and subtitle streams; a download keeps the video and audio ones (see
    /// [`MediaSourceInfo::without_subtitles`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub media_streams: Vec<MediaStream>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub media_attachments: Vec<MediaAttachment>,
    /// The audio the server plays when none is asked for (the user's language preference, else
    /// the file's default).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_audio_stream_index: Option<i32>,
    /// The subtitle track the server picks for this user (their language and subtitle mode), if
    /// any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_subtitle_stream_index: Option<i32>,
}

/// Only use attachment indices, never server-supplied paths or filenames.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", default)]
pub struct MediaAttachment {
    pub index: i32,
    pub codec: Option<String>,
}

impl MediaSourceInfo {
    pub fn font_indices(&self) -> impl Iterator<Item = i32> + '_ {
        self.media_attachments
            .iter()
            .filter(|a| {
                a.codec
                    .as_deref()
                    .is_some_and(|c| matches!(c, "ttf" | "otf" | "ttc"))
            })
            .map(|a| a.index)
            .take(64)
    }

    /// This source's audio tracks in the file's order (external audio files left out).
    pub fn audio_streams(&self) -> Vec<&MediaStream> {
        let mut audio: Vec<&MediaStream> = self
            .media_streams
            .iter()
            .filter(|s| s.kind == "Audio" && !s.is_external)
            .collect();
        audio.sort_by_key(|s| s.index);
        audio
    }

    /// The stream index of the audio the file plays when nothing is chosen: the one flagged
    /// default, else the first. (Jellyfin calls every other one "secondary".)
    pub fn file_default_audio(&self) -> Option<i32> {
        let audio = self.audio_streams();
        audio
            .iter()
            .find(|s| s.is_default)
            .or_else(|| audio.first())
            .map(|s| s.index)
    }

    /// The same source without its subtitle streams (a download keeps those as files of their
    /// own), as a download keeps it on record.
    pub fn without_subtitles(&self) -> Self {
        Self {
            media_streams: self
                .media_streams
                .iter()
                .filter(|s| matches!(s.kind.as_str(), "Audio" | "Video"))
                .cloned()
                .collect(),
            ..self.clone()
        }
    }

    /// Its main video stream, if it has one.
    pub fn video_stream(&self) -> Option<&MediaStream> {
        self.media_streams
            .iter()
            .filter(|s| s.kind == "Video" && !s.is_external)
            .min_by_key(|s| s.index)
    }
}

/// One stream in a media source: what's needed to tell audio and subtitle tracks apart.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the server's JSON, whose stream flags are separate booleans"
)]
pub struct MediaStream {
    pub index: i32,
    /// `Video`, `Audio`, `Subtitle`, ...
    #[serde(rename = "Type")]
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codec: Option<String>,
    /// Used only to identify the format of external subtitles. Never save server paths.
    #[serde(skip_serializing)]
    pub path: Option<String>,
    /// An ISO 639 code, usually three letters (`eng`), as the file tags it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// The track's own name, such as "Commentary".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channels: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel_layout: Option<String>,
    /// A video stream's size in pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// `SDR`, `HDR`, `HDR10`, `DOVI`... (Jellyfin 10.9+).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_range_type: Option<String>,
    /// What Jellyfin's own clients show for it, "English - SRT - External" say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_title: Option<String>,
    pub is_default: bool,
    pub is_forced: bool,
    pub is_external: bool,
    /// Text (SRT, ASS, `WebVTT`...), which the server can send as a file; otherwise bitmaps (PGS,
    /// DVD), which can only be burned into a transcode.
    pub is_text_subtitle_stream: bool,
}

impl MediaStream {
    pub fn is_subtitle(&self) -> bool {
        self.kind == "Subtitle"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_an_episode_and_formats_its_title() {
        let item: BaseItem = serde_json::from_value(serde_json::json!({
            "Id": "abc", "Name": "Pilot", "Type": "Episode", "IsFolder": false,
            "IndexNumber": 1, "ParentIndexNumber": 2, "SeriesName": "Show",
            "RunTimeTicks": 18_000_000_000_i64,
            "ImageTags": {"Primary": "tag1"},
            "UserData": {"PlaybackPositionTicks": 600_000_000, "Played": false},
        }))
        .unwrap();
        assert!(item.is_playable());
        assert!(!item.is_audio());
        assert_eq!(item.display_title(), "S2E1 · Pilot");
        assert_eq!(item.subtitle().as_deref(), Some("Show"));
        assert_eq!(item.runtime_seconds(), Some(1800.0));
        assert_eq!(item.resume_seconds(), Some(60.0));
        assert_eq!(item.primary_image_tag(), Some("tag1"));
    }

    #[test]
    fn parses_chapters_and_segments() {
        let item: BaseItem = serde_json::from_value(serde_json::json!({
            "Id": "e", "Type": "Episode",
            "Chapters": [
                {"StartPositionTicks": 0, "Name": "Opening", "ImageTag": "x"},
                {"StartPositionTicks": 900_000_000},
            ],
        }))
        .unwrap();
        assert_eq!(item.chapters.len(), 2);
        assert_eq!(item.chapters[0].name.as_deref(), Some("Opening"));
        assert!((item.chapters[1].start_seconds() - 90.0).abs() < 1e-9);

        let segments: MediaSegmentsResult = serde_json::from_value(serde_json::json!({
            "Items": [
                {"Id": "1", "ItemId": "e", "Type": "Intro", "StartTicks": 10_000_000, "EndTicks": 900_000_000},
                {"Id": "2", "ItemId": "e", "Type": "SomethingNew", "StartTicks": 0, "EndTicks": 1},
            ],
            "TotalRecordCount": 2,
        }))
        .unwrap();
        assert_eq!(segments.items[0].kind, SegmentKind::Intro);
        assert!((segments.items[0].end_seconds() - 90.0).abs() < 1e-9);
        assert_eq!(
            segments.items[1].kind,
            SegmentKind::Unknown,
            "a type from a newer server isn't an error"
        );
    }

    #[test]
    fn an_item_without_chapters_saves_as_before() {
        let json = serde_json::to_value(BaseItem::default()).unwrap();
        assert!(json.get("Chapters").is_none());
        for field in [
            "People",
            "Genres",
            "Studios",
            "Taglines",
            "BackdropImageTags",
        ] {
            assert!(json.get(field).is_none(), "{field} is left out when empty");
        }
    }

    #[test]
    fn a_downloads_details_survive_its_record() {
        let item: BaseItem = serde_json::from_value(serde_json::json!({
            "Id": "m", "Type": "Movie", "Genres": ["Drama"], "OfficialRating": "PG",
            "CriticRating": 91, "BackdropImageTags": ["b1", "b2"],
            "People": [{"Id": "p", "Name": "Ann", "Type": "Director"}],
        }))
        .unwrap();
        let saved: BaseItem = serde_json::from_str(&serde_json::to_string(&item).unwrap()).unwrap();
        assert_eq!(saved, item);
        assert_eq!(
            saved.backdrop(),
            Some(("m", "b1")),
            "its own backdrop first"
        );
        assert_eq!(saved.credited("Director"), ["Ann"]);
    }

    #[test]
    fn folders_do_not_play() {
        let item: BaseItem = serde_json::from_value(serde_json::json!({
            "Id": "x", "Name": "Shows", "Type": "CollectionFolder",
            "IsFolder": true, "CollectionType": "tvshows",
        }))
        .unwrap();
        assert!(!item.is_playable());
        assert_eq!(item.collection_type.as_deref(), Some("tvshows"));
    }
}
