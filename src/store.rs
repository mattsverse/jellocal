//! Everything kept on disk: the signed-in session, downloaded media and its index, and cached
//! artwork. The access token is kept in the OS credential store (Keychain, Credential Manager,
//! Secret Service) and only falls back to the session file where no store exists.

use crate::jellyfin::BaseItem;
use crate::util::best_effort;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

const CREDENTIAL_SERVICE: &str = "jellocal";

#[derive(Clone, Debug)]
pub struct Paths {
    pub root: PathBuf,
}

impl Paths {
    /// `$JELLOCAL_DATA_DIR`, or the platform data directory (`~/Library/Application Support`,
    /// `%APPDATA%`, `$XDG_DATA_HOME`) joined with `jellocal`.
    pub fn from_env() -> Self {
        let root = std::env::var_os("JELLOCAL_DATA_DIR")
            .map(PathBuf::from)
            .or_else(|| dirs::data_dir().map(|d| d.join("jellocal")))
            .unwrap_or_else(|| PathBuf::from(".jellocal"));
        Self { root }
    }

    pub fn session(&self) -> PathBuf {
        self.root.join("session.json")
    }
    pub fn device_id(&self) -> PathBuf {
        self.root.join("device_id")
    }
    pub fn settings(&self) -> PathBuf {
        self.root.join("settings.json")
    }
    pub fn downloads_index(&self) -> PathBuf {
        self.root.join("downloads.json")
    }
    pub fn media_dir(&self) -> PathBuf {
        self.root.join("media")
    }
    pub fn images_dir(&self) -> PathBuf {
        self.root.join("images")
    }
    /// Where an item's media is saved in `dir`, named after its id.
    pub fn media_file_in(dir: &Path, item_id: &str, ext: &str) -> PathBuf {
        dir.join(format!("{}.{}", sanitize(item_id), sanitize(ext)))
    }
    /// Where a download's copy of its subtitle track `index` is saved in `dir`, beside the media.
    pub fn subtitle_file_in(dir: &Path, item_id: &str, index: i32) -> PathBuf {
        dir.join(format!("{}.sub{index}.vtt", sanitize(item_id)))
    }
    pub fn image_file(&self, item_id: &str, tag: &str) -> PathBuf {
        self.images_dir()
            .join(format!("{}-{}.img", sanitize(item_id), sanitize(tag)))
    }
}

/// Keeps ids and extensions from the server safe to use as file names.
pub fn sanitize(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(64)
        .collect()
}

/// Writes through a temporary file and a rename, so a crash never leaves half a JSON file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

pub fn load_or_create_device_id(paths: &Paths) -> String {
    if let Ok(id) = std::fs::read_to_string(paths.device_id()) {
        let id = id.trim().to_owned();
        if !id.is_empty() {
            return id;
        }
    }
    let id = uuid::Uuid::new_v4().to_string();
    best_effort(
        "saving the device id",
        write_atomic(&paths.device_id(), id.as_bytes()),
    );
    id
}

/// Preferences that outlive a session.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Settings {
    /// The update channel picked in Settings; the build's own channel until one is picked.
    #[serde(default)]
    pub update_channel: Option<crate::updates::Track>,
    /// The quality remote streams play at.
    #[serde(default)]
    pub stream_quality: crate::jellyfin::Quality,
    /// The quality new downloads are made at.
    #[serde(default)]
    pub download_quality: crate::jellyfin::Quality,
    /// Where downloads are kept; `None` is the default, `Paths::media_dir`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_dir: Option<PathBuf>,
    /// The speed audio (music, audiobooks, podcasts) plays at, kept from one item to the next.
    /// Video always starts at 1×.
    #[serde(default)]
    pub audio_speed: crate::player::Speed,
    /// The language of the audio track last chosen (an ISO 639 code), played and downloaded
    /// first when an item has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_language: Option<String>,
    /// Which subtitles a new item starts with: the language last picked in the player.
    #[serde(default)]
    pub subtitles: crate::subtitles::Preference,
    /// What the player does at intros, credits and other marked segments.
    #[serde(default)]
    pub skip: crate::chapters::SkipSettings,
    /// Whether the next episode (or track) starts by itself when one ends. On unless turned off.
    #[serde(default = "on")]
    pub autoplay: bool,
}

