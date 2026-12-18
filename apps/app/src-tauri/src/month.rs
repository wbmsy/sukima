//! The month view: a 6×7 grid (Sunday first) with each day's events and
//! free time. The Android widget (Phase 6) shows the same data.

use std::collections::HashMap;

use chrono::{DateTime, Datelike, Days, Months, NaiveDate, Utc};
use serde::Serialize;
use sukima_core::{Event, day_of, day_span, gaps_for_day};
use sukima_store::Store;

use crate::AppError;
use crate::view::{calendar_colors, event_color};

/// Events listed per day; the rest are counted in `more`.
const SHOWN_PER_DAY: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DayEvent {
    pub title: String,
    pub color: String,
    pub all_day: bool,
    /// For a bar over several days, which part of it this day is.
    pub part: Part,
    /// Whether to write the title (a bar shows it on its first day and at
    /// the start of each week).
    pub label: bool,
}

/// A day's piece of an event. Bars (all-day events of several days, timed
/// ones of a day or more) keep the same row on each day of a week.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    /// Only on this day.
    Single,
    /// Begins here and goes on.
    Start,
    Middle,
    End,
    /// No event: keeps a bar's row free below it.
    Blank,
}

impl DayEvent {
    fn blank() -> Self {
        Self {
            title: String::new(),
            color: String::new(),
            all_day: false,
            part: Part::Blank,
            label: false,
        }
    }
}

/// A timed event this long is a bar, as an all-day event of several days.
fn is_bar(e: &Event) -> bool {
    is_long(e.start, e.end, e.all_day)
}

