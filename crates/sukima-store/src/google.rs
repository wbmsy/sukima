//! Google sync state of events: links to Google events, the dirty flag and
//! per-calendar sync tokens. All of it is local to this device.

use std::collections::HashSet;

use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, Row, params};
use sukima_core::{CachedEvent, Event, GoogleLink, Hlc, Uuid};

use crate::codec::to_ms;
use crate::{EVENT_COLUMNS, Result, Store, event_from_row};

const CACHED_COLUMNS: &str = "google_calendar_id, google_event_id, google_etag, \
                              google_recurring_id, google_dirty, google_event_type";

fn cached_from_row(row: &Row<'_>) -> rusqlite::Result<Result<CachedEvent>> {
    let event = event_from_row(row)?;
    let calendar_id: Option<String> = row.get(11)?;
    let event_id: Option<String> = row.get(12)?;
    let etag: Option<String> = row.get(13)?;
    let recurring_event_id: Option<String> = row.get(14)?;
    let dirty: bool = row.get(15)?;
    let event_type: Option<String> = row.get(16)?;
    Ok(event.map(|event| CachedEvent {
        event,
        link: calendar_id
            .zip(event_id)
            .map(|(calendar_id, event_id)| GoogleLink {
                calendar_id,
                event_id,
                etag,
                recurring_event_id,
                event_type,
            }),
        dirty,
    }))
}

