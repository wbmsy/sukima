-- Times are Unix milliseconds (UTC). Ids are hyphenated UUIDv7 strings.
-- Synced tables carry id, updated_at (HLC string), deleted, device_id, and
-- sync_dirty (per device, never synced itself).

CREATE TABLE tasks (
    id              TEXT PRIMARY KEY,
    updated_at      TEXT NOT NULL,
    deleted         INTEGER NOT NULL DEFAULT 0,
    device_id       TEXT NOT NULL,
    title           TEXT NOT NULL,
    estimate_min    INTEGER NOT NULL,
    place           TEXT NOT NULL,
    energy          TEXT NOT NULL,
    priority        INTEGER NOT NULL,
    notes           TEXT NOT NULL DEFAULT '',
    done_at         INTEGER,
    repeat          TEXT NOT NULL,
    sync_dirty      INTEGER NOT NULL DEFAULT 0,
    scheduled_start INTEGER,
    scheduled_end   INTEGER
) STRICT;
CREATE INDEX idx_tasks_sync ON tasks(sync_dirty) WHERE sync_dirty = 1;

-- Each event belongs to a calendar: 'sukima' or 'google:<calendar id>'.
CREATE TABLE events (
    id                  TEXT PRIMARY KEY,
    updated_at          TEXT NOT NULL,
    deleted             INTEGER NOT NULL DEFAULT 0,
    device_id           TEXT NOT NULL,
    calendar            TEXT NOT NULL,
    title               TEXT NOT NULL,
    start_at            INTEGER NOT NULL,
    end_at              INTEGER NOT NULL,
    all_day             INTEGER NOT NULL DEFAULT 0,
    color               TEXT NOT NULL DEFAULT '',
    notes               TEXT NOT NULL DEFAULT '',
    -- Google sync state (per device, never synced through the E2E sync server).
    google_calendar_id  TEXT,
    google_event_id     TEXT,
    google_etag         TEXT,
    google_dirty        INTEGER NOT NULL DEFAULT 0,
    google_recurring_id TEXT,
    sync_dirty          INTEGER NOT NULL DEFAULT 0,
    -- 1 when the sync server holds this event as a sukima event, so moving it
    -- to a Google calendar sends a tombstone to other devices.
    sync_known          INTEGER NOT NULL DEFAULT 0,
    google_event_type   TEXT
) STRICT;
CREATE INDEX idx_events_start ON events(start_at);
CREATE UNIQUE INDEX idx_events_google ON events(google_calendar_id, google_event_id)
    WHERE google_event_id IS NOT NULL;
CREATE INDEX idx_events_dirty ON events(google_dirty) WHERE google_dirty = 1;
CREATE INDEX idx_events_sync ON events(sync_dirty) WHERE sync_dirty = 1;

CREATE TABLE gap_logs (
    id         TEXT PRIMARY KEY,
    updated_at TEXT NOT NULL,
    deleted    INTEGER NOT NULL DEFAULT 0,
    device_id  TEXT NOT NULL,
    date       TEXT NOT NULL,
    gap_start  INTEGER NOT NULL,
    gap_min    INTEGER NOT NULL,
    task_id    TEXT,
    used_min   INTEGER NOT NULL,
    completed  INTEGER NOT NULL,
    sync_dirty INTEGER NOT NULL DEFAULT 0,
    event_id   TEXT
) STRICT;
CREATE INDEX idx_gap_logs_date ON gap_logs(date);
CREATE INDEX idx_gap_logs_sync ON gap_logs(sync_dirty) WHERE sync_dirty = 1;

-- Cached list of the user's Google calendars and visibility settings.
CREATE TABLE google_calendars (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    access_role TEXT NOT NULL,
    is_primary  INTEGER NOT NULL DEFAULT 0,
    color       TEXT NOT NULL DEFAULT '',
    visible     INTEGER NOT NULL DEFAULT 1,
    sync_token  TEXT
) STRICT;

-- User settings (key/value). Secrets are stored in the OS secret store, not here.
CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT;

-- Per-device state: device_id, HLC, sync cursor, UI theme, etc.
CREATE TABLE local_state (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT;

-- Quick-add task presets ("よく使う"). Per device and never synced.
CREATE TABLE task_favorites (
    title        TEXT PRIMARY KEY NOT NULL,
    position     INTEGER NOT NULL,
    estimate_min INTEGER NOT NULL,
    place        TEXT NOT NULL,
    energy       TEXT NOT NULL,
    priority     INTEGER NOT NULL
) STRICT;
