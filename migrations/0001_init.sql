-- The first schema. Migrations are applied in order at startup (see src/store.rs) and tracked
-- with SQLite's `user_version`; never edit one that has shipped, add the next number instead.

-- Every server signed in to here, kept after signing out so its downloads can still say where
-- they came from.
CREATE TABLE servers (
    id TEXT PRIMARY KEY NOT NULL,
    url TEXT NOT NULL,
    name TEXT NOT NULL
) STRICT;

-- A signed-in user on a server: one per server. Signing out deletes the row (and the token in
-- the OS credential store); the server and its downloads stay.
CREATE TABLE accounts (
    server_id TEXT PRIMARY KEY NOT NULL REFERENCES servers (id) ON DELETE CASCADE,
    user_id TEXT NOT NULL,
    user_name TEXT NOT NULL,
    can_download INTEGER NOT NULL DEFAULT 1,
    -- Only set where the platform has no credential store.
    token_fallback TEXT,
    -- Unix seconds, nudged past the latest so two uses in one second still order; the switcher
    -- lists the most recent first.
    last_used_at INTEGER NOT NULL DEFAULT 0
) STRICT;

-- Exactly one row: this install's identity and preferences.
CREATE TABLE app_state (
    id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
    -- Sent to every server as this device's id.
    device_id TEXT NOT NULL,
    -- The account in use; NULL when signed out everywhere.
    active_server TEXT REFERENCES accounts (server_id) ON DELETE SET NULL,
    -- `store::Settings` as JSON: preferences change shape often, and every field has a default.
    settings TEXT NOT NULL DEFAULT '{}'
) STRICT;

-- Finished downloads. An item id is only unique on its server (Jellyfin derives ids from library
-- paths, so two servers can share one), hence the pair as the key.
CREATE TABLE downloads (
    server_id TEXT NOT NULL REFERENCES servers (id),
    item_id TEXT NOT NULL,
    -- The item's metadata (`jellyfin::BaseItem`) as JSON, so it lists and plays offline.
    item TEXT NOT NULL,
    -- The media's file name, in `dir`.
    file TEXT NOT NULL,
    -- The folder it's in; NULL for the default media folder.
    dir TEXT,
    size INTEGER NOT NULL,
    -- The cached poster's file name in the images folder.
    image TEXT,
    quality TEXT NOT NULL,
    -- The audio track chosen for it (a stream index), when one was.
    audio INTEGER,
    -- `subtitles::Track`s saved beside the media, as JSON.
    subtitles TEXT NOT NULL DEFAULT '[]',
    -- `jellyfin::MediaSegment`s (intros, credits), as JSON.
    segments TEXT NOT NULL DEFAULT '[]',
    completed_at INTEGER NOT NULL,
    -- Local playback state, synced with the server (see src/sync.rs).
    position REAL NOT NULL DEFAULT 0,
    played INTEGER NOT NULL DEFAULT 0,
    position_at INTEGER NOT NULL DEFAULT 0,
    pending_sync INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (server_id, item_id)
) STRICT;

-- Downloads started but not finished, picked up again when their server is next in use.
CREATE TABLE pending_downloads (
    server_id TEXT NOT NULL REFERENCES servers (id),
    item_id TEXT NOT NULL,
    item TEXT NOT NULL,
    quality TEXT NOT NULL,
    -- The folder it's going into, which holds its `.part` file.
    dir TEXT NOT NULL,
    audio INTEGER,
    -- The preferred audio language as it started, so a retry keeps the same track.
    language TEXT,
    queued_at INTEGER NOT NULL,
    PRIMARY KEY (server_id, item_id)
) STRICT;
