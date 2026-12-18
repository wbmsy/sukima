//! SQLite (WAL) storage, migrations and repositories.
//!
//! Every write to a synced record stamps it with a fresh HLC and this device's id.
//! Deletion sets the tombstone flag; rows are never removed.

mod codec;
mod edit;
mod favorites;
pub use favorites::{MAX_FAVORITES, TaskFavorite};
mod restore;
mod review;
mod schedule;
pub use edit::{EventChange, Moved, NewEvent, When};
mod google;
pub use google::{GoogleLoginInfo, local_keys};
mod migrate;
mod sync;
mod timetable;
pub use sync::{SyncInfo, sync_keys};
pub use timetable::Timetable;

use std::path::Path;

use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use sukima_core::{CoreError, DeviceId, Event, GapLog, Hlc, Meta, Settings, Slot, Task, Tz, Uuid};

use crate::codec::{
    energy_from, energy_to, from_ms, opt_from_ms, parse_hlc, parse_uuid, place_from, place_to,
    priority_from, repeat_from, repeat_to, to_ms,
};

/// Errors from the store.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Core(#[from] CoreError),
    #[error("invalid value in column {column}: {value:?}")]
    InvalidData { column: &'static str, value: String },
    #[error("no {kind} matches {query:?}")]
    NotFound { kind: &'static str, query: String },
    #[error("{query:?} matches more than one {kind}; use a longer id")]
    Ambiguous { kind: &'static str, query: String },
    #[error("database schema version {found} is newer than this build supports ({supported})")]
    SchemaTooNew { found: i64, supported: i64 },
    #[error("invalid setting {key}: {value:?}")]
    InvalidSetting { key: String, value: String },
    /// A change the user asked for that cannot be made; the message is for
    /// the user (Japanese).
    #[error("{0}")]
    Rejected(String),
}

pub type Result<T> = std::result::Result<T, StoreError>;

/// Number of hex digits shown as a short id.
pub const SHORT_ID_LEN: usize = 7;

/// Short id for display: the last hex digits of the UUID, which are random in
/// `UUIDv7` (the leading digits are the timestamp and collide easily).
/// Where the CLI and the app keep the database by default (the OS data
/// folder, e.g. `~/.local/share/sukima/sukima.db`). The folder may not
/// exist yet.
pub fn default_db_path() -> Option<std::path::PathBuf> {
    directories::ProjectDirs::from("", "", "sukima").map(|d| d.data_dir().join("sukima.db"))
}

pub fn short_id(id: Uuid) -> String {
    let hex = id.simple().to_string();
    hex[hex.len() - SHORT_ID_LEN..].to_owned()
}

/// A calendar from the user's Google calendar list, as cached locally.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct GoogleCalendar {
    pub id: String,
    pub name: String,
    /// `owner`, `writer`, `reader` or `freeBusyReader`.
    pub access_role: String,
    pub primary: bool,
    pub color: String,
    pub visible: bool,
}

impl GoogleCalendar {
    /// Whether sukima may write events here (the granted scope covers owned calendars).
    pub fn writable(&self) -> bool {
        self.access_role == "owner"
    }
}

/// Local database.
#[derive(Debug)]
pub struct Store {
    conn: Connection,
    device_id: DeviceId,
}

impl Store {
    /// Opens (creating if needed) the database at `path` and runs migrations.
    pub fn open(path: &Path) -> Result<Self> {
        Self::init(Connection::open(path)?)
    }

    /// Opens a private in-memory database (for tests).
    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self> {
        // journal_mode returns the resulting mode as a row.
        let _mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
        conn.execute_batch(
            "PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;",
        )?;
        migrate::run(&mut conn)?;
        let device_id = load_or_create_device_id(&conn)?;
        Ok(Self { conn, device_id })
    }

    pub fn device_id(&self) -> &DeviceId {
        &self.device_id
    }

    /// Metadata for a new record: a fresh `UUIDv7` id based on `now`.
    ///
    /// `updated_at` is filled in when the record is saved.
    pub fn new_meta(&self, now: DateTime<Utc>) -> Meta {
        let secs = u64::try_from(now.timestamp()).unwrap_or(0);
        let ts = uuid::Timestamp::from_unix(uuid::NoContext, secs, now.timestamp_subsec_nanos());
        Meta::new(Uuid::new_v7(ts), Hlc::default(), self.device_id.clone())
    }

    /// Starts a write: ticks the HLC inside an immediate transaction so concurrent
    /// processes never hand out the same timestamp.
    fn begin_write(&mut self, now: DateTime<Utc>) -> Result<(Transaction<'_>, Hlc)> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: Option<String> = tx
            .query_row("SELECT value FROM local_state WHERE key = 'hlc'", [], |r| {
                r.get(0)
            })
            .optional()?;
        let current = current
            .map(|s| s.parse::<Hlc>())
            .transpose()?
            .unwrap_or_default();
        let next = current.tick(u64::try_from(now.timestamp_millis()).unwrap_or(0))?;
        tx.execute(
            "INSERT INTO local_state (key, value) VALUES ('hlc', ?1)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [next.to_string()],
        )?;
        Ok((tx, next))
    }

    // ---- tasks ----

    /// Inserts or updates a task, stamping its metadata.
    pub fn save_task(&mut self, task: &mut Task, now: DateTime<Utc>) -> Result<()> {
        let device_id = self.device_id.clone();
        let (tx, hlc) = self.begin_write(now)?;
        task.meta.updated_at = hlc;
        task.meta.device_id = device_id;
        upsert_task(&tx, task, true)?;
        tx.commit()?;
        Ok(())
    }

    /// All tasks that are not deleted, oldest first.
    pub fn tasks(&self) -> Result<Vec<Task>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {TASK_COLUMNS} FROM tasks WHERE deleted = 0 ORDER BY id"
        ))?;
        let rows = stmt.query_map([], task_from_row)?;
        rows.map(|r| r?).collect()
    }

    /// Finds a non-deleted task by full id or short id (a unique suffix).
    pub fn find_task(&self, query: &str) -> Result<Task> {
        let id = self.find_id("tasks", "task", query)?;
        let mut stmt = self
            .conn
            .prepare_cached(&format!("SELECT {TASK_COLUMNS} FROM tasks WHERE id = ?1"))?;
        stmt.query_row([id], task_from_row)?
    }

    // ---- events ----

    /// Inserts or updates an event after a local edit, stamping its metadata.
    ///
    /// Marks the event as needing a push to Google when it belongs to a Google
    /// calendar now, or did before (so moves and deletions reach Google too).
    pub fn save_event(&mut self, event: &mut Event, now: DateTime<Utc>) -> Result<()> {
        let device_id = self.device_id.clone();
        let (tx, hlc) = self.begin_write(now)?;
        event.meta.updated_at = hlc;
        event.meta.device_id = device_id;
        tx.execute(
            "INSERT INTO events (id, updated_at, deleted, device_id, calendar, title, start_at,
                                 end_at, all_day, color, notes, google_dirty, sync_dirty)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?5 LIKE 'google:%', 1)
             ON CONFLICT (id) DO UPDATE SET
                updated_at = excluded.updated_at, deleted = excluded.deleted,
                device_id = excluded.device_id, calendar = excluded.calendar,
                title = excluded.title, start_at = excluded.start_at, end_at = excluded.end_at,
                all_day = excluded.all_day, color = excluded.color, notes = excluded.notes,
                google_dirty = (excluded.calendar LIKE 'google:%'
                                OR events.google_event_id IS NOT NULL),
                sync_dirty = 1",
            params![
                event.meta.id.to_string(),
                event.meta.updated_at.to_string(),
                event.meta.deleted,
                event.meta.device_id.as_str(),
                event.calendar.to_string(),
                event.title,
                to_ms(event.start),
                to_ms(event.end),
                event.all_day,
                event.color,
                event.notes,
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Non-deleted events overlapping `[from, to]` (inclusive, so zero-length
    /// events on the edges are included), by start time. Events of hidden
    /// Google calendars are left out.
    pub fn events_between(&self, from: DateTime<Utc>, to: DateTime<Utc>) -> Result<Vec<Event>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {EVENT_COLUMNS} FROM events
             WHERE deleted = 0 AND start_at <= ?2 AND end_at >= ?1 AND {VISIBLE}
             ORDER BY start_at, id"
        ))?;
        let rows = stmt.query_map([to_ms(from), to_ms(to)], event_from_row)?;
        rows.map(|r| r?).collect()
    }

    /// Events that can affect `day`'s timeline and gaps: the day's span
    /// (see [`sukima_core::day_span`]) widened by the buffer on both sides.
    pub fn day_events(&self, day: chrono::NaiveDate, settings: &Settings) -> Result<Vec<Event>> {
        // The span contains the activity window; the buffer reaches past it.
        let span = sukima_core::day_span(day, settings)?;
        let pad = chrono::TimeDelta::minutes(i64::from(settings.buffer_min));
        self.events_between(span.start() - pad, span.end() + pad)
    }

    /// Finds a non-deleted event by full id or short id.
    pub fn find_event(&self, query: &str) -> Result<Event> {
        let id = self.find_id("events", "event", query)?;
        let mut stmt = self
            .conn
            .prepare_cached(&format!("SELECT {EVENT_COLUMNS} FROM events WHERE id = ?1"))?;
        stmt.query_row([id], event_from_row)?
    }

    /// Number of events with local changes not yet sent to Google.
    pub fn pending_google_changes(&self) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT count(*) FROM events WHERE google_dirty = 1",
            [],
            |r| r.get(0),
        )?)
    }

    // ---- Google calendar list ----

    /// Replaces the cached calendar list. Keeps each calendar's visibility;
    /// calendars new to the list are visible.
    pub fn replace_google_calendars(&mut self, calendars: &[GoogleCalendar]) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut upsert = tx.prepare_cached(
                "INSERT INTO google_calendars (id, name, access_role, is_primary, color, visible)
                 VALUES (?1, ?2, ?3, ?4, ?5, 1)
                 ON CONFLICT (id) DO UPDATE SET
                    name = excluded.name, access_role = excluded.access_role,
                    is_primary = excluded.is_primary, color = excluded.color",
            )?;
            for c in calendars {
                upsert.execute(params![c.id, c.name, c.access_role, c.primary, c.color])?;
            }
        }
        let keep: Vec<&str> = calendars.iter().map(|c| c.id.as_str()).collect();
        let existing: Vec<String> = tx
            .prepare("SELECT id FROM google_calendars")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for id in existing.iter().filter(|id| !keep.contains(&id.as_str())) {
            tx.execute("DELETE FROM google_calendars WHERE id = ?1", [id])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Cached Google calendars, primary first, then by name.
    pub fn google_calendars(&self) -> Result<Vec<GoogleCalendar>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, name, access_role, is_primary, color, visible FROM google_calendars
             ORDER BY is_primary DESC, name, id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(GoogleCalendar {
                id: r.get(0)?,
                name: r.get(1)?,
                access_role: r.get(2)?,
                primary: r.get(3)?,
                color: r.get(4)?,
                visible: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Shows or hides a cached Google calendar. Returns false if unknown.
    pub fn set_google_calendar_visible(&mut self, id: &str, visible: bool) -> Result<bool> {
        let n = self.conn.execute(
            "UPDATE google_calendars SET visible = ?2 WHERE id = ?1",
            params![id, visible],
        )?;
        Ok(n > 0)
    }

    // ---- gap logs ----

    /// Inserts or updates a gap log, stamping its metadata.
    pub fn save_gap_log(&mut self, log: &mut GapLog, now: DateTime<Utc>) -> Result<()> {
        let device_id = self.device_id.clone();
        let (tx, hlc) = self.begin_write(now)?;
        log.meta.updated_at = hlc;
        log.meta.device_id = device_id;
        upsert_gap_log(&tx, log, true)?;
        tx.commit()?;
        Ok(())
    }

    /// Non-deleted gap logs of the days `from..=to`, by date.
    pub fn gap_logs_between(&self, from: NaiveDate, to: NaiveDate) -> Result<Vec<GapLog>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {GAP_LOG_COLUMNS} FROM gap_logs
             WHERE deleted = 0 AND date >= ?1 AND date <= ?2
               AND (task_id IS NULL
                    OR task_id NOT IN (SELECT id FROM tasks WHERE deleted = 1))
             ORDER BY date, id"
        ))?;
        let rows = stmt.query_map([from.to_string(), to.to_string()], gap_log_from_row)?;
        rows.map(|r| r?).collect()
    }

    /// Marks the task's gap logs completed (the task was done).
    pub fn complete_gap_logs(&mut self, task_id: Uuid, now: DateTime<Utc>) -> Result<()> {
        let mut open = Vec::new();
        {
            let mut stmt = self.conn.prepare_cached(&format!(
                "SELECT {GAP_LOG_COLUMNS} FROM gap_logs
                 WHERE deleted = 0 AND completed = 0 AND task_id = ?1"
            ))?;
            for log in stmt.query_map([task_id.to_string()], gap_log_from_row)? {
                open.push(log??);
            }
        }
        for mut log in open {
            log.completed = true;
            self.save_gap_log(&mut log, now)?;
        }
        Ok(())
    }

    // ---- settings ----

    /// Loads settings; missing keys keep their defaults. Secrets are never stored
    /// here, so `ical_url` is always `None`.
    pub fn settings(&self) -> Result<Settings> {
        let mut settings = Settings::default();
        let mut stmt = self
            .conn
            .prepare_cached("SELECT key, value FROM settings")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows {
            let (key, value) = row?;
            apply_setting(&mut settings, &key, &value)?;
        }
        Ok(settings)
    }

    /// Validates and stores one setting. Returns the updated settings.
    pub fn set_setting(&mut self, key: &str, value: &str) -> Result<Settings> {
        let mut settings = self.settings()?;
        apply_setting(&mut settings, key, value)?;
        // Stored as read ("930" becomes "09:30").
        let stored = setting_value(&settings, key).unwrap_or_else(|| value.to_owned());
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [key, stored.as_str()],
        )?;
        Ok(settings)
    }

    // ---- per-device values ----

    /// A per-device value (not synced). Keys `device_id` and `hlc` are reserved.
    pub fn local_value(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM local_state WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()?)
    }

    pub fn set_local_value(&mut self, key: &str, value: &str) -> Result<()> {
        debug_assert!(!RESERVED_LOCAL_KEYS.contains(&key));
        self.conn.execute(
            "INSERT INTO local_state (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [key, value],
        )?;
        Ok(())
    }

    pub fn delete_local_value(&mut self, key: &str) -> Result<()> {
        debug_assert!(!RESERVED_LOCAL_KEYS.contains(&key));
        self.conn
            .execute("DELETE FROM local_state WHERE key = ?1", [key])?;
        Ok(())
    }

    /// Resolves a full or short id among non-deleted rows of `table`.
    fn find_id(&self, table: &'static str, kind: &'static str, query: &str) -> Result<String> {
        let not_found = || StoreError::NotFound {
            kind,
            query: query.to_owned(),
        };
        if let Ok(id) = Uuid::parse_str(query) {
            let found: Option<String> = self
                .conn
                .query_row(
                    &format!("SELECT id FROM {table} WHERE id = ?1 AND deleted = 0"),
                    [id.to_string()],
                    |r| r.get(0),
                )
                .optional()?;
            return found.ok_or_else(not_found);
        }
        let suffix = query.to_ascii_lowercase();
        if suffix.len() < 4 || !suffix.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(not_found());
        }
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT id FROM {table}
             WHERE deleted = 0 AND replace(id, '-', '') LIKE '%' || ?1
             LIMIT 2"
        ))?;
        let ids: Vec<String> = stmt
            .query_map([suffix], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        match ids.as_slice() {
            [id] => Ok(id.clone()),
            [] => Err(not_found()),
            _ => Err(StoreError::Ambiguous {
                kind,
                query: query.to_owned(),
            }),
        }
    }
}