const fn on() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            update_channel: None,
            stream_quality: crate::jellyfin::Quality::default(),
            download_quality: crate::jellyfin::Quality::default(),
            download_dir: None,
            audio_speed: crate::player::Speed::default(),
            audio_language: None,
            subtitles: crate::subtitles::Preference::default(),
            skip: crate::chapters::SkipSettings::default(),
            autoplay: true,
        }
    }
}

impl Settings {
    /// The speed an item starts at: the one audio last played at, and 1× for video. Speeding
    /// through audiobooks and podcasts is a habit worth keeping; a video sped up for one lecture
    /// shouldn't carry over to the next film.
    pub const fn starting_speed(&self, audio: bool) -> crate::player::Speed {
        if audio {
            self.audio_speed
        } else {
            crate::player::Speed::NORMAL
        }
    }

    /// The folder new downloads go to.
    pub fn downloads_dir(&self, paths: &Paths) -> PathBuf {
        self.download_dir
            .clone()
            .unwrap_or_else(|| paths.media_dir())
    }

    pub fn load(paths: &Paths) -> Self {
        std::fs::read(paths.settings())
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, paths: &Paths) -> io::Result<()> {
        let json = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        write_atomic(&paths.settings(), &json)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Session {
    pub server_url: String,
    pub server_id: String,
    pub server_name: String,
    pub user_id: String,
    pub user_name: String,
    pub can_download: bool,
    /// Only set where the platform has no credential store.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_fallback: Option<String>,
}

impl Session {
    pub fn load(paths: &Paths) -> Option<Self> {
        let raw = std::fs::read(paths.session()).ok()?;
        serde_json::from_slice(&raw).ok()
    }

    /// Saves the session, putting the token in the credential store when there is one.
    pub fn save(mut self, paths: &Paths, token: &str) -> io::Result<()> {
        let creds = rune::credentials::Credentials::system();
        match creds.write(CREDENTIAL_SERVICE, &self.user_id, token.as_bytes()) {
            Ok(()) if creds.is_persistent() => self.token_fallback = None,
            _ => self.token_fallback = Some(token.to_owned()),
        }
        let json = serde_json::to_vec_pretty(&self).map_err(io::Error::other)?;
        write_atomic(&paths.session(), &json)?;
        restrict_permissions(&paths.session());
        Ok(())
    }

    /// The stored token. Blocks on the credential store; call off the UI thread.
    pub fn token(&self) -> Option<String> {
        if let Some(t) = &self.token_fallback {
            return Some(t.clone());
        }
        let cred = rune::credentials::Credentials::system()
            .read(CREDENTIAL_SERVICE)
            .ok()??;
        (cred.account() == self.user_id)
            .then(|| String::from_utf8_lossy(cred.secret()).into_owned())
    }

    pub fn clear(paths: &Paths) {
        best_effort(
            "removing the saved token",
            rune::credentials::Credentials::system().delete(CREDENTIAL_SERVICE),
        );
        if paths.session().exists() {
            best_effort(
                "removing the session file",
                std::fs::remove_file(paths.session()),
            );
        }
    }
}

#[cfg(unix)]
fn restrict_permissions(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    best_effort(
        "restricting the session file",
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)),
    );
}
#[cfg(not(unix))]
const fn restrict_permissions(_: &Path) {}

