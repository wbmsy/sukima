//! Two-way sync of Google-calendar events between Google and the local cache.
//!
//! Google is the source of truth for events of Google calendars. One run:
//!
//! 1. **Push** every event with unsent local changes: insert, patch (with the
//!    stored etag in `If-Match`), move between calendars, or delete.
//! 2. **Pull** each visible calendar: changes since the stored sync token, or
//!    everything from 30 days ago when there is no token (or it expired).
//!
//! Conflicts: when Google changed an event that also has unsent local changes,
//! the later change wins (Google's `updated` against the local HLC time). An
//! event deleted on Google is deleted locally, even if it had local changes.

use std::collections::HashSet;

use chrono::{DateTime, TimeDelta, Utc};
use sukima_core::{CachedEvent, CalendarRef, Event, GoogleCache, GoogleLink, Meta, Tz, Uuid};

use crate::remote::{
    EventPage, GoogleEvent, ListMode, RemoteCalendar, RemoteFields, event_body, patch_body,
    remote_fields,
};
use crate::{CalendarError, Result};

/// How far back a full sync fetches events.
pub const FULL_SYNC_DAYS: i64 = 30;

/// The local side of the sync as the engine uses it. Implemented for every
/// [`GoogleCache`] (the database); tests can implement it directly.
pub trait LocalCache {
    /// Visible Google calendars and their sync tokens.
    fn pull_targets(&self) -> Result<Vec<(String, Option<String>)>>;
    fn set_sync_token(&mut self, calendar_id: &str, token: Option<&str>) -> Result<()>;
    fn dirty_events(&self) -> Result<Vec<CachedEvent>>;
    fn linked(&self, calendar_id: &str, event_id: &str) -> Result<Option<CachedEvent>>;
    fn new_meta(&self, now: DateTime<Utc>) -> Meta;
    fn set_link(&mut self, id: Uuid, link: Option<&GoogleLink>) -> Result<()>;
    /// Stores the link and clears the dirty flag if the event is unchanged
    /// since it was read (same `updated_at`).
    fn mark_pushed(&mut self, event: &Event, link: Option<&GoogleLink>) -> Result<()>;
    /// Writes an event as it is on Google and clears its dirty flag.
    fn put(&mut self, event: &mut Event, link: &GoogleLink, now: DateTime<Utc>) -> Result<()>;
    /// Deletes an event that Google no longer has.
    fn remove(&mut self, id: Uuid, now: DateTime<Utc>) -> Result<()>;
    /// Deletes clean cached events of the calendar that are not in `seen`.
    fn retain(
        &mut self,
        calendar_id: &str,
        seen: &HashSet<String>,
        now: DateTime<Utc>,
    ) -> Result<usize>;
}

/// What one sync run did.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct SyncReport {
    /// Local changes sent to Google.
    pub pushed: usize,
    /// Events added or changed locally from Google.
    pub pulled: usize,
    /// Events deleted locally because Google deleted them.
    pub removed: usize,
    /// Changes made on both sides, resolved by taking the later one.
    pub conflicts: usize,
    /// Calendars fetched in full (first sync or expired token).
    pub full_syncs: usize,
    /// Events or calendars that failed; the rest of the sync went on.
    pub failures: Vec<SyncFailure>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SyncFailure {
    /// The event title or the calendar id.
    pub target: String,
    pub error: String,
}

/// Errors that stop the whole run: no network, no valid login, Google
/// overloaded, or a broken local database. Others only skip one item.
fn is_fatal(e: &CalendarError) -> bool {
    match e {
        CalendarError::Api { status, .. } => *status == 401 || *status == 429 || *status >= 500,
        CalendarError::Conflict
        | CalendarError::NotFound
        | CalendarError::SyncTokenExpired
        | CalendarError::Decode(_) => false,
        _ => true,
    }
}

fn link_of(calendar_id: &str, g: &GoogleEvent) -> GoogleLink {
    GoogleLink {
        calendar_id: calendar_id.to_owned(),
        event_id: g.id.clone(),
        etag: g.etag.clone(),
        recurring_event_id: g.recurring_event_id.clone(),
        event_type: g.event_type.clone(),
    }
}

/// Whether Google's version is newer than the local change.
fn google_is_newer(g: &GoogleEvent, local: &Event) -> bool {
    let local_ms = i64::try_from(local.meta.updated_at.wall_ms()).unwrap_or(i64::MAX);
    g.updated.is_some_and(|u| u.timestamp_millis() > local_ms)
}

fn apply_fields(event: &mut Event, f: RemoteFields) {
    event.title = f.title;
    event.notes = f.notes;
    event.start = f.start;
    event.end = f.end;
    event.all_day = f.all_day;
}

/// One sync run.
#[derive(Debug)]
pub struct GoogleSync<'a, R, L> {
    pub remote: &'a R,
    pub local: &'a mut L,
    pub tz: Tz,
    pub now: DateTime<Utc>,
    report: SyncReport,
}