/// Writes a task row as given (metadata included). `sync_dirty` marks it for
/// the next push to the sync server.
fn upsert_task(conn: &Connection, task: &Task, sync_dirty: bool) -> rusqlite::Result<usize> {
    conn.execute(
        "INSERT INTO tasks (id, updated_at, deleted, device_id, title, estimate_min, place,
                            energy, priority, notes, done_at, repeat, scheduled_start,
                            scheduled_end, sync_dirty)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
         ON CONFLICT (id) DO UPDATE SET
            updated_at = excluded.updated_at, deleted = excluded.deleted,
            device_id = excluded.device_id, title = excluded.title,
            estimate_min = excluded.estimate_min, place = excluded.place,
            energy = excluded.energy, priority = excluded.priority, notes = excluded.notes,
            done_at = excluded.done_at, repeat = excluded.repeat,
            scheduled_start = excluded.scheduled_start, scheduled_end = excluded.scheduled_end,
            sync_dirty = excluded.sync_dirty",
        params![
            task.meta.id.to_string(),
            task.meta.updated_at.to_string(),
            task.meta.deleted,
            task.meta.device_id.as_str(),
            task.title,
            task.estimate_min,
            place_to(task.place),
            energy_to(task.energy),
            task.priority.level(),
            task.notes,
            task.done_at.map(to_ms),
            repeat_to(task.repeat),
            task.scheduled.map(|s| to_ms(s.start)),
            task.scheduled.map(|s| to_ms(s.end)),
            sync_dirty,
        ],
    )
}

