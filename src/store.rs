//! Everything kept on disk: the servers signed in to, downloaded media and its index, settings,
//! and cached artwork.
//!
//! The records live in one SQLite database (`jellocal.db` in the data folder), whose schema is
//! the numbered SQL files in `migrations/`, applied in order when the app starts. Access tokens
//! are kept in the OS credential store (Keychain, Credential Manager, Secret Service), one per
//! server, and only fall back to the database where no store exists.

use crate::jellyfin::BaseItem;
use crate::util::best_effort;
use indexmap::IndexMap;
use rusqlite::{Connection, OptionalExtension, Row, params};
use rusqlite_migration::{M, Migrations};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

const CREDENTIAL_SERVICE: &str = "jellocal";

/// The schema, one migration per file, in order. Append only: a migration that has shipped
/// never changes.
const MIGRATION_LIST: &[M<'static>] = &[
    M::up(include_str!("../migrations/0001_init.sql")),
    M::up(include_str!("../migrations/0002_library_views.sql")),
    M::up(include_str!("../migrations/0003_home_libraries.sql")),
    M::up(include_str!("../migrations/0004_download_collections.sql")),
];
const MIGRATIONS: Migrations<'static> = Migrations::from_slice(MIGRATION_LIST);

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

    pub fn database(&self) -> PathBuf {
        self.root.join("jellocal.db")
    }
    pub fn media_dir(&self) -> PathBuf {
        self.root.join("media")
    }
    pub fn images_dir(&self) -> PathBuf {
        self.root.join("images")
    }
    /// Where a download's media is saved in `dir`, named after its server and item.
    pub fn media_file_in(dir: &Path, key: &DownloadKey, ext: &str) -> PathBuf {
        dir.join(format!("{}.{}", key.file_stem(), sanitize(ext)))
    }
    /// Where a download's copy of its subtitle track `index` is saved in `dir`, beside the media.
    pub fn subtitle_file_in(
        dir: &Path,
        key: &DownloadKey,
        index: i32,
        format: crate::subtitles::Format,
    ) -> PathBuf {
        dir.join(format!(
            "{}.sub{index}.{}",
            key.file_stem(),
            format.extension()
        ))
    }
    pub fn font_file(key: &DownloadKey, index: i32) -> String {
        format!("{}.font{index}", key.file_stem())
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

/// Writes through a temporary file and a rename, so a crash never leaves half a file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

/// Makes `path` (created empty if it isn't there), and the WAL files beside it, readable and
/// writable by its owner only.
#[cfg(unix)]
fn restrict_to_owner(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    // A WAL left by a crash keeps the permissions it was made with.
    for suffix in ["-wal", "-shm"] {
        let mut side = path.as_os_str().to_owned();
        side.push(suffix);
        let side = PathBuf::from(side);
        if side.exists() {
            std::fs::set_permissions(&side, std::fs::Permissions::from_mode(0o600))?;
        }
    }
    Ok(())
}

/// Windows keeps a user's app data to that user already.
#[cfg(not(unix))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "the same signature as the Unix version, which can fail"
)]
const fn restrict_to_owner(_: &Path) -> io::Result<()> {
    Ok(())
}

/// Identifies a download: an item id is only unique on its own server.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DownloadKey {
    pub server_id: String,
    pub item_id: String,
}

impl DownloadKey {
    pub fn new(server_id: impl Into<String>, item_id: impl Into<String>) -> Self {
        Self {
            server_id: server_id.into(),
            item_id: item_id.into(),
        }
    }

    /// The start of its files' names: `<server>_<item>`, so two servers' items never share a
    /// file.
    pub fn file_stem(&self) -> String {
        format!("{}_{}", sanitize(&self.server_id), sanitize(&self.item_id))
    }
}

/// The SQLite database behind the app's records. Lives on the UI thread; every call is quick.
pub struct Store {
    conn: Connection,
    /// Whether it's the file on disk, not the in-memory fallback.
    on_disk: bool,
}