impl<'a, R: RemoteCalendar, L: LocalCache> GoogleSync<'a, R, L> {
    pub fn new(remote: &'a R, local: &'a mut L, tz: Tz, now: DateTime<Utc>) -> Self {
        Self {
            remote,
            local,
            tz,
            now,
            report: SyncReport::default(),
        }
    }

    /// Pushes local changes, then pulls Google's.
    pub fn run(mut self) -> Result<SyncReport> {
        self.push()?;
        self.pull()?;
        Ok(self.report)
    }

    fn fail(&mut self, target: &str, e: CalendarError) -> Result<()> {
        if is_fatal(&e) {
            return Err(e);
        }
        self.report.failures.push(SyncFailure {
            target: target.to_owned(),
            error: e.to_string(),
        });
        Ok(())
    }

    pub fn push(&mut self) -> Result<()> {
        for cached in self.local.dirty_events()? {
            if let Err(e) = self.push_one(&cached) {
                let title = cached.event.title.clone();
                self.fail(&title, e)?;
            }
        }
        Ok(())
    }

    fn push_one(&mut self, cached: &CachedEvent) -> Result<()> {
        let event = &cached.event;
        let target = if event.meta.deleted {
            None
        } else {
            event.calendar.google_id()
        };
        match (&cached.link, target) {
            (None, None) => self.local.mark_pushed(event, None),
            (Some(link), None) => {
                // Deleted, or moved to sukima: remove it from Google.
                match self.remote.delete_event(&link.calendar_id, &link.event_id) {
                    Ok(()) | Err(CalendarError::NotFound) => {}
                    Err(e) => return Err(e),
                }
                self.local.mark_pushed(event, None)?;
                self.report.pushed += 1;
                Ok(())
            }
            (None, Some(calendar_id)) => {
                let body = event_body(event, self.tz);
                let g = self.remote.insert_event(calendar_id, &body)?;
                self.local
                    .mark_pushed(event, Some(&link_of(calendar_id, &g)))?;
                self.report.pushed += 1;
                Ok(())
            }
            (Some(link), Some(calendar_id)) => self.push_update(event, link, calendar_id),
        }
    }

    fn push_update(&mut self, event: &Event, link: &GoogleLink, calendar_id: &str) -> Result<()> {
        let mut link = link.clone();
        if link.calendar_id != calendar_id {
            let moved = match self
                .remote
                .move_event(&link.calendar_id, &link.event_id, calendar_id)
            {
                Ok(g) => g,
                Err(CalendarError::NotFound) => return self.removed_on_google(event),
                Err(e) => return Err(e),
            };
            link = link_of(calendar_id, &moved);
            self.local.set_link(event.meta.id, Some(&link))?;
        }
        let body = patch_body(event, self.tz);
        let result = self.remote.patch_event(
            &link.calendar_id,
            &link.event_id,
            &body,
            link.etag.as_deref(),
        );
        let g = match result {
            Ok(g) => g,
            Err(CalendarError::NotFound) => return self.removed_on_google(event),
            Err(CalendarError::Conflict) => {
                self.report.conflicts += 1;
                let current = match self.remote.get_event(&link.calendar_id, &link.event_id) {
                    Ok(g) if !g.is_cancelled() => g,
                    Ok(_) | Err(CalendarError::NotFound) => return self.removed_on_google(event),
                    Err(e) => return Err(e),
                };
                if google_is_newer(&current, event) {
                    return self.take_google(event.clone(), &link.calendar_id, &current);
                }
                self.remote.patch_event(
                    &link.calendar_id,
                    &link.event_id,
                    &body,
                    current.etag.as_deref(),
                )?
            }
            Err(e) => return Err(e),
        };
        self.local
            .mark_pushed(event, Some(&link_of(&link.calendar_id, &g)))?;
        self.report.pushed += 1;
        Ok(())
    }

    /// The event was deleted on Google: deletion wins over local changes.
    fn removed_on_google(&mut self, event: &Event) -> Result<()> {
        self.local.remove(event.meta.id, self.now)?;
        self.report.removed += 1;
        Ok(())
    }

    /// Overwrites the local event with Google's version.
    fn take_google(&mut self, mut event: Event, calendar_id: &str, g: &GoogleEvent) -> Result<()> {
        let Some(fields) = remote_fields(g, self.tz) else {
            return self.removed_on_google(&event);
        };
        apply_fields(&mut event, fields);
        event.calendar = CalendarRef::Google(calendar_id.to_owned());
        event.meta.deleted = false;
        self.local
            .put(&mut event, &link_of(calendar_id, g), self.now)?;
        self.report.pulled += 1;
        Ok(())
    }

    pub fn pull(&mut self) -> Result<()> {
        for (calendar_id, token) in self.local.pull_targets()? {
            if let Err(e) = self.pull_calendar(&calendar_id, token.as_deref()) {
                self.fail(&calendar_id, e)?;
            }
        }
        Ok(())
    }

