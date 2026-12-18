//! The student page: adding a timetable as sukima events in one go.

use chrono::{DateTime, NaiveDate, NaiveTime, Utc, Weekday};
use serde::Deserialize;
use sukima_core::{Class, Period};
use sukima_store::{Store, Timetable};

use crate::AppError;

/// One period's times as typed ("HH:MM"; both empty when not used).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PeriodInput {
    pub start: String,
    pub end: String,
}

/// A class name in the grid.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ClassInput {
    /// 0 is Monday.
    pub weekday: u8,
    /// 0 is the first period.
    pub period: usize,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TimetableInput {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub periods: Vec<PeriodInput>,
    pub classes: Vec<ClassInput>,
}

/// Checks every period that has anything typed, used by a class or not.
fn period(n: usize, p: &PeriodInput) -> Result<Period, AppError> {
    if p.start.trim().is_empty() && p.end.trim().is_empty() {
        // Not used: classes in it are refused by the store.
        return Ok(Period {
            start: NaiveTime::MIN,
            end: NaiveTime::MIN,
        });
    }
    let parse = |s: &str, which: &str| {
        if s.trim().is_empty() {
            return Err(AppError::new(format!(
                "{n}限の{which}の時刻を入れてください"
            )));
        }
        sukima_core::parse_hm(s).ok_or_else(|| {
            AppError::new(format!(
                "{n}限の{which}「{}」は時刻として正しくありません（00:00〜23:59）",
                s.trim()
            ))
        })
    };
    let (start, end) = (parse(&p.start, "開始")?, parse(&p.end, "終了")?);
    if start >= end {
        return Err(AppError::new(format!(
            "{n}限の終了（{}）は開始（{}）より後にしてください",
            end.format("%H:%M"),
            start.format("%H:%M")
        )));
    }
    Ok(Period { start, end })
}

fn weekday(n: u8) -> Result<Weekday, AppError> {
    Weekday::try_from(n).map_err(|_| AppError::new("曜日が正しくありません"))
}

/// Adds the lessons (or with `dry_run` only counts them).
pub fn add(
    store: &mut Store,
    input: TimetableInput,
    now: DateTime<Utc>,
    dry_run: bool,
) -> Result<usize, AppError> {
    let periods = input
        .periods
        .iter()
        .enumerate()
        .map(|(i, p)| period(i + 1, p))
        .collect::<Result<Vec<_>, _>>()?;
    let classes = input
        .classes
        .into_iter()
        .filter(|c| !c.title.trim().is_empty())
        .map(|c| {
            Ok(Class {
                weekday: weekday(c.weekday)?,
                period: c.period,
                title: c.title,
            })
        })
        .collect::<Result<Vec<_>, AppError>>()?;
    let plan = Timetable {
        from: input.from,
        to: input.to,
        periods,
        classes,
    };
    let settings = store.settings()?;
    Ok(store.add_timetable(&plan, &settings, now, dry_run)?)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn input() -> TimetableInput {
        TimetableInput {
            from: NaiveDate::from_ymd_opt(2027, 4, 5).unwrap(),
            to: NaiveDate::from_ymd_opt(2027, 4, 11).unwrap(),
            periods: vec![
                PeriodInput {
                    start: "9:00".into(),
                    end: "10:30".into(),
                },
                PeriodInput {
                    start: String::new(),
                    end: String::new(),
                },
            ],
            classes: vec![
                ClassInput {
                    weekday: 0,
                    period: 0,
                    title: "数学".into(),
                },
                ClassInput {
                    weekday: 4,
                    period: 1,
                    title: String::new(),
                },
            ],
        }
    }

    #[test]
    fn counts_then_adds() {
        let mut store = Store::open_in_memory().unwrap();
        let now = Utc::now();
        assert_eq!(add(&mut store, input(), now, true).unwrap(), 1);
        assert_eq!(add(&mut store, input(), now, false).unwrap(), 1);
    }

    #[test]
    fn bad_input_is_explained() {
        let mut store = Store::open_in_memory().unwrap();
        let mut bad = input();
        bad.periods[0].end = "10時半".into();
        let e = add(&mut store, bad, Utc::now(), true).unwrap_err();
        assert!(e.message.contains("1限の終了「10時半」"), "{}", e.message);
        // Impossible times, even in a period without classes.
        for (start, end, want) in [
            ("25:00", "26:00", "時刻として正しくありません"),
            ("9:75", "10:30", "時刻として正しくありません"),
            ("10:30", "9:00", "後にしてください"),
            ("10:30", "", "終了の時刻を入れてください"),
        ] {
            let mut bad = input();
            bad.periods[1].start = start.into();
            bad.periods[1].end = end.into();
            let e = add(&mut store, bad, Utc::now(), true).unwrap_err();
            assert!(
                e.message.contains("2限") && e.message.contains(want),
                "{}",
                e.message
            );
        }
        // What a phone keyboard without ":" gives is fine.
        let mut ok = input();
        ok.periods[0].start = "900".into();
        ok.periods[0].end = "１０３０".into();
        assert_eq!(add(&mut store, ok, Utc::now(), true).unwrap(), 1);
        let mut bad = input();
        bad.classes[1].title = "英語".into();
        let e = add(&mut store, bad, Utc::now(), true).unwrap_err();
        assert!(e.message.contains("2限の時間"), "{}", e.message);
    }
}