/// Writes a gap log row as given (metadata included).
fn upsert_gap_log(conn: &Connection, log: &GapLog, sync_dirty: bool) -> rusqlite::Result<usize> {
    conn.execute(
        "INSERT INTO gap_logs (id, updated_at, deleted, device_id, date, gap_start, gap_min,
                               task_id, used_min, completed, sync_dirty)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT (id) DO UPDATE SET
            updated_at = excluded.updated_at, deleted = excluded.deleted,
            device_id = excluded.device_id, date = excluded.date,
            gap_start = excluded.gap_start, gap_min = excluded.gap_min,
            task_id = excluded.task_id, used_min = excluded.used_min,
            completed = excluded.completed,
            sync_dirty = excluded.sync_dirty",
        params![
            log.meta.id.to_string(),
            log.meta.updated_at.to_string(),
            log.meta.deleted,
            log.meta.device_id.as_str(),
            log.date.to_string(),
            to_ms(log.gap_start),
            log.gap_min,
            log.task_id.map(|id| id.to_string()),
            log.used_min,
            log.completed,
            sync_dirty,
        ],
    )
}

const RESERVED_LOCAL_KEYS: &[&str] = &["device_id", "hlc"];

/// Setting keys accepted by [`Store::set_setting`].
pub const SETTING_KEYS: &[&str] = &[
    "tz",
    "activity_start",
    "activity_end",
    "min_gap_min",
    "buffer_min",
    "ignore_all_day",
    "default_calendar",
];