    fn pull_calendar(&mut self, calendar_id: &str, token: Option<&str>) -> Result<()> {
        let full = ListMode::Full {
            time_min: self.now - TimeDelta::days(FULL_SYNC_DAYS),
        };
        let (page, was_full): (EventPage, bool) = match token {
            Some(sync_token) => {
                match self
                    .remote
                    .list_events(calendar_id, ListMode::Incremental { sync_token })
                {
                    Ok(p) => (p, false),
                    Err(CalendarError::SyncTokenExpired) => {
                        (self.remote.list_events(calendar_id, full)?, true)
                    }
                    Err(e) => return Err(e),
                }
            }
            None => (self.remote.list_events(calendar_id, full)?, true),
        };
        let mut seen = HashSet::new();
        for g in &page.events {
            if !g.is_cancelled() {
                seen.insert(g.id.clone());
            }
            self.apply_remote(calendar_id, g)?;
        }
        if was_full {
            self.report.full_syncs += 1;
            self.report.removed += self.local.retain(calendar_id, &seen, self.now)?;
        }
        self.local
            .set_sync_token(calendar_id, page.next_sync_token.as_deref())
    }

    fn apply_remote(&mut self, calendar_id: &str, g: &GoogleEvent) -> Result<()> {
        let existing = self.local.linked(calendar_id, &g.id)?;
        let fields = if g.is_ignored_type() {
            None
        } else {
            remote_fields(g, self.tz)
        };
        match (existing, fields) {
            (None, None) => Ok(()),
            (Some(cached), None) => {
                if cached.event.calendar.google_id() == Some(calendar_id) {
                    self.removed_on_google(&cached.event)
                } else {
                    // Already moved away locally (e.g. to sukima): just unlink.
                    self.local.set_link(cached.event.meta.id, None)
                }
            }
            (Some(cached), Some(fields)) => {
                if cached.dirty {
                    if !google_is_newer(g, &cached.event) {
                        return Ok(()); // the local change wins and is pushed later
                    }
                    self.report.conflicts += 1;
                } else if cached.link.as_ref().and_then(|l| l.etag.as_ref()) == g.etag.as_ref()
                    && g.etag.is_some()
                {
                    // Unchanged (e.g. our own push coming back). The type may be
                    // missing from what an older version cached.
                    let link = link_of(calendar_id, g);
                    if cached.link.as_ref() != Some(&link) {
                        self.local.set_link(cached.event.meta.id, Some(&link))?;
                    }
                    return Ok(());
                }
                let mut event = cached.event;
                apply_fields(&mut event, fields);
                event.calendar = CalendarRef::Google(calendar_id.to_owned());
                event.meta.deleted = false;
                self.local
                    .put(&mut event, &link_of(calendar_id, g), self.now)?;
                self.report.pulled += 1;
                Ok(())
            }
            (None, Some(fields)) => {
                let mut event = Event {
                    meta: self.local.new_meta(self.now),
                    calendar: CalendarRef::Google(calendar_id.to_owned()),
                    title: String::new(),
                    start: fields.start,
                    end: fields.end,
                    all_day: false,
                    color: String::new(),
                    notes: String::new(),
                };
                apply_fields(&mut event, fields);
                self.local
                    .put(&mut event, &link_of(calendar_id, g), self.now)?;
                self.report.pulled += 1;
                Ok(())
            }
        }
    }
}

fn local_error<E: std::error::Error + Send + Sync + 'static>(e: E) -> CalendarError {
    CalendarError::Local(Box::new(e))
}

/// Any [`GoogleCache`] (the database) can be synced.
impl<T: GoogleCache> LocalCache for T {
    fn pull_targets(&self) -> Result<Vec<(String, Option<String>)>> {
        GoogleCache::pull_targets(self).map_err(local_error)
    }

    fn set_sync_token(&mut self, calendar_id: &str, token: Option<&str>) -> Result<()> {
        GoogleCache::set_sync_token(self, calendar_id, token).map_err(local_error)
    }

    fn dirty_events(&self) -> Result<Vec<CachedEvent>> {
        GoogleCache::dirty_events(self).map_err(local_error)
    }

    fn linked(&self, calendar_id: &str, event_id: &str) -> Result<Option<CachedEvent>> {
        GoogleCache::linked(self, calendar_id, event_id).map_err(local_error)
    }

    fn new_meta(&self, now: DateTime<Utc>) -> Meta {
        GoogleCache::new_meta(self, now)
    }

    fn set_link(&mut self, id: Uuid, link: Option<&GoogleLink>) -> Result<()> {
        GoogleCache::set_link(self, id, link).map_err(local_error)
    }

    fn mark_pushed(&mut self, event: &Event, link: Option<&GoogleLink>) -> Result<()> {
        GoogleCache::mark_pushed(self, event, link).map_err(local_error)
    }

    fn put(&mut self, event: &mut Event, link: &GoogleLink, now: DateTime<Utc>) -> Result<()> {
        GoogleCache::put(self, event, link, now).map_err(local_error)
    }

    fn remove(&mut self, id: Uuid, now: DateTime<Utc>) -> Result<()> {
        GoogleCache::remove(self, id, now).map_err(local_error)
    }

    fn retain(
        &mut self,
        calendar_id: &str,
        seen: &HashSet<String>,
        now: DateTime<Utc>,
    ) -> Result<usize> {
        GoogleCache::retain(self, calendar_id, seen, now).map_err(local_error)
    }
}
