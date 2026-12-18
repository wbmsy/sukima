//! Adding a school timetable as sukima events in one go (an input aid: the
//! lessons become plain events, edited and deleted one by one).

use chrono::{DateTime, NaiveDate, Utc};
use sukima_core::{Class, Period, Settings, lessons};

use crate::edit::{NewEvent, When, rejected};
use crate::{Result, Store};

/// The longest range added at once.
const MAX_DAYS: i64 = 366;

/// A timetable and the days to put it on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timetable {
    /// First and last day (both included).
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub periods: Vec<Period>,
    pub classes: Vec<Class>,
}

impl Store {
    /// Adds every lesson of the timetable to the sukima calendar and returns
    /// how many. With `dry_run`, only counts them.
    pub fn add_timetable(
        &mut self,
        plan: &Timetable,
        settings: &Settings,
        now: DateTime<Utc>,
        dry_run: bool,
    ) -> Result<usize> {
        let Timetable {
            from,
            to,
            periods,
            classes,
        } = plan;
        let (from, to) = (*from, *to);
        if to < from {
            return Err(rejected("終了日は開始日と同じか、それより後にしてください"));
        }
        if (to - from).num_days() >= MAX_DAYS {
            return Err(rejected("期間は1年以内にしてください"));
        }
        for c in classes.iter().filter(|c| !c.title.trim().is_empty()) {
            let n = c.period + 1;
            match periods.get(c.period) {
                None => return Err(rejected(format!("{n}限の時間がありません"))),
                Some(p) if p.start >= p.end => {
                    return Err(rejected(format!(
                        "{n}限の時間を入れてください（開始は終了より前に）"
                    )));
                }
                Some(_) => {}
            }
        }
        let all = lessons(from, to, periods, classes);
        if all.is_empty() {
            return Err(rejected(
                "追加する授業がありません。期間と授業名を確かめてください",
            ));
        }
        if dry_run {
            return Ok(all.len());
        }
        for l in &all {
            self.add_event(
                NewEvent {
                    title: l.title.clone(),
                    calendar: Some("sukima".to_owned()),
                    when: When::Timed {
                        date: l.date,
                        start: l.start,
                        end: l.end,
                    },
                    color: String::new(),
                    notes: String::new(),
                },
                settings,
                now,
            )?;
        }
        Ok(all.len())
    }
}