fn apply_setting(settings: &mut Settings, key: &str, value: &str) -> Result<()> {
    let invalid = || StoreError::InvalidSetting {
        key: key.to_owned(),
        value: value.to_owned(),
    };
    let time = || sukima_core::parse_hm(value).ok_or_else(invalid);
    let minutes = || {
        value
            .parse::<u32>()
            .ok()
            .filter(|m| *m <= 24 * 60)
            .ok_or_else(invalid)
    };
    match key {
        "tz" => settings.tz = value.parse::<Tz>().map_err(|_| invalid())?,
        "activity_start" => settings.activity_start = time()?,
        "activity_end" => settings.activity_end = time()?,
        "min_gap_min" => settings.min_gap_min = minutes()?,
        "buffer_min" => settings.buffer_min = minutes()?,
        "ignore_all_day" => settings.ignore_all_day = value.parse().map_err(|_| invalid())?,
        "default_calendar" => {
            settings.default_calendar = match value {
                "" | "google" => None,
                _ => Some(value.parse().map_err(|_| invalid())?),
            }
        }
        _ => return Err(invalid()),
    }
    Ok(())
}

/// Formats a setting the way [`Store::set_setting`] accepts it.
pub fn setting_value(settings: &Settings, key: &str) -> Option<String> {
    Some(match key {
        "tz" => settings.tz.name().to_owned(),
        "activity_start" => settings.activity_start.format("%H:%M").to_string(),
        "activity_end" => settings.activity_end.format("%H:%M").to_string(),
        "min_gap_min" => settings.min_gap_min.to_string(),
        "buffer_min" => settings.buffer_min.to_string(),
        "ignore_all_day" => settings.ignore_all_day.to_string(),
        "default_calendar" => settings
            .default_calendar
            .as_ref()
            .map_or_else(|| "google".to_owned(), ToString::to_string),
        _ => return None,
    })
}