/// One downloaded item: its metadata (so it can be listed and played with no server), where the
/// media and artwork live, and the local playback position.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DownloadRecord {
    pub item: BaseItem,
    pub server_id: String,
    /// File name inside the media directory.
    pub file: String,
    pub size: u64,
    /// File name inside the images directory, when artwork was cached.
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub position: f64,
    pub completed_at: u64,
    /// The quality it was downloaded at (older downloads are originals).
    #[serde(default)]
    pub quality: crate::jellyfin::Quality,
    /// The folder it's in; `None` for the default media folder (downloads from before folders
    /// could be chosen).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<PathBuf>,
    /// Watched to the end here.
    #[serde(default)]
    pub played: bool,
    /// When `position`/`played` last changed (Unix seconds), here or from the server.
    #[serde(default)]
    pub position_at: u64,
    /// A local change the server hasn't been told about yet (watched offline, say).
    #[serde(default)]
    pub pending_sync: bool,
    /// The audio track chosen for it (a stream index), when one was. The audio tracks the file
    /// holds are in `item.media_sources`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<i32>,
    /// Its text subtitle tracks, each saved as a file beside the media.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subtitles: Vec<crate::subtitles::Track>,
    /// Its intros, credits and the like, so they can be skipped offline. (Its chapters are kept
    /// with `item`.)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub segments: Vec<crate::jellyfin::MediaSegment>,
}

impl DownloadRecord {
    pub fn dir(&self, paths: &Paths) -> PathBuf {
        self.dir.clone().unwrap_or_else(|| paths.media_dir())
    }

    pub fn path(&self, paths: &Paths) -> PathBuf {
        self.dir(paths).join(&self.file)
    }

    /// The names of its files in its folder: the media, then its subtitles.
    pub fn files(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.file.as_str())
            .chain(self.subtitles.iter().filter_map(|t| t.file.as_deref()))
    }

    /// Its folder isn't there, as an external drive's isn't once unplugged: the download is
    /// kept, and plays again once the folder is back.
    pub fn unavailable(&self, paths: &Paths) -> bool {
        !self.dir(paths).is_dir()
    }
}

/// Moves `from` to `to`: a rename on one volume, else a copy then delete of the original.
pub fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let part = to.with_extension("moving");
    std::fs::copy(from, &part)?;
    std::fs::rename(&part, to)?;
    std::fs::remove_file(from)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct DownloadIndex {
    pub items: BTreeMap<String, DownloadRecord>,
    /// Downloads started but not finished: picked up again when the app next runs.
    #[serde(default)]
    pub pending: BTreeMap<String, PendingDownload>,
}

/// A download in progress, saved so it continues after the app quits.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PendingDownload {
    pub item: BaseItem,
    pub quality: crate::jellyfin::Quality,
    /// The folder it's going into, which holds its `.part` file.
    pub dir: PathBuf,
    /// The audio track to keep (a stream index); `None` when the item's tracks weren't known
    /// as it started, and `language` picks it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<i32>,
    /// The preferred audio language as it started, so a retry keeps the same track (and its
    /// `.part` file stays the same kind of file).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}

