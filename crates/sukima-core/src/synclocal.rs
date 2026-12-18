//! The interface the end-to-end encrypted sync needs from the local database.
//!
//! Defined here so that the store can implement it and the sync crate can use
//! it without either depending on the other.

use chrono::{DateTime, Utc};

use crate::model::{Event, GapLog, Meta, Task};

/// A record that travels through the sync server (encrypted).
///
/// Events of Google calendars are not synced this way (each device syncs
/// them with Google directly); when a synced sukima event moves to Google, a
/// tombstone goes out instead so other devices drop their copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncRecord {
    Task(Task),
    Event(Event),
    GapLog(GapLog),
}

impl SyncRecord {
    /// Kind names as sent to the server.
    pub const KINDS: [&'static str; 3] = ["task", "event", "gap_log"];

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Task(_) => "task",
            Self::Event(_) => "event",
            Self::GapLog(_) => "gap_log",
        }
    }

    pub fn meta(&self) -> &Meta {
        match self {
            Self::Task(t) => &t.meta,
            Self::Event(e) => &e.meta,
            Self::GapLog(g) => &g.meta,
        }
    }
}

/// The local side of the sync.
pub trait SyncLocal {
    type Error: std::error::Error + Send + Sync + 'static;

    /// Up to `limit` records changed locally since they were last sent.
    fn sync_outbox(&self, limit: usize) -> Result<Vec<SyncRecord>, Self::Error>;
    /// After the server took `sent`: clears their changed flag, unless a
    /// record was changed again meanwhile (different `updated_at`).
    fn mark_sent(&mut self, sent: &[SyncRecord]) -> Result<(), Self::Error>;
    /// Applies records from the server (last writer wins against the local
    /// version) and stores the new cursor, atomically. Returns how many
    /// records changed something locally.
    fn apply_received(
        &mut self,
        records: &[SyncRecord],
        cursor: u64,
        now: DateTime<Utc>,
    ) -> Result<usize, Self::Error>;
    /// The server sequence number received up to.
    fn sync_cursor(&self) -> Result<u64, Self::Error>;
}
