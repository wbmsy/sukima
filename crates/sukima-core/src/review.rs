//! Looking back: how much gap time there was, and how much of it was used.
//!
//! Gaps are computed again from the events only: time set aside for tasks
//! still counts as gap time, and the logs say how much of it was used. A
//! log covers `used_min` from `gap_start` (a task's time, or the time "done"
//! in a gap took, ending when it was reported); the part before now counts,
//! and a log whose time is over counts as done.

use chrono::{DateTime, Datelike, Days, NaiveDate, TimeDelta, Utc};
use serde::Serialize;

use crate::error::CoreError;
use crate::gap::gaps_for_day;
use crate::model::{Event, GapLog, Settings};
use crate::timeline::day_of;

/// One day: gap time so far, the part of it used, and tasks completed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct DayReview {
    pub date: NaiveDate,
    pub gap_min: u32,
    pub used_min: u32,
    pub done: u32,
}

/// Monday to Sunday.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WeekReview {
    pub start: NaiveDate,
    pub days: Vec<DayReview>,
    pub gap_min: u32,
    pub used_min: u32,
    pub done: u32,
}

impl WeekReview {
    /// Used time as a percentage of the gap time (at most 100), or `None`
    /// when there was no gap time.
    #[must_use]
    pub fn rate(&self) -> Option<u32> {
        (self.gap_min > 0).then(|| (self.used_min * 100 / self.gap_min).min(100))
    }
}

/// The Monday of `day`'s week.
#[must_use]
pub fn week_start(day: NaiveDate) -> NaiveDate {
    day - Days::new(u64::from(day.weekday().num_days_from_monday()))
}

fn minutes(d: TimeDelta) -> u32 {
    u32::try_from(d.num_minutes().max(0)).unwrap_or(u32::MAX)
}

/// The part of `[start, end)` before `now`, in minutes.
fn elapsed(start: DateTime<Utc>, end: DateTime<Utc>, now: DateTime<Utc>) -> u32 {
    minutes(end.min(now) - start)
}

/// Reviews `day`. `events` must cover the day (more is fine); `logs` may
/// hold other days' logs too. Days after today are empty; today counts
/// only the time before `now`.
pub fn review_day(
    day: NaiveDate,
    settings: &Settings,
    events: &[Event],
    logs: &[GapLog],
    now: DateTime<Utc>,
) -> Result<DayReview, CoreError> {
    let mut review = DayReview {
        date: day,
        gap_min: 0,
        used_min: 0,
        done: 0,
    };
    if day > day_of(now, settings)? {
        return Ok(review);
    }
    let logs: Vec<&GapLog> = logs
        .iter()
        .filter(|l| !l.meta.deleted && l.date == day)
        .collect();
    review.gap_min = gaps_for_day(day, settings, events, &[])?
        .iter()
        .map(|g| elapsed(g.start, g.end, now))
        .sum();
    for log in logs {
        let end = log.gap_start + TimeDelta::minutes(i64::from(log.used_min));
        review.used_min += elapsed(log.gap_start, end, now);
        review.done += u32::from(log.completed || end <= now);
    }
    Ok(review)
}