impl Store {
    /// Opens (or creates) the database in `paths`, bringing its schema up to date.
    pub fn open(paths: &Paths) -> Result<Self, String> {
        std::fs::create_dir_all(&paths.root)
            .map_err(|e| format!("couldn't make {}: {e}", paths.root.display()))?;
        // Only this user can read it: it can hold a token where there's no credential store.
        // SQLite gives the WAL and shared-memory files the same permissions.
        restrict_to_owner(&paths.database()).map_err(|e| e.to_string())?;
        let conn = Connection::open(paths.database()).map_err(|e| e.to_string())?;
        // WAL: a crash mid-write never loses what was committed before it.
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| e.to_string())?;
        Self::prepare(conn, true)
    }

    /// A database that lives only as long as the app: the fallback when the file can't be
    /// opened, and for tests.
    #[expect(
        clippy::expect_used,
        reason = "an empty in-memory database fails only on a broken migration, which \
                  `the_migrations_are_valid` catches"
    )]
    pub fn in_memory() -> Self {
        let conn = Connection::open_in_memory().expect("SQLite opens an in-memory database");
        Self::prepare(conn, false).expect("the migrations apply to an empty database")
    }

    fn prepare(mut conn: Connection, on_disk: bool) -> Result<Self, String> {
        conn.pragma_update(None, "foreign_keys", "ON")
            .map_err(|e| e.to_string())?;
        MIGRATIONS
            .to_latest(&mut conn)
            .map_err(|e| format!("couldn't update the database: {e}"))?;
        conn.execute(
            "INSERT OR IGNORE INTO app_state (id, device_id) VALUES (1, ?1)",
            [uuid::Uuid::new_v4().to_string()],
        )
        .map_err(|e| e.to_string())?;
        Ok(Self { conn, on_disk })
    }

    /// Whether it's the database file, not the in-memory fallback for when that can't open.
    pub const fn is_on_disk(&self) -> bool {
        self.on_disk
    }

    /// This install's id, sent to every server.
    pub fn device_id(&self) -> rusqlite::Result<String> {
        self.conn
            .query_row("SELECT device_id FROM app_state WHERE id = 1", [], |r| {
                r.get(0)
            })
    }

    // --- Settings ------------------------------------------------------------------------------

    /// The saved settings, read before the app starts (for what the window is made with); the
    /// defaults when the database can't be opened.
    pub fn startup_settings(paths: &Paths) -> Settings {
        Self::open(paths).map_or_else(|_| Settings::default(), |store| store.settings())
    }

    /// The saved settings; the defaults when there are none or they can't be read.
    pub fn settings(&self) -> Settings {
        self.conn
            .query_row("SELECT settings FROM app_state WHERE id = 1", [], |r| {
                r.get::<_, String>(0)
            })
            .ok()
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default()
    }

    pub fn save_settings(&self, settings: &Settings) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE app_state SET settings = ?1 WHERE id = 1",
            [to_json(settings)?],
        )?;
        Ok(())
    }

    /// The account's Home selection. Until the first hide all libraries are shown.
    pub fn home_libraries(&self, session: &Session) -> Option<HomeLibraries> {
        Self::read_home_libraries(&self.conn, session).unwrap_or_else(|e| {
            eprintln!("jellocal: couldn't read the Home selection: {e}");
            None
        })
    }

    fn read_home_libraries(
        conn: &Connection,
        session: &Session,
    ) -> rusqlite::Result<Option<HomeLibraries>> {
        conn.query_row(
            "SELECT selection FROM home_libraries WHERE server_id = ?1 AND user_id = ?2",
            params![session.server_id, session.user_id],
            |r| json_col(r, 0),
        )
        .optional()
    }

    /// Take the write lock before reading so edits from two instances cannot lose each other.
    pub fn update_home_libraries(
        &mut self,
        session: &Session,
        change: impl FnOnce(Option<HomeLibraries>) -> HomeLibraries,
    ) -> rusqlite::Result<HomeLibraries> {
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let home = change(Self::read_home_libraries(&tx, session)?);
        tx.execute(
            "INSERT OR REPLACE INTO home_libraries (server_id, user_id, selection)
             VALUES (?1, ?2, ?3)",
            params![session.server_id, session.user_id, to_json(&home)?],
        )?;
        tx.commit()?;
        Ok(home)
    }

    /// How `library` on `server_id` was last sorted and filtered; `None` when it never was, or
    /// was saved in a shape this version can't read.
    pub fn library_view(
        &self,
        server_id: &str,
        library_id: &str,
    ) -> rusqlite::Result<Option<crate::jellyfin::browse::View>> {
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT view FROM library_views WHERE server_id = ?1 AND library_id = ?2",
                [server_id, library_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(json.and_then(|j| serde_json::from_str(&j).ok()))
    }

    pub fn save_library_view(
        &self,
        server_id: &str,
        library_id: &str,
        view: &crate::jellyfin::browse::View,
    ) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO library_views (server_id, library_id, view)
             VALUES (?1, ?2, ?3)",
            params![server_id, library_id, to_json(view)?],
        )?;
        Ok(())
    }

    // --- Servers and sign-ins ------------------------------------------------------------------

    /// Every signed-in account, the most recently used first.
    pub fn sessions(&self) -> rusqlite::Result<Vec<Session>> {
        let mut stmt = self.conn.prepare(
            "SELECT s.id, s.url, s.name, a.user_id, a.user_name, a.can_download,
                    a.token_fallback
             FROM accounts a JOIN servers s ON s.id = a.server_id
             ORDER BY a.last_used_at DESC, s.name",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Session {
                server_id: r.get(0)?,
                server_url: r.get(1)?,
                server_name: r.get(2)?,
                user_id: r.get(3)?,
                user_name: r.get(4)?,
                can_download: r.get(5)?,
                token_fallback: r.get(6)?,
            })
        })?;
        rows.collect()
    }

    /// The account in use, if any.
    pub fn active_server(&self) -> rusqlite::Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT active_server FROM app_state WHERE id = 1",
                [],
                |r| r.get(0),
            )
            .optional()
            .map(Option::flatten)
    }

    /// Saves a sign-in (a new one, or a server's details changing) and makes it the one in use.
    pub fn save_session(&self, session: &Session) -> rusqlite::Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO servers (id, url, name) VALUES (?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET url = excluded.url, name = excluded.name",
            params![session.server_id, session.server_url, session.server_name],
        )?;
        tx.execute(
            "INSERT INTO accounts
                 (server_id, user_id, user_name, can_download, token_fallback, last_used_at)
             VALUES (?1, ?2, ?3, ?4, ?5, MAX(?6, (SELECT COALESCE(MAX(last_used_at), 0) + 1
                                                 FROM accounts)))
             ON CONFLICT (server_id) DO UPDATE SET
                 user_id = excluded.user_id, user_name = excluded.user_name,
                 can_download = excluded.can_download,
                 token_fallback = excluded.token_fallback,
                 last_used_at = excluded.last_used_at",
            params![
                session.server_id,
                session.user_id,
                session.user_name,
                session.can_download,
                session.token_fallback,
                now_secs(),
            ],
        )?;
        tx.execute(
            "UPDATE app_state SET active_server = ?1 WHERE id = 1",
            [&session.server_id],
        )?;
        tx.commit()
    }

    /// Makes `server_id`'s account the one in use.
    pub fn set_active(&self, server_id: &str) -> rusqlite::Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE accounts
             SET last_used_at = MAX(?2, (SELECT MAX(last_used_at) + 1 FROM accounts))
             WHERE server_id = ?1",
            params![server_id, now_secs()],
        )?;
        tx.execute(
            "UPDATE app_state SET active_server = ?1 WHERE id = 1",
            [server_id],
        )?;
        tx.commit()
    }

    pub fn set_can_download(&self, server_id: &str, can: bool) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE accounts SET can_download = ?2 WHERE server_id = ?1",
            params![server_id, can],
        )?;
        Ok(())
    }

    /// Forgets the account on `server_id` (it stops being the one in use, if it was). The
    /// server and its downloads stay.
    pub fn forget_session(&self, server_id: &str) -> rusqlite::Result<()> {
        self.conn
            .execute("DELETE FROM accounts WHERE server_id = ?1", [server_id])?;
        Ok(())
    }

    /// What to call every server known here, by id, to say where a download came from: its
    /// name, or its address when it has none. Where labels are cut short, what tells servers
    /// apart comes first: the address when another server has the same name, and the start of
    /// the id when the address is the same too (a reinstall).
    pub fn server_names(&self) -> rusqlite::Result<BTreeMap<String, String>> {
        let mut stmt = self.conn.prepare("SELECT id, name, url FROM servers")?;
        let rows: Vec<(String, String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let host = |url: &str| {
            let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
            rest.trim_end_matches('/').to_owned()
        };
        let shared = |name: &str| rows.iter().filter(|(_, n, _)| n == name).count() > 1;
        let labels: Vec<(&String, String)> = rows
            .iter()
            .map(|(id, name, url)| {
                let label = if name.is_empty() {
                    host(url)
                } else if shared(name) {
                    format!("{} · {name}", host(url))
                } else {
                    name.clone()
                };
                (id, label)
            })
            .collect();
        Ok(labels
            .iter()
            .map(|(id, label)| {
                let twins = labels.iter().filter(|(_, l)| l == label).count() > 1;
                let label = if twins {
                    format!("#{} {label}", id.chars().take(6).collect::<String>())
                } else {
                    label.clone()
                };
                ((*id).clone(), label)
            })
            .collect())
    }

    // --- Downloads -----------------------------------------------------------------------------

    /// Every download, finished and pending. A finished one whose file was deleted outside the
    /// app is no longer an offline copy and is forgotten; one whose whole folder is missing (an
    /// unplugged drive) is kept for when it's back.
    pub fn downloads(&self, paths: &Paths) -> rusqlite::Result<DownloadIndex> {
        let mut index = DownloadIndex::default();
        let mut stmt = self.conn.prepare(
            "SELECT server_id, item_id, item, file, dir, size, image, quality, audio, subtitles,
                    segments, completed_at, position, played, position_at, pending_sync
             FROM downloads",
        )?;
        let records = stmt.query_map([], record_from_row)?;
        let mut gone = Vec::new();
        for rec in records {
            let rec = rec?;
            if rec.unavailable(paths) || rec.path(paths).is_file() {
                index.items.insert(rec.key(), rec);
            } else {
                gone.push(rec.key());
            }
        }
        for key in gone {
            self.delete_download(&key)?;
        }
        let mut stmt = self.conn.prepare(
            "SELECT server_id, item, quality, dir, audio, language FROM pending_downloads
             ORDER BY queued_at, rowid",
        )?;
        let pending = stmt.query_map([], |r| {
            Ok(PendingDownload {
                server_id: r.get(0)?,
                item: json_col(r, 1)?,
                quality: enum_col(r, 2)?,
                dir: PathBuf::from(r.get::<_, String>(3)?),
                audio: r.get(4)?,
                language: r.get(5)?,
            })
        })?;
        for p in pending {
            let p = p?;
            index.pending.insert(p.key(), p);
        }
        let mut stmt = self
            .conn
            .prepare("SELECT server_id, collection_id, episodes FROM download_collections")?;
        for entry in stmt.query_map([], |r| {
            Ok((
                DownloadKey {
                    server_id: r.get(0)?,
                    item_id: r.get(1)?,
                },
                json_col(r, 2)?,
            ))
        })? {
            let (key, ids) = entry?;
            index.collection_members.insert(key, ids);
        }
        Ok(index)
    }

    pub fn save_collection(
        &self,
        key: &DownloadKey,
        ids: &BTreeSet<String>,
    ) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO download_collections VALUES (?1, ?2, ?3)",
            params![key.server_id, key.item_id, to_json(ids)?],
        )?;
        Ok(())
    }

    /// Saves a finished download, or the changes to one (its position, its folder).
    pub fn put_download(&self, rec: &DownloadRecord) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO downloads
                 (server_id, item_id, item, file, dir, size, image, quality, audio, subtitles,
                  segments, completed_at, position, played, position_at, pending_sync)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
            params![
                rec.server_id,
                rec.item.id,
                to_json(&rec.item)?,
                rec.file,
                rec.dir.as_deref().map(|d| d.to_string_lossy()),
                rec.size,
                rec.image,
                enum_text(&rec.quality)?,
                rec.audio,
                to_json(&rec.subtitles)?,
                to_json(&rec.segments)?,
                rec.completed_at,
                rec.position,
                rec.played,
                rec.position_at,
                rec.pending_sync,
            ],
        )?;
        Ok(())
    }

    pub fn delete_download(&self, key: &DownloadKey) -> rusqlite::Result<()> {
        self.conn.execute(
            "DELETE FROM downloads WHERE server_id = ?1 AND item_id = ?2",
            params![key.server_id, key.item_id],
        )?;
        Ok(())
    }

    pub fn update_pending<'a>(
        &self,
        added: impl Iterator<Item = &'a PendingDownload>,
        removed: &[DownloadKey],
    ) -> rusqlite::Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for p in added {
            self.put_pending(p)?;
        }
        for key in removed {
            self.delete_pending(key)?;
        }
        tx.commit()
    }

    fn put_pending(&self, p: &PendingDownload) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO pending_downloads
                 (server_id, item_id, item, quality, dir, audio, language, queued_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                p.server_id,
                p.item.id,
                to_json(&p.item)?,
                enum_text(&p.quality)?,
                p.dir.to_string_lossy(),
                p.audio,
                p.language,
                now_secs(),
            ],
        )?;
        Ok(())
    }

    /// Saves a download that just finished, and forgets it as pending, together: a crash
    /// between the two would start it again.
    pub fn finish_download(&self, rec: &DownloadRecord) -> rusqlite::Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        self.put_download(rec)?;
        self.delete_pending(&rec.key())?;
        tx.commit()
    }

    pub fn delete_pending(&self, key: &DownloadKey) -> rusqlite::Result<()> {
        self.conn.execute(
            "DELETE FROM pending_downloads WHERE server_id = ?1 AND item_id = ?2",
            params![key.server_id, key.item_id],
        )?;
        Ok(())
    }
}

