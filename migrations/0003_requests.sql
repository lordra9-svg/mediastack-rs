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

CREATE TABLE IF NOT EXISTS media_request_meta (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    history_id TEXT NOT NULL
);

INSERT INTO media_request_meta (singleton, history_id)
VALUES (1, lower(hex(randomblob(16))));

CREATE UNIQUE INDEX IF NOT EXISTS media_requests_unique_item
    ON media_requests(kind, lower(title), coalesce(year, 0));

CREATE INDEX IF NOT EXISTS media_requests_service_id ON media_requests(service_id);

CREATE TRIGGER IF NOT EXISTS services_unlink_requests_before_delete
BEFORE DELETE ON services
BEGIN
    UPDATE media_requests
    SET service_id = NULL,
        version = version + 1,
        updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE service_id = OLD.id;
END;

CREATE TRIGGER IF NOT EXISTS services_kind_change_guard
BEFORE UPDATE OF kind ON services
WHEN NEW.kind != OLD.kind AND EXISTS (
    SELECT 1 FROM media_requests
    WHERE service_id = OLD.id AND kind != NEW.kind
)
BEGIN
    SELECT RAISE(ABORT, 'media_service_kind_in_use');
END;

CREATE TRIGGER IF NOT EXISTS media_requests_service_kind_guard_insert
BEFORE INSERT ON media_requests
WHEN NEW.service_id IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM services WHERE id = NEW.service_id AND kind = NEW.kind
)
BEGIN
    SELECT RAISE(ABORT, 'media_request_service_kind_mismatch');
END;

CREATE TRIGGER IF NOT EXISTS media_requests_service_kind_guard_update
BEFORE UPDATE OF service_id, kind ON media_requests
WHEN NEW.service_id IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM services WHERE id = NEW.service_id AND kind = NEW.kind
)
BEGIN
    SELECT RAISE(ABORT, 'media_request_service_kind_mismatch');
END;
