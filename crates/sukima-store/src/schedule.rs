//! Tasks with time set aside: setting and clearing the time, done and
//! undone, and the gap log that records the time for looking back.
//!
//! A task's time has one log (its `gap_start` is the start of the time)
//! while the time is set; moving the time moves the log, clearing the time
//! deletes it. Marking the task done (or not) keeps the time.

use chrono::{DateTime, NaiveDate, NaiveTime, TimeDelta, Utc};
use sukima_core::{GapLog, Settings, Slot, Task, TaskStatus, Uuid, day_of};

use crate::{GAP_LOG_COLUMNS, Result, Store, StoreError, gap_log_from_row, to_ms};

fn minutes(d: TimeDelta) -> u32 {
    u32::try_from(d.num_minutes().max(0)).unwrap_or(u32::MAX)
}

impl Store {
    /// The log of a task's time, if there is one.
    fn slot_log(&self, task_id: Uuid, slot: Slot) -> Result<Option<GapLog>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {GAP_LOG_COLUMNS} FROM gap_logs
             WHERE deleted = 0 AND task_id = ?1 AND gap_start = ?2
             ORDER BY id LIMIT 1"
        ))?;
        let mut rows = stmt.query_map(
            rusqlite::params![task_id.to_string(), to_ms(slot.start)],
            gap_log_from_row,
        )?;
        rows.next().transpose()?.transpose()
    }

    fn drop_slot_log(&mut self, task_id: Uuid, slot: Slot, now: DateTime<Utc>) -> Result<()> {
        if let Some(mut log) = self.slot_log(task_id, slot)? {
            log.meta.deleted = true;
            self.save_gap_log(&mut log, now)?;
        }
        Ok(())
    }

    /// Sets aside `start..end` for the task. Moving the time (upcoming,
    /// over or done) keeps its log and whether it is done; a task that is
    /// open (a repeating one open again too) gets a new time and log.
    pub fn schedule_task(
        &mut self,
        id: &str,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        settings: &Settings,
        now: DateTime<Utc>,
    ) -> Result<Task> {
        if end <= start {
            return Err(StoreError::Rejected(
                "終了は開始より後にしてください".to_owned(),
            ));
        }
        let mut task = self.find_task(id)?;
        let open = task.status(now, settings.tz) == TaskStatus::Open;
        let log = match task.scheduled {
            Some(slot) if !open => self.slot_log(task.meta.id, slot)?,
            _ => None,
        };
        task.scheduled = Some(Slot { start, end });
        if open {
            task.done_at = None;
        }
        self.save_task(&mut task, now)?;
        let mut log = match log {
            Some(log) => log,
            None => GapLog {
                meta: self.new_meta(now),
                date: day_of(start, settings)?,
                gap_start: start,
                gap_min: 0,
                task_id: Some(task.meta.id),
                used_min: 0,
                completed: task.done_at.is_some(),
            },
        };
        log.date = day_of(start, settings)?;
        log.gap_start = start;
        log.gap_min = minutes(end - start);
        log.used_min = log.gap_min;
        self.save_gap_log(&mut log, now)?;
        Ok(task)
    }

    /// [`Self::schedule_task`] from local times on `date`. Without `end`,
    /// the time lasts the task's estimate; an end before the start is on
    /// the next day.
    pub fn schedule_task_at(
        &mut self,
        id: &str,
        date: NaiveDate,
        start: NaiveTime,
        end: Option<NaiveTime>,
        settings: &Settings,
        now: DateTime<Utc>,
    ) -> Result<Task> {
        let (from, to) = if let Some(end) = end {
            crate::edit::span(settings.tz, date, start, end)?
        } else {
            let from = crate::edit::local(settings.tz, date, start)?;
            let estimate = self.find_task(id)?.estimate_min;
            (from, from + TimeDelta::minutes(i64::from(estimate)))
        };
        self.schedule_task(id, from, to, settings, now)
    }

    /// Clears the task's time (and its log): it is open again.
    pub fn unschedule_task(&mut self, id: &str, now: DateTime<Utc>) -> Result<Task> {
        let mut task = self.find_task(id)?;
        if let Some(slot) = task.scheduled.take() {
            self.save_task(&mut task, now)?;
            self.drop_slot_log(task.meta.id, slot, now)?;
        }
        Ok(task)
    }

    /// Marks the task done. Its time stays as it was (still shown).
    pub fn complete_task(&mut self, id: &str, now: DateTime<Utc>) -> Result<Task> {
        let mut task = self.find_task(id)?;
        task.done_at = Some(now);
        self.save_task(&mut task, now)?;
        self.complete_gap_logs(task.meta.id, now)?;
        Ok(task)
    }

    /// Puts a task back. A done task keeps its time (it is scheduled again,
    /// or passed when the time is over). A passed one loses the time (and
    /// its log): it was not done then.
    pub fn reopen_task(&mut self, id: &str, now: DateTime<Utc>) -> Result<Task> {
        let mut task = self.find_task(id)?;
        if task.done_at.take().is_some() {
            self.save_task(&mut task, now)?;
            if let Some(slot) = task.scheduled
                && let Some(mut log) = self.slot_log(task.meta.id, slot)?
            {
                log.completed = false;
                self.save_gap_log(&mut log, now)?;
            }
            return Ok(task);
        }
        let over = task.scheduled.filter(|s| s.end <= now);
        if over.is_some() {
            task.scheduled = None;
        }
        self.save_task(&mut task, now)?;
        if let Some(slot) = over {
            self.drop_slot_log(task.meta.id, slot, now)?;
        }
        Ok(task)
    }

    /// Deletes a task and all its logs: a deleted task is not looked back on.
    pub fn remove_task(&mut self, id: &str, now: DateTime<Utc>) -> Result<Task> {
        let mut task = self.find_task(id)?;
        task.meta.deleted = true;
        self.save_task(&mut task, now)?;
        let mut logs = Vec::new();
        {
            let mut stmt = self.conn.prepare_cached(&format!(
                "SELECT {GAP_LOG_COLUMNS} FROM gap_logs WHERE deleted = 0 AND task_id = ?1"
            ))?;
            for log in stmt.query_map([task.meta.id.to_string()], gap_log_from_row)? {
                logs.push(log??);
            }
        }
        for mut log in logs {
            log.meta.deleted = true;
            self.save_gap_log(&mut log, now)?;
        }
        Ok(task)
    }
}