fn load_or_create_device_id(conn: &Connection) -> Result<DeviceId> {
    let existing: Option<String> = conn
        .query_row(
            "SELECT value FROM local_state WHERE key = 'device_id'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = existing {
        return Ok(DeviceId::new(id));
    }
    let id = Uuid::new_v4().to_string();
    conn.execute(
        "INSERT INTO local_state (key, value) VALUES ('device_id', ?1)",
        [&id],
    )?;
    Ok(DeviceId::new(id))
}

const TASK_COLUMNS: &str = "id, updated_at, deleted, device_id, title, estimate_min, place, \
                            energy, priority, notes, done_at, repeat, scheduled_start, scheduled_end";
const EVENT_COLUMNS: &str = "id, updated_at, deleted, device_id, calendar, title, start_at, end_at, \
                             all_day, color, notes";
const GAP_LOG_COLUMNS: &str = "id, updated_at, deleted, device_id, date, gap_start, gap_min, task_id, \
                               used_min, completed";

/// SQL condition: the event is in sukima or in a visible Google calendar.
const VISIBLE: &str = "(calendar = 'sukima' OR substr(calendar, 8) IN \
                       (SELECT id FROM google_calendars WHERE visible = 1))";

/// Reads the four meta columns at the start of a row.
fn meta_from_row(row: &Row<'_>) -> rusqlite::Result<Result<Meta>> {
    let id: String = row.get(0)?;
    let updated_at: String = row.get(1)?;
    let deleted: bool = row.get(2)?;
    let device_id: String = row.get(3)?;
    Ok((|| {
        let mut meta = Meta::new(
            parse_uuid("id", &id)?,
            parse_hlc(&updated_at)?,
            DeviceId::new(device_id),
        );
        meta.deleted = deleted;
        Ok(meta)
    })())
}

