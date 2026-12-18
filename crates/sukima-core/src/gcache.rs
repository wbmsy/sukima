//! The interface the Google sync engine needs from the local database.
//!
//! Defined here so that the store can implement it and the calendar crate can
//! use it without either depending on the other.

use std::collections::HashSet;

use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::model::{CachedEvent, Event, GoogleLink, Meta};

/// The local side of the Google sync: cached events and their sync state.
pub trait GoogleCache {
    type Error: std::error::Error + Send + Sync + 'static;

    /// Visible Google calendars and their sync tokens.
    fn pull_targets(&self) -> Result<Vec<(String, Option<String>)>, Self::Error>;
    fn set_sync_token(&mut self, calendar_id: &str, token: Option<&str>)
    -> Result<(), Self::Error>;
    /// Events with unsent local changes (deleted ones included).
    fn dirty_events(&self) -> Result<Vec<CachedEvent>, Self::Error>;
    /// The local event linked to a Google event.
    fn linked(&self, calendar_id: &str, event_id: &str)
    -> Result<Option<CachedEvent>, Self::Error>;
    /// Metadata for a new event.
    fn new_meta(&self, now: DateTime<Utc>) -> Meta;
    /// Records where the event is on Google, keeping the dirty flag.
    fn set_link(&mut self, id: Uuid, link: Option<&GoogleLink>) -> Result<(), Self::Error>;
    /// Stores the link and clears the dirty flag if the event is unchanged
    /// since it was read (same `updated_at`).
    fn mark_pushed(&mut self, event: &Event, link: Option<&GoogleLink>) -> Result<(), Self::Error>;
    /// Writes an event as it is on Google and clears its dirty flag.
    fn put(
        &mut self,
        event: &mut Event,
        link: &GoogleLink,
        now: DateTime<Utc>,
    ) -> Result<(), Self::Error>;
    /// Deletes an event that Google no longer has.
    fn remove(&mut self, id: Uuid, now: DateTime<Utc>) -> Result<(), Self::Error>;
    /// Deletes clean cached events of the calendar that are not in `seen`.
    fn retain(
        &mut self,
        calendar_id: &str,
        seen: &HashSet<String>,
        now: DateTime<Utc>,
    ) -> Result<usize, Self::Error>;
}
