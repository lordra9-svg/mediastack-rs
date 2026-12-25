CREATE TABLE IF NOT EXISTS media_requests (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    version INTEGER NOT NULL DEFAULT 1,
    kind TEXT NOT NULL CHECK (kind IN ('radarr', 'sonarr', 'lidarr', 'readarr')),
    title TEXT NOT NULL,
    year INTEGER,
    service_id INTEGER REFERENCES services(id) ON DELETE SET NULL,
    remote_id INTEGER,
    status TEXT NOT NULL DEFAULT 'wanted' CHECK (status IN ('wanted', 'requested', 'available')),
    note TEXT,
    added TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS media_requests_unique_item
    ON media_requests(kind, lower(title), coalesce(year, 0));

CREATE INDEX IF NOT EXISTS media_requests_service_id ON media_requests(service_id);