fn record_from_row(r: &Row<'_>) -> rusqlite::Result<DownloadRecord> {
    Ok(DownloadRecord {
        server_id: r.get(0)?,
        item: json_col(r, 2)?,
        file: r.get(3)?,
        dir: r.get::<_, Option<String>>(4)?.map(PathBuf::from),
        size: r.get(5)?,
        image: r.get(6)?,
        quality: enum_col(r, 7)?,
        audio: r.get(8)?,
        subtitles: json_col(r, 9)?,
        segments: json_col(r, 10)?,
        completed_at: r.get(11)?,
        position: r.get(12)?,
        played: r.get(13)?,
        position_at: r.get(14)?,
        pending_sync: r.get(15)?,
    })
}

fn to_json<T: Serialize>(value: &T) -> rusqlite::Result<String> {
    serde_json::to_string(value).map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.into()))
}

/// A column holding a value as JSON.
fn json_col<T: DeserializeOwned>(r: &Row<'_>, idx: usize) -> rusqlite::Result<T> {
    let raw: String = r.get(idx)?;
    serde_json::from_str(&raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, e.into())
    })
}

/// A unit enum as the bare string serde names it (`"720p-4"`, not `"\"720p-4\""`).
fn enum_text<T: Serialize>(value: &T) -> rusqlite::Result<String> {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(s)) => Ok(s),
        Ok(other) => Ok(other.to_string()),
        Err(e) => Err(rusqlite::Error::ToSqlConversionFailure(e.into())),
    }
}