/// Reviews the week starting on `start` (a Monday).
pub fn review_week(
    start: NaiveDate,
    settings: &Settings,
    events: &[Event],
    logs: &[GapLog],
    now: DateTime<Utc>,
) -> Result<WeekReview, CoreError> {
    let mut week = WeekReview {
        start,
        days: Vec::with_capacity(7),
        gap_min: 0,
        used_min: 0,
        done: 0,
    };
    for offset in 0..7 {
        let day = start
            .checked_add_days(Days::new(offset))
            .ok_or(CoreError::DateOutOfRange)?;
        let d = review_day(day, settings, events, logs, now)?;
        week.gap_min += d.gap_min;
        week.used_min += d.used_min;
        week.done += d.done;
        week.days.push(d);
    }
    Ok(week)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use chrono::{NaiveTime, TimeZone};
    use uuid::Uuid;

    use super::*;
    use crate::hlc::Hlc;
    use crate::model::{CalendarRef, DeviceId, Meta};

    fn settings() -> Settings {
        Settings {
            activity_start: NaiveTime::from_hms_opt(9, 0, 0).unwrap(),
            activity_end: NaiveTime::from_hms_opt(18, 0, 0).unwrap(),
            buffer_min: 0,
            min_gap_min: 5,
            ..Settings::default()
        }
    }

    /// 2026-12-14 (a Monday) at `h:m` in Tokyo.
    fn at(day: u32, h: u32, m: u32) -> DateTime<Utc> {
        settings()
            .tz
            .with_ymd_and_hms(2026, 12, day, h, m, 0)
            .unwrap()
            .to_utc()
    }

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, day).unwrap()
    }

    fn meta(id: u128) -> Meta {
        Meta::new(Uuid::from_u128(id), Hlc::default(), DeviceId::new("d"))
    }

    fn event(id: u128, start: DateTime<Utc>, end: DateTime<Utc>) -> Event {
        Event {
            meta: meta(id),
            calendar: CalendarRef::Google("primary".into()),
            title: "event".into(),
            start,
            end,
            all_day: false,
            color: String::new(),
            notes: String::new(),
        }
    }

    fn log(id: u128, day: u32, used_min: u32, completed: bool) -> GapLog {
        GapLog {
            meta: meta(id),
            date: date(day),
            gap_start: at(day, 9, 0),
            gap_min: 60,
            task_id: None,
            used_min,
            completed,
        }
    }

    #[test]
    fn weeks_start_on_monday() {
        assert_eq!(week_start(date(14)), date(14));
        assert_eq!(week_start(date(20)), date(14));
        assert_eq!(week_start(date(21)), date(21));
    }

    #[test]
    fn task_time_is_gap_time_used() {
        // 9–18 with a meeting 12–13: 8 h of gaps; two task times in them.
        let events = [event(1, at(14, 12, 0), at(14, 13, 0))];
        let logs = [log(10, 14, 30, false), log(11, 14, 15, true)];
        let d = review_day(date(14), &settings(), &events, &logs, at(15, 9, 0)).unwrap();
        assert_eq!((d.gap_min, d.used_min, d.done), (8 * 60, 45, 2));
    }

    #[test]
    fn a_task_slot_counts_until_now_and_is_done_once_over() {
        // A task's time 9:00–9:30 (not reported done).
        let logs = [log(10, 14, 30, false)];
        let d = review_day(date(14), &settings(), &[], &logs, at(14, 9, 10)).unwrap();
        assert_eq!((d.gap_min, d.used_min, d.done), (10, 10, 0));
        let d = review_day(date(14), &settings(), &[], &logs, at(14, 10, 0)).unwrap();
        assert_eq!((d.gap_min, d.used_min, d.done), (60, 30, 1));
    }

    #[test]
    fn deleted_logs_do_not_count() {
        let mut gone = log(10, 14, 30, true);
        gone.meta.deleted = true;
        let d = review_day(date(14), &settings(), &[], &[gone], at(15, 9, 0)).unwrap();
        assert_eq!((d.gap_min, d.used_min, d.done), (9 * 60, 0, 0));
    }

    #[test]
    fn today_counts_until_now_and_later_days_are_empty() {
        let logs = [log(10, 14, 60, false)];
        let now = at(14, 9, 20);
        let d = review_day(date(14), &settings(), &[], &logs, now).unwrap();
        assert_eq!((d.gap_min, d.used_min), (20, 20));
        let week = review_week(date(14), &settings(), &[], &logs, now).unwrap();
        assert_eq!(week.days.len(), 7);
        assert_eq!((week.gap_min, week.used_min), (20, 20));
        assert_eq!(week.rate(), Some(100));
    }

    #[test]
    fn rate_is_capped_and_empty_without_gaps() {
        let mut week = review_week(date(14), &settings(), &[], &[], at(14, 8, 0)).unwrap();
        assert_eq!(week.rate(), None);
        week.gap_min = 10;
        week.used_min = 15;
        assert_eq!(week.rate(), Some(100));
    }
}
