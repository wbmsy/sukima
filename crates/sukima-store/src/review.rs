//! Loading what looking back needs (the computing is in `sukima_core`).

use chrono::{DateTime, Days, TimeDelta, Utc};
use sukima_core::{Settings, WeekReview, activity_window, day_of, review_week, week_start};

use crate::{Result, Store, StoreError};

impl Store {
    /// The last `weeks` weeks (Monday to Sunday), this week first.
    pub fn review_weeks(
        &self,
        settings: &Settings,
        weeks: u32,
        now: DateTime<Utc>,
    ) -> Result<Vec<WeekReview>> {
        let this_week = week_start(day_of(now, settings)?);
        let back = u64::from(weeks.max(1) - 1) * 7;
        let first = this_week
            .checked_sub_days(Days::new(back))
            .ok_or(sukima_core::CoreError::DateOutOfRange)?;
        let last = this_week
            .checked_add_days(Days::new(6))
            .ok_or(sukima_core::CoreError::DateOutOfRange)?;
        let pad = TimeDelta::minutes(i64::from(settings.buffer_min));
        let events = self.events_between(
            activity_window(first, settings)?.start() - pad,
            activity_window(last, settings)?.end() + pad,
        )?;
        let logs = self.gap_logs_between(first, last)?;
        (0..weeks.max(1))
            .map(|i| {
                let start = this_week
                    .checked_sub_days(Days::new(u64::from(i) * 7))
                    .ok_or(sukima_core::CoreError::DateOutOfRange)?;
                review_week(start, settings, &events, &logs, now).map_err(StoreError::from)
            })
            .collect()
    }
}
