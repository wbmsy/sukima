//! Undoing a deletion (the 元に戻す right after 削除): the record comes back
//! as a new local change, so the sync and Google see it again. An event
//! whose deletion already reached Google is added there anew.

use chrono::{DateTime, Utc};
use rusqlite::OptionalExtension;
use sukima_core::{Event, Task, Uuid};

use crate::{
    EVENT_COLUMNS, GAP_LOG_COLUMNS, Result, Store, StoreError, TASK_COLUMNS, event_from_row,
    gap_log_from_row, task_from_row,
};

fn not_deleted(kind: &'static str, id: Uuid) -> StoreError {
    StoreError::NotFound {
        kind,
        query: id.to_string(),
    }
}

impl Store {
    /// Brings back a deleted event.
    pub fn restore_event(&mut self, id: Uuid, now: DateTime<Utc>) -> Result<Event> {
        let found = self
            .conn
            .query_row(
                &format!("SELECT {EVENT_COLUMNS} FROM events WHERE id = ?1 AND deleted = 1"),
                [id.to_string()],
                event_from_row,
            )
            .optional()?;
        let mut event = found.transpose()?.ok_or_else(|| not_deleted("event", id))?;
        event.meta.deleted = false;
        self.save_event(&mut event, now)?;
        Ok(event)
    }

    /// Brings back a deleted task and the gap records deleted with it.
    pub fn restore_task(&mut self, id: Uuid, now: DateTime<Utc>) -> Result<Task> {
        let found = self
            .conn
            .query_row(
                &format!("SELECT {TASK_COLUMNS} FROM tasks WHERE id = ?1 AND deleted = 1"),
                [id.to_string()],
                task_from_row,
            )
            .optional()?;
        let mut task = found.transpose()?.ok_or_else(|| not_deleted("task", id))?;
        task.meta.deleted = false;
        self.save_task(&mut task, now)?;
        let mut logs = Vec::new();
        {
            let mut stmt = self.conn.prepare_cached(&format!(
                "SELECT {GAP_LOG_COLUMNS} FROM gap_logs WHERE deleted = 1 AND task_id = ?1"
            ))?;
            for log in stmt.query_map([id.to_string()], gap_log_from_row)? {
                logs.push(log??);
            }
        }
        for mut log in logs {
            log.meta.deleted = false;
            self.save_gap_log(&mut log, now)?;
        }
        Ok(task)
    }
}
