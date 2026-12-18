//! The review screen: gap time and how much of it was used, week by week.

use chrono::{DateTime, Datelike, Utc};
use serde::Serialize;
use sukima_core::{DayReview, WeekReview, day_of};
use sukima_store::Store;

use crate::AppError;

/// Weeks shown: this one and the three before (Google events are fetched
/// from 30 days back, so older weeks could miss some).
pub const WEEKS: u32 = 4;

const WEEKDAYS: [&str; 7] = ["月", "火", "水", "木", "金", "土", "日"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DayItem {
    /// "月"
    pub weekday: &'static str,
    /// "12/14"
    pub date: String,
    pub gap_min: u32,
    pub used_min: u32,
    pub today: bool,
    /// After today: nothing to count yet.
    pub future: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WeekItem {
    /// "12/14〜12/20"
    pub label: String,
    pub gap_min: u32,
    pub used_min: u32,
    /// Percent of the gap time used; `None` without gap time.
    pub rate: Option<u32>,
    pub done: u32,
    pub days: Vec<DayItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReviewView {
    /// This week first.
    pub weeks: Vec<WeekItem>,
}

fn day_item(d: &DayReview, today: chrono::NaiveDate) -> DayItem {
    DayItem {
        weekday: WEEKDAYS[d.date.weekday().num_days_from_monday() as usize],
        date: d.date.format("%-m/%-d").to_string(),
        gap_min: d.gap_min,
        used_min: d.used_min,
        today: d.date == today,
        future: d.date > today,
    }
}

fn week_item(w: &WeekReview, today: chrono::NaiveDate) -> WeekItem {
    let end = w.days.last().map_or(w.start, |d| d.date);
    WeekItem {
        label: format!("{}〜{}", w.start.format("%-m/%-d"), end.format("%-m/%-d")),
        gap_min: w.gap_min,
        used_min: w.used_min,
        rate: w.rate(),
        done: w.done,
        days: w.days.iter().map(|d| day_item(d, today)).collect(),
    }
}

pub fn review(store: &Store, now: DateTime<Utc>) -> Result<ReviewView, AppError> {
    let settings = store.settings()?;
    let today = day_of(now, &settings)?;
    let weeks = store.review_weeks(&settings, WEEKS, now)?;
    Ok(ReviewView {
        weeks: weeks.iter().map(|w| week_item(w, today)).collect(),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use chrono::TimeZone;
    use sukima_core::{Energy, Place, Repeat, Tz};

    use super::*;
    use crate::tasks::{self, TaskInput};

    #[test]
    fn a_started_task_shows_as_used() {
        let mut store = Store::open_in_memory().unwrap();
        // Wednesday 2026-12-16, 10:00 in Tokyo.
        let at = |h, m| {
            Tz::Asia__Tokyo
                .with_ymd_and_hms(2026, 12, 16, h, m, 0)
                .unwrap()
                .to_utc()
        };
        let task = tasks::add(
            &mut store,
            TaskInput {
                title: "読書".into(),
                estimate_min: 30,
                place: Place::Anywhere,
                energy: Energy::Low,
                priority: 2,
                repeat: Repeat::Never,
                notes: String::new(),
                date: None,
                start: None,
            },
            at(9, 0),
        )
        .unwrap();
        tasks::start(&mut store, task.id, at(10, 0), at(12, 0), None, at(10, 0)).unwrap();

        let v = review(&store, at(11, 0)).unwrap();
        assert_eq!(v.weeks.len(), 4);
        let week = &v.weeks[0];
        assert_eq!(week.label, "12/14〜12/20");
        let wed = &week.days[2];
        assert_eq!((wed.weekday, wed.date.as_str()), ("水", "12/16"));
        assert!(wed.today && !wed.future && week.days[3].future);
        // 7:00–11:00 is gap time (the task's 30 minutes included).
        assert_eq!((wed.gap_min, wed.used_min), (240, 30));
        assert_eq!(week.days[3].gap_min, 0);
    }
}