/// [`is_bar`] from the bounds alone.
pub(crate) fn is_long(start: DateTime<Utc>, end: DateTime<Utc>, all_day: bool) -> bool {
    let length = end - start;
    if all_day {
        length > chrono::TimeDelta::hours(25)
    } else {
        length >= chrono::TimeDelta::hours(24)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DayCell {
    pub date: NaiveDate,
    pub day: u32,
    /// Part of the shown month (not the leading/trailing days).
    pub in_month: bool,
    pub is_today: bool,
    /// 0 = Sunday … 6 = Saturday.
    pub weekday: u32,
    pub events: Vec<DayEvent>,
    pub more: usize,
    /// Total length of the day's gaps.
    pub free_minutes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MonthView {
    pub year: i32,
    pub month: u32,
    /// "2026年12月"
    pub title: String,
    pub prev_year: i32,
    pub prev_month: u32,
    pub next_year: i32,
    pub next_month: u32,
    /// Six weeks of seven days.
    pub weeks: Vec<Vec<DayCell>>,
}

fn out_of_range() -> AppError {
    AppError::new("日付が範囲外です")
}

/// `year`/`month` default to the month of today.
pub fn month(
    store: &Store,
    year: Option<i32>,
    month: Option<u32>,
    now: DateTime<Utc>,
) -> Result<MonthView, AppError> {
    let settings = store.settings()?;
    let today = day_of(now, &settings)?;
    let first = NaiveDate::from_ymd_opt(
        year.unwrap_or(today.year()),
        month.unwrap_or(today.month()),
        1,
    )
    .ok_or_else(out_of_range)?;
    let grid_start = first
        .checked_sub_days(Days::new(u64::from(first.weekday().num_days_from_sunday())))
        .ok_or_else(out_of_range)?;
    let grid_end = grid_start
        .checked_add_days(Days::new(41))
        .ok_or_else(out_of_range)?;

    let from = day_span(grid_start, &settings)?.start();
    let to = day_span(grid_end, &settings)?.end();
    let pad = chrono::TimeDelta::minutes(i64::from(settings.buffer_min));
    let events = store.events_between(from - pad, to + pad)?;
    let colors = calendar_colors(store)?;
    // Time set aside for tasks is busy too.
    let tasks: Vec<sukima_core::Task> = store
        .tasks()?
        .into_iter()
        .filter(|t| t.scheduled.is_some_and(|s| s.start < to && from < s.end))
        .collect();

    let mut weeks = Vec::with_capacity(6);
    let mut day = grid_start;
    for _ in 0..6 {
        let mut spans = Vec::with_capacity(7);
        for i in 0..7 {
            let d = day
                .checked_add_days(Days::new(i))
                .ok_or_else(out_of_range)?;
            spans.push((d, day_span(d, &settings)?));
        }
        let mut lanes = bar_lanes(&spans, &events, &colors).into_iter();
        let mut week = Vec::with_capacity(7);
        for _ in 0..7 {
            let bars = lanes.next().unwrap_or_default();
            week.push(cell(
                day, first, today, &settings, &events, &tasks, &colors, bars,
            )?);
            day = day.succ_opt().ok_or_else(out_of_range)?;
        }
        weeks.push(week);
    }
    let (prev_year, prev_month) =
        shift(first.year(), first.month(), -1).ok_or_else(out_of_range)?;
    let (next_year, next_month) = shift(first.year(), first.month(), 1).ok_or_else(out_of_range)?;
    Ok(MonthView {
        year: first.year(),
        month: first.month(),
        title: format!("{}年{}月", first.year(), first.month()),
        prev_year,
        prev_month,
        next_year,
        next_month,
        weeks,
    })
}

/// The bars of a week, per day: each bar takes the first row that is free
/// on all its days of the week, earlier and longer ones first.
pub(crate) fn bar_lanes(
    week: &[(NaiveDate, sukima_core::Interval)],
    events: &[Event],
    colors: &HashMap<String, String>,
) -> Vec<Vec<DayEvent>> {
    let touches =
        |e: &Event, span: &sukima_core::Interval| e.start < span.end() && span.start() < e.end;
    let mut bars: Vec<&Event> = events
        .iter()
        .filter(|e| is_bar(e) && week.iter().any(|(_, span)| touches(e, span)))
        .collect();
    bars.sort_by_key(|e| (e.start, std::cmp::Reverse(e.end)));
    let mut days: Vec<Vec<Option<DayEvent>>> = vec![Vec::new(); week.len()];
    for e in bars {
        let covered: Vec<usize> = (0..week.len())
            .filter(|&i| touches(e, &week[i].1))
            .collect();
        // A free row exists by the number of rows in use.
        let rows = days.iter().map(Vec::len).max().unwrap_or(0);
        let lane = (0..=rows)
            .find(|&l| {
                covered
                    .iter()
                    .all(|&i| days[i].get(l).is_none_or(Option::is_none))
            })
            .unwrap_or(rows);
        for (n, &i) in covered.iter().enumerate() {
            let span = &week[i].1;
            let part = match (e.start < span.start(), span.end() < e.end) {
                (false, false) => Part::Single,
                (false, true) => Part::Start,
                (true, true) => Part::Middle,
                (true, false) => Part::End,
            };
            if days[i].len() <= lane {
                days[i].resize(lane + 1, None);
            }
            days[i][lane] = Some(DayEvent {
                title: e.title.clone(),
                color: event_color(&e.calendar, &e.color, colors),
                all_day: e.all_day,
                part,
                label: n == 0,
            });
        }
    }
    days.into_iter()
        .map(|lanes| {
            lanes
                .into_iter()
                .map(|l| l.unwrap_or_else(DayEvent::blank))
                .collect()
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn cell(
    day: NaiveDate,
    first: NaiveDate,
    today: NaiveDate,
    settings: &sukima_core::Settings,
    events: &[Event],
    tasks: &[sukima_core::Task],
    colors: &HashMap<String, String>,
    bars: Vec<DayEvent>,
) -> Result<DayCell, AppError> {
    let span = day_span(day, settings)?;
    let pad = chrono::TimeDelta::minutes(i64::from(settings.buffer_min));
    let near: Vec<Event> = events
        .iter()
        .filter(|e| e.start < span.end() + pad && span.start() - pad < e.end)
        .cloned()
        .collect();
    let free_minutes = gaps_for_day(day, settings, &near, tasks)?
        .into_iter()
        .map(sukima_core::Gap::minutes)
        .sum();
    // Listed: events that touch the day's span itself (not just the padding),
    // all-day events first.
    // Bars first (in their rows), then the day's own events.
    let mut listed: Vec<&Event> = near
        .iter()
        .filter(|e| !is_bar(e))
        .filter(|e| e.start < span.end() && span.start() < e.end || e.start == e.end)
        .collect();
    listed.sort_by_key(|e| (!e.all_day, e.start));
    let total = bars.iter().filter(|b| b.part != Part::Blank).count() + listed.len();
    let mut shown: Vec<DayEvent> = bars;
    shown.extend(listed.iter().map(|e| DayEvent {
        title: e.title.clone(),
        color: event_color(&e.calendar, &e.color, colors),
        all_day: e.all_day,
        part: Part::Single,
        label: true,
    }));
    shown.truncate(SHOWN_PER_DAY);
    while shown.last().is_some_and(|e| e.part == Part::Blank) {
        shown.pop();
    }
    let more = total - shown.iter().filter(|e| e.part != Part::Blank).count();
    Ok(DayCell {
        date: day,
        day: day.day(),
        in_month: day.month() == first.month() && day.year() == first.year(),
        is_today: day == today,
        weekday: day.weekday().num_days_from_sunday(),
        events: shown,
        more,
        free_minutes,
    })
}

/// Next or previous month of `year`/`month`.
pub(crate) fn shift(year: i32, month: u32, delta: i32) -> Option<(i32, u32)> {
    let first = NaiveDate::from_ymd_opt(year, month, 1)?;
    let moved = if delta >= 0 {
        first.checked_add_months(Months::new(delta.unsigned_abs()))?
    } else {
        first.checked_sub_months(Months::new(delta.unsigned_abs()))?
    };
    Some((moved.year(), moved.month()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use chrono::TimeZone;
    use sukima_core::{CalendarRef, Tz};

    use super::*;

    fn at(d: u32, h: u32) -> DateTime<Utc> {
        Tz::Asia__Tokyo
            .with_ymd_and_hms(2026, 12, d, h, 0, 0)
            .unwrap()
            .to_utc()
    }

    #[test]
    fn grid_starts_on_sunday_and_marks_today() {
        let mut store = Store::open_in_memory().unwrap();
        for (title, d, h) in [("A", 11, 10), ("B", 11, 12), ("C", 11, 14), ("D", 11, 16)] {
            let mut e = Event {
                meta: store.new_meta(at(1, 0)),
                calendar: CalendarRef::Sukima,
                title: title.into(),
                start: at(d, h),
                end: at(d, h + 1),
                all_day: false,
                color: String::new(),
                notes: String::new(),
            };
            store.save_event(&mut e, at(1, 0)).unwrap();
        }
        let v = month(&store, None, None, at(11, 9)).unwrap();
        assert_eq!(v.title, "2026年12月");
        assert_eq!(v.weeks.len(), 6);
        // 2026-12-01 is a Tuesday: the grid starts on Sunday 11-29.
        let first = &v.weeks[0][0];
        assert_eq!(first.date.to_string(), "2026-11-29");
        assert_eq!(first.weekday, 0);
        assert!(!first.in_month);

        let day11 = v.weeks.iter().flatten().find(|c| c.is_today).unwrap();
        assert_eq!(day11.day, 11);
        assert_eq!(day11.events.len(), 3);
        assert_eq!(day11.more, 1);
        assert_eq!(day11.events[0].title, "A");
        // 990 minutes of window minus 4 hours of events and their buffers.
        assert_eq!(day11.free_minutes, 990 - 4 * 60 - 4 * 10);
        let empty = v.weeks.iter().flatten().find(|c| c.day == 12).unwrap();
        assert_eq!(empty.free_minutes, 990);
    }

    #[test]
    fn events_over_several_days_are_bars_in_one_row() {
        let mut store = Store::open_in_memory().unwrap();
        let mut add = |title: &str, start, end, all_day| {
            let mut e = Event {
                meta: store.new_meta(at(1, 0)),
                calendar: CalendarRef::Sukima,
                title: title.into(),
                start,
                end,
                all_day,
                color: String::new(),
                notes: String::new(),
            };
            store.save_event(&mut e, at(1, 0)).unwrap();
        };
        // Thursday 10th to Monday 14th (all-day), over the weekend's line;
        // a timed trip from Friday 11th 10:00 to Saturday 12th 18:00; one
        // event on Saturday.
        add("合宿", at(10, 0), at(15, 0), true);
        add("旅行", at(11, 10), at(12, 18), false);
        add("買い物", at(12, 9), at(12, 10), false);
        let v = month(&store, None, None, at(11, 9)).unwrap();
        let day = |d: u32| {
            v.weeks
                .iter()
                .flatten()
                .find(|c| c.in_month && c.day == d)
                .unwrap()
        };
        let parts = |d: u32| -> Vec<(String, Part, bool)> {
            day(d)
                .events
                .iter()
                .map(|e| (e.title.clone(), e.part, e.label))
                .collect()
        };
        let p = |t: &str, part, label| (t.to_owned(), part, label);
        assert_eq!(parts(10), [p("合宿", Part::Start, true)]);
        assert_eq!(
            parts(11),
            [p("合宿", Part::Middle, false), p("旅行", Part::Start, true)]
        );
        assert_eq!(
            parts(12),
            [
                p("合宿", Part::Middle, false),
                p("旅行", Part::End, false),
                p("買い物", Part::Single, true)
            ]
        );
        // A new week: the title again.
        assert_eq!(parts(13), [p("合宿", Part::Middle, true)]);
        assert_eq!(parts(14), [p("合宿", Part::End, false)]);
        assert_eq!(day(15).events, []);
        assert_eq!(day(12).more, 0);
    }

    #[test]
    fn a_bar_keeps_its_row_above_a_gap() {
        let mut store = Store::open_in_memory().unwrap();
        let mut add = |title: &str, start, end| {
            let mut e = Event {
                meta: store.new_meta(at(1, 0)),
                calendar: CalendarRef::Sukima,
                title: title.into(),
                start,
                end,
                all_day: true,
                color: String::new(),
                notes: String::new(),
            };
            store.save_event(&mut e, at(1, 0)).unwrap();
        };
        // Row 0: 7th–8th; row 1: 8th–10th. On the 9th row 0 is free but
        // the second bar stays in row 1.
        add("A", at(7, 0), at(9, 0));
        add("B", at(8, 0), at(11, 0));
        let v = month(&store, None, None, at(11, 9)).unwrap();
        let day9 = v
            .weeks
            .iter()
            .flatten()
            .find(|c| c.in_month && c.day == 9)
            .unwrap();
        let parts: Vec<Part> = day9.events.iter().map(|e| e.part).collect();
        assert_eq!(parts, [Part::Blank, Part::Middle]);
        assert_eq!(day9.more, 0);
    }

    #[test]
    fn shifting_months_wraps_years() {
        assert_eq!(shift(2026, 12, 1), Some((2027, 1)));
        assert_eq!(shift(2026, 1, -1), Some((2025, 12)));
    }
}
