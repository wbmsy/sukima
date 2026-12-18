//! State of the end-to-end encrypted sync: which records changed since they
//! were sent, applying records from the server, and the server cursor.

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use sukima_core::{CalendarRef, CoreError, DeviceId, Event, Hlc, Meta, SyncRecord};

use crate::codec::{parse_hlc, to_ms};
use crate::{
    EVENT_COLUMNS, GAP_LOG_COLUMNS, Result, Store, TASK_COLUMNS, event_from_row, gap_log_from_row,
    task_from_row, upsert_gap_log, upsert_task,
};

/// Per-device keys in `local_state` for the sync (the token and the key are
/// secrets and live in the secret store instead).
pub mod sync_keys {
    /// Base URL of the sync server.
    pub const URL: &str = "sync_url";
    /// Server sequence number received up to.
    pub const CURSOR: &str = "sync_cursor";
    pub const LAST_SYNC: &str = "sync_last";
}

/// Sync status of this device, for the settings screen and `sukima sync status`.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct SyncInfo {
    pub url: Option<String>,
    pub last_sync: Option<DateTime<Utc>>,
    /// Records changed locally and not sent yet.
    pub pending: i64,
}

/// SQL condition for events that go to the sync server: sukima events, and
/// events the server knows as sukima events (they go out as tombstones).
const EVENT_OUTGOING: &str = "sync_dirty = 1 AND (calendar = 'sukima' OR sync_known = 1)";

impl Store {
    pub fn sync_info(&self) -> Result<SyncInfo> {
        let pending: i64 = self.conn.query_row(
            &format!(
                "SELECT (SELECT count(*) FROM tasks WHERE sync_dirty = 1)
                      + (SELECT count(*) FROM gap_logs WHERE sync_dirty = 1)
                      + (SELECT count(*) FROM events WHERE {EVENT_OUTGOING})"
            ),
            [],
            |r| r.get(0),
        )?;
        Ok(SyncInfo {
            url: self.local_value(sync_keys::URL)?,
            last_sync: self
                .local_value(sync_keys::LAST_SYNC)?
                .and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
                .map(|t| t.to_utc()),
            pending,
        })
    }