fn enum_col<T: DeserializeOwned>(r: &Row<'_>, idx: usize) -> rusqlite::Result<T> {
    let raw: String = r.get(idx)?;
    serde_json::from_value(serde_json::Value::String(raw)).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, e.into())
    })
}

/// A custom Home selection. Showing all libraries leaves the selection intact.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct HomeLibraries {
    pub selected: BTreeSet<String>,
    pub show_all: bool,
}

/// Preferences that outlive a session, shared by every server.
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
    #[serde(default = "default_download_limit")]
    pub download_limit: usize,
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
    /// Whether HDR video shows at the display's full brightness, where it can (the window then
    /// renders in extended-range linear colour); otherwise it's tone-mapped to SDR. Read when
    /// the app starts. Off unless turned on.
    #[serde(default)]
    pub hdr_video: bool,
}

const fn default_download_limit() -> usize {
    2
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
            download_limit: default_download_limit(),
            download_dir: None,
            audio_speed: crate::player::Speed::default(),
            audio_language: None,
            subtitles: crate::subtitles::Preference::default(),
            skip: crate::chapters::SkipSettings::default(),
            autoplay: true,
            hdr_video: false,
        }
    }
}

impl Settings {
    pub const MAX_DOWNLOADS: usize = 4;

    pub fn simultaneous_downloads(&self) -> usize {
        self.download_limit.clamp(1, Self::MAX_DOWNLOADS)
    }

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
}

/// A user signed in to a server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    pub server_url: String,
    pub server_id: String,
    pub server_name: String,
    pub user_id: String,
    pub user_name: String,
    pub can_download: bool,
    /// Only set where the platform has no credential store.
    pub token_fallback: Option<String>,
}

impl Session {
    /// Where its token is kept in the credential store: one entry per server, since the store
    /// keeps one secret per service.
    fn credential_service(server_id: &str) -> String {
        format!("{CREDENTIAL_SERVICE}:{server_id}")
    }

