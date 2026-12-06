-- How each library is sorted and filtered (`jellyfin::browse::View` as JSON), remembered per
-- server: a library id is only unique on its server.
CREATE TABLE library_views (
    server_id TEXT NOT NULL REFERENCES servers (id) ON DELETE CASCADE,
    library_id TEXT NOT NULL,
    view TEXT NOT NULL,
    PRIMARY KEY (server_id, library_id)
) STRICT;