    /// Connects this device to a sync server: stores the URL and starts over
    /// (everything is sent again, everything is received again).
    pub fn start_sync(&mut self, url: &str) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute_batch(
            "UPDATE tasks SET sync_dirty = 1;
             UPDATE gap_logs SET sync_dirty = 1;
             UPDATE events SET sync_known = 0, sync_dirty = (calendar = 'sukima');",
        )?;
        tx.execute(
            "INSERT INTO local_state (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [sync_keys::URL, url],
        )?;
        tx.execute(
            "DELETE FROM local_state WHERE key IN (?1, ?2)",
            [sync_keys::CURSOR, sync_keys::LAST_SYNC],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Disconnects this device from the sync server (the data stays).
    pub fn stop_sync(&mut self) -> Result<()> {
        for key in [sync_keys::URL, sync_keys::CURSOR, sync_keys::LAST_SYNC] {
            self.delete_local_value(key)?;
        }
        Ok(())
    }

    pub fn record_sync(&mut self, now: DateTime<Utc>) -> Result<()> {
        self.set_local_value(sync_keys::LAST_SYNC, &now.to_rfc3339())
    }

    fn outbox(&self, limit: usize) -> Result<Vec<SyncRecord>> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut out = Vec::new();
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {TASK_COLUMNS} FROM tasks WHERE sync_dirty = 1 ORDER BY id LIMIT ?1"
        ))?;
        for t in stmt.query_map([limit], task_from_row)? {
            out.push(SyncRecord::Task(t??));
        }
        let left = limit - i64::try_from(out.len()).unwrap_or(0);
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {EVENT_COLUMNS} FROM events WHERE {EVENT_OUTGOING} ORDER BY id LIMIT ?1"
        ))?;
        for e in stmt.query_map([left], event_from_row)? {
            out.push(outgoing_event(e??));
        }
        let left = limit - i64::try_from(out.len()).unwrap_or(0);
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {GAP_LOG_COLUMNS} FROM gap_logs WHERE sync_dirty = 1 ORDER BY id LIMIT ?1"
        ))?;
        for g in stmt.query_map([left], gap_log_from_row)? {
            out.push(SyncRecord::GapLog(g??));
        }
        Ok(out)
    }

    fn mark_records_sent(&mut self, sent: &[SyncRecord]) -> Result<()> {
        let tx = self.conn.transaction()?;
        for record in sent {
            let meta = record.meta();
            let (id, updated_at) = (meta.id.to_string(), meta.updated_at.to_string());
            match record {
                SyncRecord::Task(_) => tx.execute(
                    "UPDATE tasks SET sync_dirty = 0 WHERE id = ?1 AND updated_at = ?2",
                    [&id, &updated_at],
                )?,
                SyncRecord::GapLog(_) => tx.execute(
                    "UPDATE gap_logs SET sync_dirty = 0 WHERE id = ?1 AND updated_at = ?2",
                    [&id, &updated_at],
                )?,
                // The server now knows a sukima event; a tombstone for a
                // Google event ends that.
                SyncRecord::Event(_) => tx.execute(
                    "UPDATE events SET sync_known = (calendar = 'sukima'),
                            sync_dirty = CASE WHEN updated_at = ?2 THEN 0 ELSE sync_dirty END
                     WHERE id = ?1",
                    [&id, &updated_at],
                )?,
            };
        }
        tx.commit()?;
        Ok(())
    }

    fn apply_records(
        &mut self,
        records: &[SyncRecord],
        cursor: u64,
        now: DateTime<Utc>,
    ) -> Result<usize> {
        let now_ms = u64::try_from(now.timestamp_millis()).unwrap_or(0);
        let tx = self.conn.transaction()?;
        let mut clock = read_hlc(&tx)?;
        let mut applied = 0;
        for record in records {
            clock = match clock.receive(record.meta().updated_at, now_ms) {
                Ok(c) => c,
                // Written on a device whose clock is far ahead: keep the record
                // (so the sync never gets stuck) but do not follow that clock.
                Err(CoreError::ClockDrift { .. }) => clock.tick(now_ms)?,
                Err(e) => return Err(e.into()),
            };
            if apply_one(&tx, record)? {
                applied += 1;
            }
        }
        tx.execute(
            "INSERT INTO local_state (key, value) VALUES ('hlc', ?1)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [clock.to_string()],
        )?;
        tx.execute(
            "INSERT INTO local_state (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [sync_keys::CURSOR, &cursor.to_string()],
        )?;
        tx.commit()?;
        Ok(applied)
    }
}

/// What goes out for an event: itself, or for an event now in a Google
/// calendar, a tombstone without its contents.
fn outgoing_event(mut event: Event) -> SyncRecord {
    if event.calendar.is_google() {
        event.meta.deleted = true;
        event.calendar = CalendarRef::Sukima;
        event.title.clear();
        event.notes.clear();
        event.color.clear();
    }
    SyncRecord::Event(event)
}

fn read_hlc(conn: &Connection) -> Result<Hlc> {
    let value: Option<String> = conn
        .query_row("SELECT value FROM local_state WHERE key = 'hlc'", [], |r| {
            r.get(0)
        })
        .optional()?;
    Ok(value.map(|s| s.parse()).transpose()?.unwrap_or_default())
}