    /// Puts `token` in the credential store. Only where the platform has none does it go in
    /// `token_fallback`, to be saved with the session; a store that refuses it (a declined
    /// prompt, a locked keychain) is an error. With `on_disk` false (the database couldn't
    /// open, so this run's sign-ins live in memory) it stays in `token_fallback` too: the
    /// credential store may hold a saved account's token for the server, which it mustn't
    /// replace. Blocks on the credential store; call off the UI thread.
    pub fn keep_token(&mut self, token: &str, on_disk: bool) -> Result<(), String> {
        use rune::credentials::{CredentialError, Credentials};
        if !on_disk {
            self.token_fallback = Some(token.to_owned());
            return Ok(());
        }
        let creds = Credentials::system();
        let service = Self::credential_service(&self.server_id);
        match creds.write(&service, &self.user_id, token.as_bytes()) {
            // In the store, or in its in-memory stand-in (a headless run), which reads it back
            // for as long as the process lasts and must never put it on disk.
            Ok(()) => {
                self.token_fallback = None;
                Ok(())
            }
            Err(CredentialError::Unsupported) => {
                self.token_fallback = Some(token.to_owned());
                Ok(())
            }
            Err(e) => Err(format!("the sign-in couldn't be saved: {e}")),
        }
    }

    /// The stored token: `Ok(None)` when there's none, an error when the credential store
    /// couldn't be read (locked, or the prompt declined), which a retry may get past. Blocks on
    /// the credential store; call off the UI thread.
    pub fn token(&self) -> Result<Option<String>, String> {
        if let Some(t) = &self.token_fallback {
            return Ok(Some(t.clone()));
        }
        let creds = rune::credentials::Credentials::system();
        let cred = creds
            .read(&Self::credential_service(&self.server_id))
            .map_err(|e| e.to_string())?;
        match cred.filter(|c| c.account() == self.user_id) {
            Some(c) => Ok(Some(String::from_utf8_lossy(c.secret()).into_owned())),
            // A headless run's in-memory store can't see the system's: the token may well be
            // there, so the account is kept.
            None if !creds.is_persistent() => {
                Err("this run doesn't use the system credential store".to_owned())
            }
            None => Ok(None),
        }
    }

    /// Removes `server_id`'s token from the credential store. Blocks; call off the UI thread.
    pub fn delete_token(server_id: &str) -> Result<(), String> {
        rune::credentials::Credentials::system()
            .delete(&Self::credential_service(server_id))
            // Whether there was a token to remove doesn't matter: either way there's none now.
            .map(drop)
            .map_err(|e| e.to_string())
    }
}

/// One downloaded item: its metadata (so it can be listed and played with no server), where the
/// media and artwork live, and the local playback position.
#[derive(Clone, Debug, PartialEq)]
pub struct DownloadRecord {
    pub item: BaseItem,
    /// The server it came from.
    pub server_id: String,
    /// File name inside its folder.
    pub file: String,
    pub size: u64,
    /// File name inside the images directory, when artwork was cached.
    pub image: Option<String>,
    pub position: f64,
    pub completed_at: u64,
    /// The quality it was downloaded at.
    pub quality: crate::jellyfin::Quality,
    /// The folder it's in; `None` for the default media folder.
    pub dir: Option<PathBuf>,
    /// Watched to the end here.
    pub played: bool,
    /// When `position`/`played` last changed (Unix seconds), here or from the server.
    pub position_at: u64,
    /// A local change the server hasn't been told about yet (watched offline, say).
    pub pending_sync: bool,
    /// The audio track chosen for it (a stream index), when one was. The audio tracks the file
    /// holds are in `item.media_sources`.
    pub audio: Option<i32>,
    /// Its text subtitle tracks, each saved as a file beside the media.
    pub subtitles: Vec<crate::subtitles::Track>,
    /// Its intros, credits and the like, so they can be skipped offline. (Its chapters are kept
    /// with `item`.)
    pub segments: Vec<crate::jellyfin::MediaSegment>,
}

impl DownloadRecord {
    pub fn key(&self) -> DownloadKey {
        DownloadKey::new(&self.server_id, &self.item.id)
    }

    pub fn dir(&self, paths: &Paths) -> PathBuf {
        self.dir.clone().unwrap_or_else(|| paths.media_dir())
    }

    pub fn path(&self, paths: &Paths) -> PathBuf {
        self.dir(paths).join(&self.file)
    }

    /// The names of its files in its folder: the media, then its subtitles and fonts.
    pub fn files(&self) -> impl Iterator<Item = String> {
        let fonts = self
            .item
            .media_sources
            .iter()
            .flat_map(crate::jellyfin::MediaSourceInfo::font_indices)
            .map(|index| Paths::font_file(&self.key(), index));
        std::iter::once(self.file.clone())
            .chain(self.subtitles.iter().filter_map(|t| t.file.clone()))
            .chain(fonts)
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

/// The downloads in memory, as the views read them: a copy of what the [`Store`] holds, which
/// every change is written through to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DownloadIndex {
    pub items: BTreeMap<DownloadKey, DownloadRecord>,
    pub collection_members: BTreeMap<DownloadKey, BTreeSet<String>>,
    /// Server queue order, restored by `queued_at` and `rowid` on startup.
    pub pending: IndexMap<DownloadKey, PendingDownload>,
}

/// A download in progress, saved so it continues after the app quits.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingDownload {
    /// The server it comes from, which has to be the one in use to continue it.
    pub server_id: String,
    pub item: BaseItem,
    pub quality: crate::jellyfin::Quality,
    /// The folder it's going into, which holds its `.part` file.
    pub dir: PathBuf,
    /// The audio track to keep (a stream index); `None` when the item's tracks weren't known
    /// as it started, and `language` picks it.
    pub audio: Option<i32>,
    /// The preferred audio language as it started, so a retry keeps the same track (and its
    /// `.part` file stays the same kind of file).
    pub language: Option<String>,
}

impl PendingDownload {
    pub fn key(&self) -> DownloadKey {
        DownloadKey::new(&self.server_id, &self.item.id)
    }
}

