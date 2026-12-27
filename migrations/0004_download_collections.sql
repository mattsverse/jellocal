-- Jellyfin can list a special under a season other than its metadata parent.
CREATE TABLE download_collections (
    server_id TEXT NOT NULL REFERENCES servers (id),
    collection_id TEXT NOT NULL,
    episodes TEXT NOT NULL,
    PRIMARY KEY (server_id, collection_id)
) STRICT;