/// The stored version's `updated_at` and `device_id`, if the row exists.
fn local_version(conn: &Connection, table: &str, id: &str) -> Result<Option<(Hlc, DeviceId)>> {
    let row: Option<(String, String)> = conn
        .query_row(
            &format!("SELECT updated_at, device_id FROM {table} WHERE id = ?1"),
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    row.map(|(hlc, device)| Ok((parse_hlc(&hlc)?, DeviceId::new(device))))
        .transpose()
}

/// Whether `incoming` wins over the stored version (last writer wins).
fn wins(conn: &Connection, table: &str, incoming: &Meta) -> Result<bool> {
    let local = local_version(conn, table, &incoming.id.to_string())?;
    Ok(local.is_none_or(|(updated_at, device_id)| {
        let mut stored = incoming.clone();
        stored.updated_at = updated_at;
        stored.device_id = device_id;
        incoming.supersedes(&stored)
    }))
}

/// Applies one received record. Returns whether it changed anything.
fn apply_one(conn: &Connection, record: &SyncRecord) -> Result<bool> {
    match record {
        SyncRecord::Task(task) => {
            if !wins(conn, "tasks", &task.meta)? {
                return Ok(false);
            }
            upsert_task(conn, task, false)?;
        }
        SyncRecord::GapLog(log) => {
            if !wins(conn, "gap_logs", &log.meta)? {
                return Ok(false);
            }
            upsert_gap_log(conn, log, false)?;
        }
        SyncRecord::Event(event) => return apply_event(conn, event),
    }
    Ok(true)
}

fn apply_event(conn: &Connection, event: &Event) -> Result<bool> {
    // Only sukima events travel this way; anything else is ignored.
    if event.calendar.is_google() && !event.meta.deleted {
        return Ok(false);
    }
    if !wins(conn, "events", &event.meta)? {
        return Ok(false);
    }
    let on_google: Option<bool> = conn
        .query_row(
            "SELECT calendar LIKE 'google:%' OR google_event_id IS NOT NULL
             FROM events WHERE id = ?1",
            [event.meta.id.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    if on_google == Some(true) && event.meta.deleted {
        // This device has it in Google now; Google decides about deleting it.
        return Ok(false);
    }
    // Moved back to sukima elsewhere: forget the Google link, so the deletion
    // on Google (done by the device that moved it) does not delete it here.
    conn.execute(
        "INSERT INTO events (id, updated_at, deleted, device_id, calendar, title, start_at,
                             end_at, all_day, color, notes, sync_dirty, sync_known)
         VALUES (?1, ?2, ?3, ?4, 'sukima', ?5, ?6, ?7, ?8, ?9, ?10, 0, 1)
         ON CONFLICT (id) DO UPDATE SET
            updated_at = excluded.updated_at, deleted = excluded.deleted,
            device_id = excluded.device_id, calendar = 'sukima', title = excluded.title,
            start_at = excluded.start_at, end_at = excluded.end_at,
            all_day = excluded.all_day, color = excluded.color, notes = excluded.notes,
            google_calendar_id = NULL, google_event_id = NULL, google_etag = NULL,
            google_recurring_id = NULL, google_dirty = 0, sync_dirty = 0, sync_known = 1",
        params![
            event.meta.id.to_string(),
            event.meta.updated_at.to_string(),
            event.meta.deleted,
            event.meta.device_id.as_str(),
            event.title,
            to_ms(event.start),
            to_ms(event.end),
            event.all_day,
            event.color,
            event.notes,
        ],
    )?;
    Ok(true)
}

impl sukima_core::SyncLocal for Store {
    type Error = crate::StoreError;

    fn sync_outbox(&self, limit: usize) -> Result<Vec<SyncRecord>> {
        self.outbox(limit)
    }

    fn mark_sent(&mut self, sent: &[SyncRecord]) -> Result<()> {
        self.mark_records_sent(sent)
    }

    fn apply_received(
        &mut self,
        records: &[SyncRecord],
        cursor: u64,
        now: DateTime<Utc>,
    ) -> Result<usize> {
        self.apply_records(records, cursor, now)
    }

    fn sync_cursor(&self) -> Result<u64> {
        Ok(self
            .local_value(sync_keys::CURSOR)?
            .and_then(|s| s.parse().ok())
            .unwrap_or(0))
    }
}