/// Deletes the half-written files (`<stem>.<ext>.part`, and `.moving` copies from an
/// interrupted move) in `dirs` that no unfinished download in `pending` will pick up again.
/// Returns how many.
pub fn remove_stray_partials(
    dirs: &[PathBuf],
    pending: &IndexMap<DownloadKey, PendingDownload>,
) -> usize {
    let wanted: Vec<(String, &PathBuf)> = pending
        .iter()
        .map(|(key, p)| (key.file_stem(), &p.dir))
        .collect();
    let mut removed = 0;
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            // Only files the app writes itself: `<stem>.<ext>.part` and `<stem>.<ext>.moving`.
            let ext = Path::new(&name)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or_default();
            let partial = ext == "part" || ext == "moving";
            let stem = name.split('.').next().unwrap_or_default();
            let kept = wanted.iter().any(|(s, d)| s == stem && *d == dir);
            if partial && !kept && std::fs::remove_file(entry.path()).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

impl DownloadIndex {
    pub fn get(&self, key: &DownloadKey) -> Option<&DownloadRecord> {
        self.items.get(key)
    }

    pub fn local_path(&self, paths: &Paths, key: &DownloadKey) -> Option<PathBuf> {
        let path = self.items.get(key)?.path(paths);
        path.is_file().then_some(path)
    }

    /// Deletes a download: its files and its record.
    pub fn remove(&mut self, paths: &Paths, store: &Store, key: &DownloadKey) -> io::Result<()> {
        if let Some(rec) = self.items.remove(key) {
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
        store.delete_download(key).map_err(io::Error::other)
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

    fn temp() -> (tempfile::TempDir, Paths, Store) {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: dir.path().to_path_buf(),
        };
        let store = Store::open(&paths).unwrap();
        (dir, paths, store)
    }

    fn session(server: &str, user: &str) -> Session {
        Session {
            server_url: format!("https://{server}.example"),
            server_id: server.into(),
            server_name: format!("{server} name"),
            user_id: format!("{user}-id"),
            user_name: user.into(),
            can_download: true,
            token_fallback: Some("t".into()),
        }
    }

    fn record(server: &str, id: &str, kind: &str, series: Option<&str>, ep: i32) -> DownloadRecord {
        DownloadRecord {
            item: BaseItem {
                id: id.into(),
                name: format!("n{id}"),
                kind: kind.into(),
                series_name: series.map(Into::into),
                index_number: Some(ep),
                ..Default::default()
            },
            server_id: server.into(),
            file: format!("{}.mp4", DownloadKey::new(server, id).file_stem()),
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

    /// Saves `rec` with its server (downloads reference one) and a file on disk.
    fn put(paths: &Paths, store: &Store, rec: &DownloadRecord) {
        let mut s = session(&rec.server_id, "u");
        s.server_id.clone_from(&rec.server_id);
        store.save_session(&s).unwrap();
        std::fs::create_dir_all(rec.dir(paths)).unwrap();
        std::fs::write(rec.path(paths), b"x").unwrap();
        store.put_download(rec).unwrap();
    }

    #[test]
    fn the_migrations_are_valid() {
        MIGRATIONS.validate().unwrap();
    }

    #[test]
    fn a_library_view_is_kept_per_server() {
        use crate::jellyfin::browse::{Sort, View};
        let (_dir, paths, store) = temp();
        store.save_session(&session("one", "u")).unwrap();
        store.save_session(&session("two", "u")).unwrap();
        assert_eq!(store.library_view("one", "lib").unwrap(), None);
        let mut view = View::default();
        view.choose_sort(Sort::DateAdded);
        view.filters.genres.insert("Drama".into());
        store.save_library_view("one", "lib", &view).unwrap();
        drop(store);
        let store = Store::open(&paths).unwrap();
        assert_eq!(
            store.library_view("one", "lib").unwrap(),
            Some(view.clone())
        );
        assert_eq!(
            store.library_view("two", "lib").unwrap(),
            None,
            "the same id on another server is another library"
        );
        view.descending = false;
        store.save_library_view("one", "lib", &view).unwrap();
        assert_eq!(store.library_view("one", "lib").unwrap(), Some(view));
    }

    #[test]
    fn reopening_keeps_the_device_id_and_settings() {
        let (_dir, paths, store) = temp();
        let id = store.device_id().unwrap();
        assert_ne!(id, "");
        let settings = Settings {
            download_limit: 3,
            audio_speed: crate::player::Speed::from(150),
            ..Settings::default()
        };
        store.save_settings(&settings).unwrap();
        drop(store);
        let store = Store::open(&paths).unwrap();
        assert_eq!(store.device_id().unwrap(), id, "the device keeps its id");
        assert_eq!(store.settings(), settings, "preferences survive a restart");
    }

    #[test]
    fn download_limit_defaults_to_two_and_stays_in_range() {
        let mut settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings.simultaneous_downloads(), 2);
        settings.download_limit = 0;
        assert_eq!(settings.simultaneous_downloads(), 1);
        settings.download_limit = 100;
        assert_eq!(settings.simultaneous_downloads(), 4);
    }

    #[test]
    fn audio_speed_is_kept_and_defaults_to_normal() {
        let settings: Settings = serde_json::from_str(r#"{"stream_quality":"720p-4"}"#).unwrap();
        assert_eq!(settings.stream_quality, crate::jellyfin::Quality::Hd720);
        assert_eq!(
            settings.audio_speed,
            crate::player::Speed::NORMAL,
            "no saved speed is 1×"
        );
        let settings = Settings {
            audio_speed: crate::player::Speed::from(150),
            ..settings
        };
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
    }

    #[test]
    fn several_servers_stay_signed_in_and_one_is_active() {
        let (_dir, _paths, store) = temp();
        assert_eq!(store.active_server().unwrap(), None);
        store.save_session(&session("a", "ann")).unwrap();
        store.save_session(&session("b", "bob")).unwrap();
        assert_eq!(store.active_server().unwrap().as_deref(), Some("b"));
        let all = store.sessions().unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0], session("b", "bob"), "the latest sign-in first");

        store.set_active("a").unwrap();
        assert_eq!(store.active_server().unwrap().as_deref(), Some("a"));

        store.forget_session("a").unwrap();
        assert_eq!(
            store.active_server().unwrap(),
            None,
            "signed out of the active one"
        );
        assert_eq!(store.sessions().unwrap(), [session("b", "bob")]);
        assert_eq!(
            store.server_names().unwrap().get("a").map(String::as_str),
            Some("a name"),
            "the server is remembered for its downloads"
        );
    }

    #[test]
    fn servers_with_the_same_name_are_told_apart() {
        let (_dir, _paths, store) = temp();
        let mut a = session("a", "ann");
        let mut b = session("b", "bob");
        a.server_name = "Jellyfin".into();
        b.server_name = "Jellyfin".into();
        let mut c = session("c", "cat");
        c.server_name = String::new();
        for s in [&a, &b, &c, &session("d", "dan")] {
            store.save_session(s).unwrap();
        }
        let names = store.server_names().unwrap();
        assert_eq!(
            names["a"], "a.example · Jellyfin",
            "what differs comes first"
        );
        assert_eq!(names["b"], "b.example · Jellyfin");
        assert_eq!(names["c"], "c.example", "no name: its address");
        assert_eq!(names["d"], "d name");

        // Reinstalled at the same address: a new id, the same name and address.
        let mut again = session("e2e2e2e2", "eve");
        again.server_name = "Jellyfin".into();
        again.server_url = "https://a.example".into();
        store.save_session(&again).unwrap();
        let names = store.server_names().unwrap();
        assert_eq!(names["a"], "#a a.example · Jellyfin");
        assert_eq!(names["e2e2e2e2"], "#e2e2e2 a.example · Jellyfin");
    }

    #[test]
    fn downloads_round_trip_and_drop_missing_files() {
        let (_dir, paths, store) = temp();
        let mut a = record("s", "a", "Movie", None, 0);
        a.item.chapters = vec![crate::jellyfin::ChapterInfo {
            start_position_ticks: 600_000_000,
            name: Some("Act two".into()),
        }];
        a.segments = vec![crate::jellyfin::MediaSegment {
            kind: crate::jellyfin::SegmentKind::Intro,
            start_ticks: 0,
            end_ticks: 450_000_000,
        }];
        a.quality = crate::jellyfin::Quality::Hd720;
        a.audio = Some(2);
        a.position = 12.5;
        a.pending_sync = true;
        put(&paths, &store, &a);
        let b = record("s", "b", "Movie", None, 0);
        put(&paths, &store, &b);
        std::fs::remove_file(b.path(&paths)).unwrap();

        let loaded = store.downloads(&paths).unwrap();
        assert_eq!(
            loaded.get(&a.key()),
            Some(&a),
            "everything about it is kept"
        );
        assert!(loaded.get(&b.key()).is_none(), "b has no file on disk");
        assert_eq!(
            store.downloads(&paths).unwrap().items.len(),
            1,
            "and is forgotten"
        );
        assert_eq!(
            loaded.local_path(&paths, &a.key()),
            Some(paths.media_dir().join("s_a.mp4"))
        );
    }

    #[test]
    fn the_same_item_id_on_two_servers_are_two_downloads() {
        let (_dir, paths, store) = temp();
        put(&paths, &store, &record("one", "x", "Movie", None, 0));
        put(&paths, &store, &record("two", "x", "Movie", None, 0));
        let index = store.downloads(&paths).unwrap();
        assert_eq!(index.items.len(), 2);
        assert_ne!(
            index.local_path(&paths, &DownloadKey::new("one", "x")),
            index.local_path(&paths, &DownloadKey::new("two", "x")),
        );
    }

    #[test]
    fn signing_out_keeps_the_downloads() {
        let (_dir, paths, store) = temp();
        put(&paths, &store, &record("s", "a", "Movie", None, 0));
        store.forget_session("s").unwrap();
        assert_eq!(store.downloads(&paths).unwrap().items.len(), 1);
    }

    #[test]
    fn pending_downloads_round_trip() {
        let (_dir, paths, store) = temp();
        store.save_session(&session("s", "u")).unwrap();
        let p = PendingDownload {
            server_id: "s".into(),
            item: BaseItem {
                id: "a".into(),
                ..Default::default()
            },
            quality: crate::jellyfin::Quality::Sd480,
            dir: paths.media_dir(),
            audio: Some(1),
            language: Some("fra".into()),
        };
        store.put_pending(&p).unwrap();
        assert_eq!(
            store.downloads(&paths).unwrap().pending.get(&p.key()),
            Some(&p)
        );
        store.delete_pending(&p.key()).unwrap();
        assert!(store.downloads(&paths).unwrap().pending.is_empty());
    }

    #[test]
    fn finishing_a_download_forgets_it_as_pending() {
        let (_dir, paths, store) = temp();
        let rec = record("s", "a", "Movie", None, 0);
        put(&paths, &store, &rec);
        store
            .put_pending(&PendingDownload {
                server_id: "s".into(),
                item: rec.item.clone(),
                quality: rec.quality,
                dir: paths.media_dir(),
                audio: None,
                language: None,
            })
            .unwrap();
        store.finish_download(&rec).unwrap();
        let index = store.downloads(&paths).unwrap();
        assert!(index.pending.is_empty() && index.get(&rec.key()).is_some());
    }

    #[cfg(unix)]
    #[test]
    fn only_its_owner_can_read_the_database() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, paths, _store) = temp();
        let mode = std::fs::metadata(paths.database())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn remove_deletes_the_file_and_its_subtitles() {
        let (_dir, paths, store) = temp();
        let mut rec = record("s", "a", "Movie", None, 0);
        let sub = Paths::subtitle_file_in(
            &paths.media_dir(),
            &rec.key(),
            3,
            crate::subtitles::Format::Vtt,
        );
        rec.subtitles.push(crate::subtitles::Track {
            index: 3,
            label: "English".into(),
            language: Some("eng".into()),
            forced: false,
            default: true,
            text: true,
            format: crate::subtitles::Format::Vtt,
            file: sub.file_name().map(|n| n.to_string_lossy().into_owned()),
        });
        put(&paths, &store, &rec);
        std::fs::write(&sub, b"WEBVTT").unwrap();
        assert_eq!(rec.files().collect::<Vec<_>>(), ["s_a.mp4", "s_a.sub3.vtt"]);
        let mut index = store.downloads(&paths).unwrap();
        assert_eq!(index.get(&rec.key()).unwrap().subtitles.len(), 1);
        index.remove(&paths, &store, &rec.key()).unwrap();
        assert!(!rec.path(&paths).exists());
        assert!(!sub.exists(), "its subtitles go with it");
        assert!(store.downloads(&paths).unwrap().items.is_empty());
    }

    #[test]
    fn groups_episodes_by_series_in_order() {
        let mut index = DownloadIndex::default();
        for rec in [
            record("s", "e2", "Episode", Some("Show"), 2),
            record("s", "e1", "Episode", Some("Show"), 1),
            record("s", "m", "Movie", None, 0),
        ] {
            index.items.insert(rec.key(), rec);
        }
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
    fn settings_from_before_skipping_load_with_the_button() {
        let settings: Settings =
            serde_json::from_str(r#"{"stream_quality":"original","download_dir":"/x"}"#).unwrap();
        assert_eq!(settings.skip, crate::chapters::SkipSettings::default());
    }

    #[test]
    fn hdr_video_is_off_unless_turned_on() {
        assert!(!Settings::default().hdr_video);
        let older: Settings = serde_json::from_str(r#"{"stream_quality":"original"}"#).unwrap();
        assert!(
            !older.hdr_video,
            "settings saved before the option had it off"
        );
        let on = Settings {
            hdr_video: true,
            ..Settings::default()
        };
        let json = serde_json::to_string(&on).unwrap();
        assert!(serde_json::from_str::<Settings>(&json).unwrap().hdr_video);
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
            Paths::media_file_in(
                &paths.media_dir(),
                &DownloadKey::new("s/..", "../../etc"),
                "mp4/../x"
            ),
            PathBuf::from("/r/media/s_etc.mp4x")
        );
    }

    #[test]
    fn downloads_in_a_missing_folder_are_kept_until_it_is_back() {
        let (dir, paths, store) = temp();
        let drive = dir.path().join("drive");
        let a = DownloadRecord {
            dir: Some(drive.clone()),
            ..record("s", "a", "Movie", None, 0)
        };
        let b = DownloadRecord {
            dir: Some(drive.clone()),
            ..record("s", "b", "Movie", None, 0)
        };
        put(&paths, &store, &a);
        put(&paths, &store, &b);
        std::fs::remove_file(b.path(&paths)).unwrap();
        assert_eq!(
            store
                .downloads(&paths)
                .unwrap()
                .local_path(&paths, &a.key()),
            Some(drive.join("s_a.mp4"))
        );
        assert!(
            store.downloads(&paths).unwrap().get(&b.key()).is_none(),
            "its file was deleted"
        );

        std::fs::rename(&drive, dir.path().join("unplugged")).unwrap();
        let unplugged = store.downloads(&paths).unwrap();
        let rec = unplugged
            .get(&a.key())
            .expect("kept while the drive is away");
        assert!(rec.unavailable(&paths));
        assert_eq!(
            unplugged.local_path(&paths, &a.key()),
            None,
            "but it can't play"
        );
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
            "s_keep.mp4.part",
            "s_stray.mp4.part",
            "t_keep.mp4.part",
            "s_old.mkv.moving",
            "s_done.mp4",
            "s_keep.mp4",
        ] {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        let keep = PendingDownload {
            server_id: "s".into(),
            item: BaseItem {
                id: "keep".into(),
                ..Default::default()
            },
            quality: crate::jellyfin::Quality::Original,
            dir: d.clone(),
            audio: None,
            language: None,
        };
        let pending = IndexMap::from([(keep.key(), keep)]);
        assert_eq!(remove_stray_partials(std::slice::from_ref(&d), &pending), 3);
        assert!(
            d.join("s_keep.mp4.part").exists(),
            "an unfinished download's part stays"
        );
        assert!(
            !d.join("t_keep.mp4.part").exists(),
            "the same item id on another server isn't it"
        );
        assert!(!d.join("s_stray.mp4.part").exists());
        assert!(!d.join("s_old.mkv.moving").exists());
        assert!(
            d.join("s_done.mp4").exists() && d.join("s_keep.mp4").exists(),
            "finished files stay"
        );
    }
}