impl Store {
    /// Visible Google calendars and their sync tokens: the calendars to pull.
    pub fn google_pull_targets(&self) -> Result<Vec<(String, Option<String>)>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, sync_token FROM google_calendars WHERE visible = 1
             ORDER BY is_primary DESC, id",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_google_sync_token(&mut self, calendar_id: &str, token: Option<&str>) -> Result<()> {
        self.conn.execute(
            "UPDATE google_calendars SET sync_token = ?2 WHERE id = ?1",
            params![calendar_id, token],
        )?;
        Ok(())
    }

    /// Events with changes not yet sent to Google (deleted ones included).
    pub fn google_dirty_events(&self) -> Result<Vec<CachedEvent>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {EVENT_COLUMNS}, {CACHED_COLUMNS} FROM events
             WHERE google_dirty = 1 ORDER BY id"
        ))?;
        let rows = stmt.query_map([], cached_from_row)?;
        rows.map(|r| r?).collect()
    }

    /// The local event linked to a Google event.
    pub fn google_linked(&self, calendar_id: &str, event_id: &str) -> Result<Option<CachedEvent>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {EVENT_COLUMNS}, {CACHED_COLUMNS} FROM events
             WHERE google_calendar_id = ?1 AND google_event_id = ?2"
        ))?;
        stmt.query_row([calendar_id, event_id], cached_from_row)
            .optional()?
            .transpose()
    }

    /// An event with its sync state, by local id.
    pub fn cached_event(&self, id: Uuid) -> Result<Option<CachedEvent>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {EVENT_COLUMNS}, {CACHED_COLUMNS} FROM events WHERE id = ?1"
        ))?;
        stmt.query_row([id.to_string()], cached_from_row)
            .optional()?
            .transpose()
    }

    /// Records where the event now is on Google (`None`: nowhere) without
    /// touching the dirty flag. Used between the steps of a move.
    pub fn set_google_link(&mut self, id: Uuid, link: Option<&GoogleLink>) -> Result<()> {
        self.conn.execute(
            "UPDATE events SET google_calendar_id = ?2, google_event_id = ?3, google_etag = ?4,
                    google_recurring_id = ?5, google_event_type = ?6 WHERE id = ?1",
            params![
                id.to_string(),
                link.map(|l| &l.calendar_id),
                link.map(|l| &l.event_id),
                link.and_then(|l| l.etag.as_ref()),
                link.and_then(|l| l.recurring_event_id.as_ref()),
                link.and_then(|l| l.event_type.as_ref()),
            ],
        )?;
        Ok(())
    }

    /// After a successful push: stores the link and clears the dirty flag,
    /// unless the event was changed again meanwhile (`updated_at` differs).
    /// Returns whether the flag was cleared.
    pub fn mark_google_pushed(
        &mut self,
        id: Uuid,
        updated_at: Hlc,
        link: Option<&GoogleLink>,
    ) -> Result<bool> {
        self.set_google_link(id, link)?;
        let n = self.conn.execute(
            "UPDATE events SET google_dirty = 0 WHERE id = ?1 AND updated_at = ?2",
            params![id.to_string(), updated_at.to_string()],
        )?;
        Ok(n > 0)
    }

    /// Stores an event as it is on Google: creates or overwrites it, records
    /// the link and clears the dirty flag.
    pub fn put_google_event(
        &mut self,
        event: &mut Event,
        link: &GoogleLink,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let device_id = self.device_id.clone();
        let (tx, hlc) = self.begin_write(now)?;
        event.meta.updated_at = hlc;
        event.meta.device_id = device_id;
        tx.execute(
            "INSERT INTO events (id, updated_at, deleted, device_id, calendar, title, start_at,
                                 end_at, all_day, color, notes, google_calendar_id,
                                 google_event_id, google_etag, google_recurring_id, google_dirty,
                                 google_event_type)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, 0, ?16)
             ON CONFLICT (id) DO UPDATE SET
                updated_at = excluded.updated_at, deleted = excluded.deleted,
                device_id = excluded.device_id, calendar = excluded.calendar,
                title = excluded.title, start_at = excluded.start_at, end_at = excluded.end_at,
                all_day = excluded.all_day, color = excluded.color, notes = excluded.notes,
                google_calendar_id = excluded.google_calendar_id,
                google_event_id = excluded.google_event_id,
                google_etag = excluded.google_etag,
                google_recurring_id = excluded.google_recurring_id,
                google_dirty = 0, google_event_type = excluded.google_event_type",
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
                link.calendar_id,
                link.event_id,
                link.etag,
                link.recurring_event_id,
                link.event_type,
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The event was deleted on Google: deletes it locally (tombstone) and
    /// forgets the link.
    pub fn remove_google_event(&mut self, id: Uuid, now: DateTime<Utc>) -> Result<()> {
        let device_id = self.device_id.clone();
        let (tx, hlc) = self.begin_write(now)?;
        tx.execute(
            "UPDATE events SET deleted = 1, updated_at = ?2, device_id = ?3,
                    google_calendar_id = NULL, google_event_id = NULL, google_etag = NULL,
                    google_recurring_id = NULL, google_dirty = 0, google_event_type = NULL
             WHERE id = ?1",
            params![id.to_string(), hlc.to_string(), device_id.as_str()],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// After a full listing of a calendar: deletes the cached events of that
    /// calendar that Google no longer has. Events with unsent changes are kept.
    /// Returns how many were deleted.
    pub fn retain_google_events(
        &mut self,
        calendar_id: &str,
        seen: &HashSet<String>,
        now: DateTime<Utc>,
    ) -> Result<usize> {
        let stale: Vec<Uuid> = {
            let mut stmt = self.conn.prepare_cached(
                "SELECT id, google_event_id FROM events
                 WHERE google_calendar_id = ?1 AND google_dirty = 0 AND deleted = 0",
            )?;
            let rows = stmt.query_map([calendar_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            let mut stale = Vec::new();
            for row in rows {
                let (id, event_id) = row?;
                if !seen.contains(&event_id) {
                    stale.push(crate::codec::parse_uuid("id", &id)?);
                }
            }
            stale
        };
        for id in &stale {
            self.remove_google_event(*id, now)?;
        }
        Ok(stale.len())
    }

    /// The Google link of an event, if it is on Google.
    pub fn google_link(&self, id: Uuid) -> Result<Option<GoogleLink>> {
        Ok(self.cached_event(id)?.and_then(|c| c.link))
    }
}

impl sukima_core::GoogleCache for Store {
    type Error = crate::StoreError;

    fn pull_targets(&self) -> Result<Vec<(String, Option<String>)>> {
        self.google_pull_targets()
    }

    fn set_sync_token(&mut self, calendar_id: &str, token: Option<&str>) -> Result<()> {
        self.set_google_sync_token(calendar_id, token)
    }

    fn dirty_events(&self) -> Result<Vec<CachedEvent>> {
        self.google_dirty_events()
    }

    fn linked(&self, calendar_id: &str, event_id: &str) -> Result<Option<CachedEvent>> {
        self.google_linked(calendar_id, event_id)
    }

    fn new_meta(&self, now: DateTime<Utc>) -> sukima_core::Meta {
        Store::new_meta(self, now)
    }

    fn set_link(&mut self, id: Uuid, link: Option<&GoogleLink>) -> Result<()> {
        self.set_google_link(id, link)
    }

    fn mark_pushed(&mut self, event: &Event, link: Option<&GoogleLink>) -> Result<()> {
        self.mark_google_pushed(event.meta.id, event.meta.updated_at, link)
            .map(|_| ())
    }

    fn put(&mut self, event: &mut Event, link: &GoogleLink, now: DateTime<Utc>) -> Result<()> {
        self.put_google_event(event, link, now)
    }

    fn remove(&mut self, id: Uuid, now: DateTime<Utc>) -> Result<()> {
        self.remove_google_event(id, now)
    }

    fn retain(
        &mut self,
        calendar_id: &str,
        seen: &HashSet<String>,
        now: DateTime<Utc>,
    ) -> Result<usize> {
        self.retain_google_events(calendar_id, seen, now)
    }
}

/// Per-device keys in `local_state` (not secrets, never synced).
pub mod local_keys {
    /// Where secrets are kept: `keyring` (default) or `file`.
    pub const SECRET_STORE: &str = "secret_store";
    pub const GOOGLE_LOGIN_AT: &str = "google_login_at";
    pub const GOOGLE_REFRESH_EXPIRES_AT: &str = "google_refresh_expires_at";
    pub const GOOGLE_LAST_SYNC: &str = "google_last_sync";
}

/// When this device logged in to Google and last synced.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct GoogleLoginInfo {
    pub login_at: Option<DateTime<Utc>>,
    /// `None` when the refresh token does not expire.
    pub refresh_expires_at: Option<DateTime<Utc>>,
    pub last_sync: Option<DateTime<Utc>>,
}

impl Store {
    /// `keyring` (the default) or `file`.
    pub fn secret_store_kind(&self) -> Result<String> {
        Ok(self
            .local_value(local_keys::SECRET_STORE)?
            .unwrap_or_else(|| "keyring".to_owned()))
    }

    fn local_time(&self, key: &str) -> Result<Option<DateTime<Utc>>> {
        Ok(self
            .local_value(key)?
            .and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
            .map(|t| t.to_utc()))
    }

    pub fn google_login_info(&self) -> Result<GoogleLoginInfo> {
        Ok(GoogleLoginInfo {
            login_at: self.local_time(local_keys::GOOGLE_LOGIN_AT)?,
            refresh_expires_at: self.local_time(local_keys::GOOGLE_REFRESH_EXPIRES_AT)?,
            last_sync: self.local_time(local_keys::GOOGLE_LAST_SYNC)?,
        })
    }

    pub fn record_google_login(
        &mut self,
        now: DateTime<Utc>,
        refresh_expires_at: Option<DateTime<Utc>>,
    ) -> Result<()> {
        self.set_local_value(local_keys::GOOGLE_LOGIN_AT, &now.to_rfc3339())?;
        match refresh_expires_at {
            Some(t) => self.set_local_value(local_keys::GOOGLE_REFRESH_EXPIRES_AT, &t.to_rfc3339()),
            None => self.delete_local_value(local_keys::GOOGLE_REFRESH_EXPIRES_AT),
        }
    }

    pub fn record_google_logout(&mut self) -> Result<()> {
        self.delete_local_value(local_keys::GOOGLE_LOGIN_AT)?;
        self.delete_local_value(local_keys::GOOGLE_REFRESH_EXPIRES_AT)
    }

    pub fn record_google_sync(&mut self, now: DateTime<Utc>) -> Result<()> {
        self.set_local_value(local_keys::GOOGLE_LAST_SYNC, &now.to_rfc3339())
    }
}