/// Deletes the half-written files (`<id>.<ext>.part`, and `.moving` copies from an interrupted
/// move) in `dirs` that no unfinished download in `pending` will pick up again. Returns how many.
pub fn remove_stray_partials(
    dirs: &[PathBuf],
    pending: &BTreeMap<String, PendingDownload>,
) -> usize {
    let mut removed = 0;
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            // Only files the app writes itself: `<id>.<ext>.part` and `<id>.<ext>.moving`.
            let ext = Path::new(&name)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or_default();
            let partial = ext == "part" || ext == "moving";
            let id = name.split('.').next().unwrap_or_default();
            let wanted = pending.get(id).is_some_and(|p| &p.dir == dir);
            if partial && !wanted && std::fs::remove_file(entry.path()).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

impl DownloadIndex {
    pub fn load(paths: &Paths) -> Self {
        let Ok(raw) = std::fs::read(paths.downloads_index()) else {
            return Self::default();
        };
        let mut index: Self = serde_json::from_slice(&raw).unwrap_or_default();
        // A file deleted outside the app is no longer an offline copy; one whose whole folder is
        // missing (an unplugged drive) is kept for when it's back.
        index
            .items
            .retain(|_, r| r.unavailable(paths) || r.path(paths).is_file());
        index
    }

    pub fn save(&self, paths: &Paths) -> io::Result<()> {
        let json = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        write_atomic(&paths.downloads_index(), &json)
    }

    pub fn get(&self, item_id: &str) -> Option<&DownloadRecord> {
        self.items.get(item_id)
    }

    pub fn local_path(&self, paths: &Paths, item_id: &str) -> Option<PathBuf> {
        let path = self.items.get(item_id)?.path(paths);
        path.is_file().then_some(path)
    }

    pub fn remove(&mut self, paths: &Paths, item_id: &str) -> io::Result<()> {
        if let Some(rec) = self.items.remove(item_id) {
            let path = rec.path(paths);
            if path.exists() {
                std::fs::remove_file(path)?;
            }
            for name in rec.files().skip(1) {
                best_effort(
                    "removing a subtitle file",
                    std::fs::remove_file(rec.dir(paths).join(name)),
                );
            }
        }
        self.save(paths)
    }

    /// Downloads grouped for the offline shelf: episodes under their series, tracks under their
    /// album, everything else on its own, each group sorted the way the server sorts it.
    pub fn grouped(&self) -> Vec<(String, Vec<&DownloadRecord>)> {
        let mut groups: BTreeMap<String, Vec<&DownloadRecord>> = BTreeMap::new();
        for rec in self.items.values() {
            let key = match rec.item.kind.as_str() {
                "Episode" => rec
                    .item
                    .series_name
                    .clone()
                    .unwrap_or_else(|| "Episodes".into()),
                "Audio" => rec.item.album.clone().unwrap_or_else(|| "Music".into()),
                "Movie" => "Movies".into(),
                _ => "Other".into(),
            };
            groups.entry(key).or_default().push(rec);
        }
        for list in groups.values_mut() {
            list.sort_by_key(|r| {
                (
                    r.item.parent_index_number.unwrap_or(0),
                    r.item.index_number.unwrap_or(0),
                    r.item.name.to_lowercase(),
                )
            });
        }
        groups.into_iter().collect()
    }
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_speed_is_kept_and_defaults_to_normal() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: dir.path().to_path_buf(),
        };
        // A settings file from before speeds existed.
        std::fs::write(paths.settings(), br#"{"stream_quality":"720p-4"}"#).unwrap();
        let mut settings = Settings::load(&paths);
        assert_eq!(
            settings.stream_quality,
            crate::jellyfin::Quality::Hd720,
            "the rest of the file still loads"
        );
        assert_eq!(
            settings.audio_speed,
            crate::player::Speed::NORMAL,
            "no saved speed is 1×"
        );
        settings.audio_speed = crate::player::Speed::from(150);
        assert_eq!(
            settings.starting_speed(true),
            crate::player::Speed::from(150),
            "audio starts at the kept speed"
        );
        assert_eq!(
            settings.starting_speed(false),
            crate::player::Speed::NORMAL,
            "video starts at 1×"
        );
        settings.save(&paths).unwrap();
        assert_eq!(
            Settings::load(&paths),
            settings,
            "the speed survives a restart"
        );
    }

    fn record(id: &str, kind: &str, series: Option<&str>, ep: i32) -> DownloadRecord {
        DownloadRecord {
            item: BaseItem {
                id: id.into(),
                name: format!("n{id}"),
                kind: kind.into(),
                series_name: series.map(Into::into),
                index_number: Some(ep),
                ..Default::default()
            },
            server_id: "s".into(),
            file: format!("{id}.mp4"),
            size: 1,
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
        }
    }

    #[test]
    fn index_round_trips_and_drops_missing_files() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: dir.path().to_path_buf(),
        };
        std::fs::create_dir_all(paths.media_dir()).unwrap();
        std::fs::write(paths.media_dir().join("a.mp4"), b"x").unwrap();
        let mut index = DownloadIndex::default();
        index
            .items
            .insert("a".into(), record("a", "Movie", None, 0));
        index
            .items
            .insert("b".into(), record("b", "Movie", None, 0));
        index.save(&paths).unwrap();
        let loaded = DownloadIndex::load(&paths);
        assert!(loaded.get("a").is_some());
        assert!(loaded.get("b").is_none(), "b has no file on disk");
        assert_eq!(
            loaded.local_path(&paths, "a"),
            Some(paths.media_dir().join("a.mp4"))
        );
    }

    #[test]
    fn chapters_and_segments_are_kept_with_a_download() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: dir.path().to_path_buf(),
        };
        std::fs::create_dir_all(paths.media_dir()).unwrap();
        std::fs::write(paths.media_dir().join("a.mp4"), b"x").unwrap();
        let mut rec = record("a", "Episode", Some("Show"), 1);
        rec.item.chapters = vec![crate::jellyfin::ChapterInfo {
            start_position_ticks: 600_000_000,
            name: Some("Act two".into()),
        }];
        rec.segments = vec![crate::jellyfin::MediaSegment {
            kind: crate::jellyfin::SegmentKind::Intro,
            start_ticks: 0,
            end_ticks: 450_000_000,
        }];
        let mut index = DownloadIndex::default();
        index.items.insert("a".into(), rec.clone());
        index.save(&paths).unwrap();
        assert_eq!(DownloadIndex::load(&paths).get("a"), Some(&rec));

        // An index written before chapters and segments were kept still loads, without them.
        let mut old = serde_json::to_value(&index).unwrap();
        old["items"]["a"]
            .as_object_mut()
            .unwrap()
            .remove("segments");
        old["items"]["a"]["item"]
            .as_object_mut()
            .unwrap()
            .remove("Chapters");
        write_atomic(&paths.downloads_index(), old.to_string().as_bytes()).unwrap();
        let loaded = DownloadIndex::load(&paths);
        let a = loaded.get("a").unwrap();
        assert!(a.segments.is_empty() && a.item.chapters.is_empty());
    }

    #[test]
    fn settings_from_before_skipping_load_with_the_button() {
        let settings: Settings =
            serde_json::from_str(r#"{"stream_quality":"original","download_dir":"/x"}"#).unwrap();
        assert_eq!(settings.skip, crate::chapters::SkipSettings::default());
    }

    #[test]
    fn remove_deletes_the_file_and_its_subtitles() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: dir.path().to_path_buf(),
        };
        std::fs::create_dir_all(paths.media_dir()).unwrap();
        std::fs::write(paths.media_dir().join("a.mp4"), b"x").unwrap();
        let sub = Paths::subtitle_file_in(&paths.media_dir(), "a", 3);
        std::fs::write(&sub, b"WEBVTT").unwrap();
        let mut index = DownloadIndex::default();
        let mut rec = record("a", "Movie", None, 0);
        rec.subtitles.push(crate::subtitles::Track {
            index: 3,
            label: "English".into(),
            language: Some("eng".into()),
            forced: false,
            default: true,
            text: true,
            file: sub.file_name().map(|n| n.to_string_lossy().into_owned()),
        });
        assert_eq!(rec.files().collect::<Vec<_>>(), ["a.mp4", "a.sub3.vtt"]);
        index.items.insert("a".into(), rec);
        index.save(&paths).unwrap();
        assert_eq!(
            DownloadIndex::load(&paths)
                .get("a")
                .unwrap()
                .subtitles
                .len(),
            1,
            "the subtitles are kept in the index"
        );
        index.remove(&paths, "a").unwrap();
        assert!(!paths.media_dir().join("a.mp4").exists());
        assert!(!sub.exists(), "its subtitles go with it");
        assert!(DownloadIndex::load(&paths).items.is_empty());
    }

    #[test]
    fn groups_episodes_by_series_in_order() {
        let mut index = DownloadIndex::default();
        index
            .items
            .insert("e2".into(), record("e2", "Episode", Some("Show"), 2));
        index
            .items
            .insert("e1".into(), record("e1", "Episode", Some("Show"), 1));
        index
            .items
            .insert("m".into(), record("m", "Movie", None, 0));
        let groups = index.grouped();
        let show = groups.iter().find(|(k, _)| k == "Show").unwrap();
        assert_eq!(
            show.1
                .iter()
                .map(|r| r.item.id.as_str())
                .collect::<Vec<_>>(),
            ["e1", "e2"]
        );
        assert!(groups.iter().any(|(k, _)| k == "Movies"));
    }

    #[test]
    fn autoplay_is_on_unless_turned_off() {
        assert!(Settings::default().autoplay);
        let older: Settings = serde_json::from_str(r#"{"stream_quality":"original"}"#).unwrap();
        assert!(older.autoplay, "settings saved before the option had it on");
        let off = Settings {
            autoplay: false,
            ..Settings::default()
        };
        let json = serde_json::to_string(&off).unwrap();
        assert!(!serde_json::from_str::<Settings>(&json).unwrap().autoplay);
    }

    #[test]
    fn file_names_are_sanitized() {
        let paths = Paths {
            root: PathBuf::from("/r"),
        };
        assert_eq!(
            Paths::media_file_in(&paths.media_dir(), "../../etc", "mp4/../x"),
            PathBuf::from("/r/media/etc.mp4x")
        );
    }

    #[test]
    fn downloads_in_a_missing_folder_are_kept_until_it_is_back() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: dir.path().to_path_buf(),
        };
        let drive = dir.path().join("drive");
        std::fs::create_dir_all(&drive).unwrap();
        std::fs::write(drive.join("a.mp4"), b"x").unwrap();
        let mut index = DownloadIndex::default();
        index.items.insert(
            "a".into(),
            DownloadRecord {
                dir: Some(drive.clone()),
                ..record("a", "Movie", None, 0)
            },
        );
        index.items.insert(
            "b".into(),
            DownloadRecord {
                dir: Some(drive.clone()),
                ..record("b", "Movie", None, 0)
            },
        );
        index.save(&paths).unwrap();
        assert_eq!(
            DownloadIndex::load(&paths).local_path(&paths, "a"),
            Some(drive.join("a.mp4"))
        );
        assert!(
            DownloadIndex::load(&paths).get("b").is_none(),
            "its file was deleted"
        );

        std::fs::rename(&drive, dir.path().join("unplugged")).unwrap();
        let unplugged = DownloadIndex::load(&paths);
        let rec = unplugged.get("a").expect("kept while the drive is away");
        assert!(rec.unavailable(&paths));
        assert_eq!(unplugged.local_path(&paths, "a"), None, "but it can't play");
    }

    #[test]
    fn move_file_moves_and_replaces_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("a.mp4");
        std::fs::write(&from, b"media").unwrap();
        let to = dir.path().join("new/place/a.mp4");
        move_file(&from, &to).unwrap();
        assert!(!from.exists());
        assert_eq!(std::fs::read(&to).unwrap(), b"media");
    }

    #[test]
    fn stray_partials_go_and_wanted_ones_stay() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().to_path_buf();
        for f in [
            "keep.mp4.part",
            "stray.mp4.part",
            "old.mkv.moving",
            "done.mp4",
            "keep.mp4",
        ] {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        let mut pending = BTreeMap::new();
        pending.insert(
            "keep".to_owned(),
            PendingDownload {
                item: BaseItem::default(),
                quality: crate::jellyfin::Quality::Original,
                dir: d.clone(),
                audio: None,
                language: None,
            },
        );
        assert_eq!(remove_stray_partials(std::slice::from_ref(&d), &pending), 2);
        assert!(
            d.join("keep.mp4.part").exists(),
            "an unfinished download's part stays"
        );
        assert!(!d.join("stray.mp4.part").exists());
        assert!(!d.join("old.mkv.moving").exists());
        assert!(
            d.join("done.mp4").exists() && d.join("keep.mp4").exists(),
            "finished files stay"
        );
    }
}