fn task_from_row(row: &Row<'_>) -> rusqlite::Result<Result<Task>> {
    let meta = meta_from_row(row)?;
    let place: String = row.get(6)?;
    let energy: String = row.get(7)?;
    let priority: u8 = row.get(8)?;
    let done_at: Option<i64> = row.get(10)?;
    let repeat: String = row.get(11)?;
    let title: String = row.get(4)?;
    let estimate_min: u32 = row.get(5)?;
    let notes: String = row.get(9)?;
    let scheduled_start: Option<i64> = row.get(12)?;
    let scheduled_end: Option<i64> = row.get(13)?;
    Ok((|| {
        Ok(Task {
            meta: meta?,
            title,
            estimate_min,
            place: place_from(&place)?,
            energy: energy_from(&energy)?,
            priority: priority_from(priority)?,
            notes,
            done_at: opt_from_ms(done_at),
            repeat: repeat_from(&repeat)?,
            scheduled: scheduled_start.zip(scheduled_end).map(|(start, end)| Slot {
                start: from_ms(start),
                end: from_ms(end),
            }),
        })
    })())
}

fn event_from_row(row: &Row<'_>) -> rusqlite::Result<Result<Event>> {
    let meta = meta_from_row(row)?;
    let calendar: String = row.get(4)?;
    let title: String = row.get(5)?;
    let start: i64 = row.get(6)?;
    let end: i64 = row.get(7)?;
    let all_day: bool = row.get(8)?;
    let color: String = row.get(9)?;
    let notes: String = row.get(10)?;
    Ok((|| {
        Ok(Event {
            meta: meta?,
            calendar: calendar.parse().map_err(|_| StoreError::InvalidData {
                column: "calendar",
                value: calendar.clone(),
            })?,
            title,
            start: from_ms(start),
            end: from_ms(end),
            all_day,
            color,
            notes,
        })
    })())
}

fn gap_log_from_row(row: &Row<'_>) -> rusqlite::Result<Result<GapLog>> {
    let meta = meta_from_row(row)?;
    let date: String = row.get(4)?;
    let gap_start: i64 = row.get(5)?;
    let gap_min: u32 = row.get(6)?;
    let task_id: Option<String> = row.get(7)?;
    let used_min: u32 = row.get(8)?;
    let completed: bool = row.get(9)?;
    Ok((|| {
        Ok(GapLog {
            meta: meta?,
            date: date.parse().map_err(|_| StoreError::InvalidData {
                column: "date",
                value: date.clone(),
            })?,
            gap_start: from_ms(gap_start),
            gap_min,
            task_id: task_id.map(|id| parse_uuid("task_id", &id)).transpose()?,
            used_min,
            completed,
        })
    })())
}

#[cfg(test)]
mod tests;
