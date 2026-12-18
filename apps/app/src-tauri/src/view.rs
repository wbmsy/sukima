//! View models: everything the frontend shows, already computed and formatted.
//! Times are local to the user's time zone setting.

use std::collections::HashMap;

use chrono::{DateTime, Datelike, NaiveDate, Utc};
use serde::Serialize;
use sukima_core::{CalendarRef, EntryKind, TaskStatus, Tz, Uuid, day_of, day_span, timeline};
use sukima_store::{Store, short_id};

use crate::AppError;

const WEEKDAYS: [&str; 7] = ["月", "火", "水", "木", "金", "土", "日"];
/// Color of sukima's own events when they have none.
pub const SUKIMA_COLOR: &str = "#4a90d9";

/// "12月11日（金）"
pub fn date_heading(day: NaiveDate) -> String {
    let wd = WEEKDAYS[day.weekday().num_days_from_monday() as usize];
    format!("{}月{}日（{wd}）", day.month(), day.day())
}

pub(crate) fn clock(t: DateTime<Utc>, tz: Tz) -> String {
    t.with_timezone(&tz).format("%H:%M").to_string()
}

/// "HH:MM", with 前日 / 翌 (or the date, further away) when `t` is not on `day`.
fn clock_on(t: DateTime<Utc>, day: NaiveDate, tz: Tz) -> String {
    let local = t.with_timezone(&tz);
    let time = local.format("%H:%M");
    match (local.date_naive() - day).num_days() {
        0 => time.to_string(),
        -1 => format!("前日 {time}"),
        1 => format!("翌 {time}"),
        _ => format!("{}/{} {time}", local.month(), local.day()),
    }
}

/// When an event over several days happens, and which of its days `day`
/// is: "12/18〜12/20（2/3日目）", or with the times for a timed one.
fn days_label(
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    all_day: bool,
    day: NaiveDate,
    tz: Tz,
) -> String {
    let (s, e) = (start.with_timezone(&tz), end.with_timezone(&tz));
    let first = s.date_naive();
    // An all-day event ends at midnight after its last day.
    let last = if all_day {
        e.date_naive().pred_opt().unwrap_or(first).max(first)
    } else {
        e.date_naive()
    };
    if first == last {
        return String::new();
    }
    let date = |d: NaiveDate| format!("{}/{}", d.month(), d.day());
    let range = if all_day {
        format!("{}〜{}", date(first), date(last))
    } else {
        format!(
            "{} {}〜{} {}",
            date(first),
            s.format("%H:%M"),
            date(last),
            e.format("%H:%M")
        )
    };
    let total = (last - first).num_days() + 1;
    let nth = (day - first).num_days() + 1;
    if (1..=total).contains(&nth) {
        format!("{range}（{nth}/{total}日目）")
    } else {
        range
    }
}

/// Whole minutes until `end` (rounded up: "あと1分" to the last second),
/// for what is happening now.
pub(crate) fn left(end: DateTime<Utc>, now: DateTime<Utc>, current: bool) -> Option<i64> {
    current.then(|| ((end - now).num_seconds() + 59).div_euclid(60))
}

/// A timed event this long is shown with the all-day ones (as calendars do).
const LONG_EVENT_HOURS: i64 = 24;

/// One row of the day's timeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Item {
    Event {
        id: Uuid,
        short_id: String,
        title: String,
        /// `sukima` or `google:<id>`.
        calendar: String,
        /// Calendar name for Google events, empty for sukima events.
        calendar_name: String,
        color: String,
        /// Its part of the day (it may start the day before or end the next).
        start: String,
        end: String,
        minutes: i64,
        /// "10:00〜11:00", or "前日 23:00〜01:00" past midnight.
        when: String,
        /// Happening now.
        current: bool,
        /// Minutes until it ends, when happening now.
        left_min: Option<i64>,
    },
    /// Time set aside for a task.
    Task {
        id: Uuid,
        title: String,
        start: String,
        end: String,
        minutes: i64,
        current: bool,
        left_min: Option<i64>,
        /// `scheduled`, `done` or `passed` (over without a report).
        status: TaskStatus,
    },
    /// Events (and tasks) that overlap in time, shown side by side.
    Group {
        /// From the first start to the last end.
        start: String,
        end: String,
        minutes: i64,
        /// One of the events is happening now.
        current: bool,
        /// Until the first of those happening now ends.
        left_min: Option<i64>,
        /// How many events side by side at most.
        columns: u32,
        events: Vec<Placed>,
    },
    Gap {
        /// Exact bounds, to ask for suggestions for this gap.
        start_at: DateTime<Utc>,
        end_at: DateTime<Utc>,
        start: String,
        end: String,
        minutes: i64,
        current: bool,
        left_min: Option<i64>,
        /// Already over.
        past: bool,
    },
}

/// An event in a [`Item::Group`]: its column (from 0) and how many minutes
/// after the group's start it begins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Placed {
    pub column: u32,
    pub offset_min: i64,
    /// An [`Item::Event`] or [`Item::Task`].
    #[serde(flatten)]
    pub event: Item,
}

/// Timed events that overlap one another, collected for one row.
#[derive(Default)]
struct Overlaps {
    events: Vec<(DateTime<Utc>, DateTime<Utc>, Item)>,
    end: Option<DateTime<Utc>>,
}

impl Overlaps {
    /// Whether an event starting at `start` overlaps the collected ones.
    fn overlaps(&self, start: DateTime<Utc>) -> bool {
        self.end.is_some_and(|end| start < end)
    }

    /// Adds a timed event or task: to the collected ones when it overlaps
    /// them, else after showing those.
    fn add(
        &mut self,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        item: Item,
        items: &mut Vec<Item>,
        tz: Tz,
    ) {
        if !self.overlaps(start) {
            self.flush(items, tz);
        }
        self.push(start, end, item);
    }

    fn push(&mut self, start: DateTime<Utc>, end: DateTime<Utc>, item: Item) {
        self.end = Some(self.end.map_or(end, |e| e.max(end)));
        self.events.push((start, end, item));
    }

    /// One event as it is, several as a group: each event takes the first
    /// column that is free by its start.
    fn flush(&mut self, items: &mut Vec<Item>, tz: Tz) {
        let events = std::mem::take(&mut self.events);
        let Some(end) = self.end.take() else {
            return;
        };
        if events.len() == 1 {
            items.extend(events.into_iter().map(|(_, _, item)| item));
            return;
        }
        let start = events.iter().map(|e| e.0).min().unwrap_or(end);
        let mut column_ends: Vec<DateTime<Utc>> = Vec::new();
        let mut current = false;
        let mut left_min: Option<i64> = None;
        let placed = events
            .into_iter()
            .map(|(s, e, event)| {
                let column = if let Some(c) = column_ends.iter().position(|free| *free <= s) {
                    column_ends[c] = e;
                    c
                } else {
                    column_ends.push(e);
                    column_ends.len() - 1
                };
                current |= matches!(
                    event,
                    Item::Event { current: true, .. } | Item::Task { current: true, .. }
                );
                if let Item::Event {
                    left_min: Some(l), ..
                }
                | Item::Task {
                    left_min: Some(l), ..
                } = &event
                {
                    left_min = Some(left_min.map_or(*l, |m| m.min(*l)));
                }
                Placed {
                    column: u32::try_from(column).unwrap_or(u32::MAX),
                    offset_min: (s - start).num_minutes(),
                    event,
                }
            })
            .collect();
        items.push(Item::Group {
            start: clock(start, tz),
            end: clock(end, tz),
            minutes: (end - start).num_minutes(),
            current,
            left_min,
            columns: u32::try_from(column_ends.len()).unwrap_or(u32::MAX),
            events: placed,
        });
    }
}

/// An all-day event, shown above the timeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AllDay {
    pub id: Uuid,
    pub short_id: String,
    pub title: String,
    pub calendar: String,
    pub calendar_name: String,
    pub color: String,
    /// For one over several days: "12/18〜12/20（2/3日目）" (with times when
    /// it is a long timed event); empty otherwise.
    pub when: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TodayView {
    pub date: NaiveDate,
    pub heading: String,
    pub is_today: bool,
    pub window_start: String,
    pub window_end: String,
    /// Where the timeline ends: the window's end, or later when something is
    /// scheduled after it.
    pub end: String,
    pub all_day: Vec<AllDay>,
    pub items: Vec<Item>,
    /// Sum of the gaps that are not over yet.
    pub free_minutes: i64,
}

/// Google calendar id → color.
pub fn calendar_colors(store: &Store) -> Result<HashMap<String, String>, AppError> {
    Ok(store
        .google_calendars()?
        .into_iter()
        .map(|c| (c.id, c.color))
        .collect())
}

/// The event's own color, else its calendar's, else sukima's.
pub fn event_color(
    calendar: &CalendarRef,
    own_color: &str,
    colors: &HashMap<String, String>,
) -> String {
    if !own_color.is_empty() {
        return own_color.to_owned();
    }
    calendar
        .google_id()
        .and_then(|id| colors.get(id))
        .filter(|c| !c.is_empty())
        .cloned()
        .unwrap_or_else(|| SUKIMA_COLOR.to_owned())
}

/// Google calendar id → (name, color).
fn calendars(store: &Store) -> Result<HashMap<String, (String, String)>, AppError> {
    Ok(store
        .google_calendars()?
        .into_iter()
        .map(|c| (c.id, (c.name, c.color)))
        .collect())
}

fn calendar_info(
    calendar: &CalendarRef,
    own_color: &str,
    calendars: &HashMap<String, (String, String)>,
) -> (String, String) {
    let (name, color) = match calendar {
        CalendarRef::Sukima => (String::new(), SUKIMA_COLOR.to_owned()),
        CalendarRef::Google(id) => calendars
            .get(id)
            .cloned()
            .unwrap_or_else(|| (id.clone(), String::new())),
    };
    let color = if own_color.is_empty() {
        if color.is_empty() {
            SUKIMA_COLOR.to_owned()
        } else {
            color
        }
    } else {
        own_color.to_owned()
    };
    (name, color)
}

/// A task's time on the timeline.
fn task_item(
    entry: &sukima_core::Entry,
    id: Uuid,
    title: String,
    tasks: &[sukima_core::Task],
    now: DateTime<Utc>,
    tz: Tz,
) -> Item {
    let status = tasks
        .iter()
        .find(|t| t.meta.id == id)
        .map_or(TaskStatus::Scheduled, |t| t.status(now, tz));
    Item::Task {
        id,
        title,
        start: clock(entry.start, tz),
        end: clock(entry.end, tz),
        minutes: (entry.end - entry.start).num_minutes(),
        current: entry.contains(now),
        left_min: left(entry.end, now, entry.contains(now)),
        status,
    }
}

// One pass over the timeline; splitting it would scatter the row building.
#[allow(clippy::too_many_lines)]
pub fn today(
    store: &Store,
    date: Option<NaiveDate>,
    now: DateTime<Utc>,
) -> Result<TodayView, AppError> {
    let settings = store.settings()?;
    let tz = settings.tz;
    let today = day_of(now, &settings)?;
    let day = date.unwrap_or(today);
    let events = store.day_events(day, &settings)?;
    let tasks = store.tasks()?;
    let t = timeline(day, &settings, &events, &tasks)?;
    let calendars = calendars(store)?;
    let span = day_span(day, &settings)?;

    let mut all_day = Vec::new();
    let mut items = Vec::new();
    let mut free_minutes = 0;
    let mut overlaps = Overlaps::default();
    let mut end = t.window_end;
    for entry in t.entries {
        let long = match entry.kind {
            EntryKind::Event { all_day, .. } => {
                all_day || (entry.end - entry.start).num_hours() >= LONG_EVENT_HOURS
            }
            _ => false,
        };
        // Timed rows show only their part of the day.
        let (shown_start, shown_end) = (entry.start.max(span.start()), entry.end.min(span.end()));
        if !long {
            end = end.max(shown_end);
        }
        let current = entry.start <= now && now < entry.end;
        match entry.kind {
            EntryKind::Event {
                id,
                calendar,
                title,
                all_day: is_all_day,
                color,
            } if long => {
                let (calendar_name, color) = calendar_info(&calendar, &color, &calendars);
                all_day.push(AllDay {
                    id,
                    short_id: short_id(id),
                    title,
                    calendar: calendar.to_string(),
                    calendar_name,
                    color,
                    when: days_label(entry.start, entry.end, is_all_day, day, tz),
                });
            }
            EntryKind::Event {
                id,
                calendar,
                title,
                color,
                ..
            } => {
                let (calendar_name, color) = calendar_info(&calendar, &color, &calendars);
                overlaps.add(
                    shown_start,
                    shown_end,
                    Item::Event {
                        id,
                        short_id: short_id(id),
                        title,
                        calendar: calendar.to_string(),
                        calendar_name,
                        color,
                        start: clock(shown_start, tz),
                        end: clock(shown_end, tz),
                        minutes: (shown_end - shown_start).num_minutes(),
                        when: format!(
                            "{}〜{}",
                            clock_on(entry.start, day, tz),
                            clock_on(entry.end, day, tz)
                        ),
                        current,
                        left_min: left(entry.end, now, current),
                    },
                    &mut items,
                    tz,
                );
            }
            EntryKind::Task { id, ref title } => {
                let item = task_item(&entry, id, title.clone(), &tasks, now, tz);
                overlaps.add(entry.start, entry.end, item, &mut items, tz);
            }
            EntryKind::Gap { minutes } => {
                overlaps.flush(&mut items, tz);
                let past = entry.end <= now;
                if !past {
                    free_minutes += (entry.end - entry.start.max(now)).num_minutes();
                }
                items.push(Item::Gap {
                    start_at: entry.start,
                    end_at: entry.end,
                    start: clock(entry.start, tz),
                    end: clock(entry.end, tz),
                    minutes,
                    current,
                    left_min: left(entry.end, now, current),
                    past,
                });
            }
        }
    }

    overlaps.flush(&mut items, tz);

    Ok(TodayView {
        date: day,
        heading: date_heading(day),
        is_today: day == today,
        window_start: clock(t.window_start, tz),
        window_end: clock(t.window_end, tz),
        end: clock(end, tz),
        all_day,
        items,
        free_minutes,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use chrono::{TimeDelta, TimeZone};
    use sukima_core::Event;

    use super::*;

    fn at(h: u32, m: u32) -> DateTime<Utc> {
        Tz::Asia__Tokyo
            .with_ymd_and_hms(2026, 12, 11, h, m, 0)
            .unwrap()
            .to_utc()
    }

    fn add(
        store: &mut Store,
        title: &str,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        all_day: bool,
    ) {
        let mut e = Event {
            meta: store.new_meta(at(6, 0)),
            calendar: CalendarRef::Sukima,
            title: title.into(),
            start,
            end,
            all_day,
            color: String::new(),
            notes: String::new(),
        };
        store.save_event(&mut e, at(6, 0)).unwrap();
    }

    #[test]
    fn events_over_midnight_and_several_days() {
        let mut store = crate::test_store();
        let day = |d: u32, h: u32| {
            Tz::Asia__Tokyo
                .with_ymd_and_hms(2026, 12, d, h, 0, 0)
                .unwrap()
                .to_utc()
        };
        // From the night before to 02:00; a trip of three days; a camp
        // (all-day) of two.
        add(&mut store, "夜行バス", day(10, 23), day(11, 2), false);
        add(&mut store, "旅行", day(10, 10), day(12, 18), false);
        add(&mut store, "合宿", day(11, 0), day(13, 0), true);
        let date = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
        let v = today(&store, Some(date), at(6, 0)).unwrap();

        let long: Vec<(&str, &str)> = v
            .all_day
            .iter()
            .map(|e| (e.title.as_str(), e.when.as_str()))
            .collect();
        assert_eq!(
            long,
            [
                ("合宿", "12/11〜12/12（1/2日目）"),
                ("旅行", "12/10 10:00〜12/12 18:00（2/3日目）"),
            ]
        );
        let Item::Event {
            title,
            start,
            minutes,
            when,
            ..
        } = &v.items[0]
        else {
            panic!("{:?}", v.items[0]);
        };
        assert_eq!(
            (title.as_str(), start.as_str(), *minutes, when.as_str()),
            ("夜行バス", "00:00", 120, "前日 23:00〜02:00")
        );

        // The day before: the bus runs to the next day.
        let v = today(&store, date.pred_opt(), at(6, 0)).unwrap();
        let bus = v.items.iter().find_map(|i| match i {
            Item::Event {
                title,
                when,
                minutes,
                ..
            } if title == "夜行バス" => Some((when.clone(), *minutes)),
            _ => None,
        });
        assert_eq!(bus, Some(("23:00〜翌 02:00".to_owned(), 60)));
        assert_eq!(v.end, "00:00");
    }

    #[test]
    fn events_outside_the_window_are_shown() {
        let mut store = crate::test_store();
        add(&mut store, "早朝", at(5, 0), at(6, 0), false);
        add(&mut store, "夜更かし", at(23, 45), at(23, 59), false);
        let v = today(&store, None, at(10, 30)).unwrap();
        let titles: Vec<&str> = v
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Event { title, .. } => Some(title.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(titles, ["早朝", "夜更かし"]);
        assert_eq!(v.window_end, "23:30");
        assert_eq!(v.end, "23:59");

        let empty = today(&crate::test_store(), None, at(10, 30)).unwrap();
        assert_eq!(empty.end, "23:30");
    }

    #[test]
    fn today_view_lists_events_gaps_and_all_day() {
        let mut store = Store::open_in_memory().unwrap();
        add(&mut store, "会議", at(10, 0), at(11, 0), false);
        add(
            &mut store,
            "休み",
            at(0, 0),
            at(0, 0) + TimeDelta::days(1),
            true,
        );
        let v = today(&store, None, at(10, 30)).unwrap();

        assert_eq!(v.heading, "12月11日（金）");
        assert!(v.is_today);
        assert_eq!(
            (v.window_start.as_str(), v.window_end.as_str()),
            ("07:00", "23:30")
        );
        assert_eq!(v.all_day.len(), 1);
        assert_eq!(v.all_day[0].title, "休み");
        assert_eq!(v.items.len(), 3);
        match &v.items[1] {
            Item::Event {
                title,
                current,
                color,
                calendar_name,
                ..
            } => {
                assert_eq!(title, "会議");
                assert!(current);
                assert_eq!(color, SUKIMA_COLOR);
                assert_eq!(calendar_name, "");
            }
            other => panic!("{other:?}"),
        }
        match &v.items[0] {
            Item::Gap { past, start, .. } => {
                assert!(past);
                assert_eq!(start, "07:00");
            }
            other => panic!("{other:?}"),
        }
        // 11:05–23:30 is still ahead.
        assert_eq!(v.free_minutes, 745);

        let json = serde_json::to_value(&v).unwrap();
        assert_eq!(json["items"][0]["kind"], "gap");
        assert_eq!(json["items"][1]["kind"], "event");
    }

    #[test]
    fn overlapping_events_are_side_by_side() {
        let mut store = Store::open_in_memory().unwrap();
        // A 10:00–12:00, B 10:30–11:00, C 11:00–11:30 (C fits under B),
        // then D 13:00–14:00 alone.
        add(&mut store, "A", at(10, 0), at(12, 0), false);
        add(&mut store, "B", at(10, 30), at(11, 0), false);
        add(&mut store, "C", at(11, 0), at(11, 30), false);
        add(&mut store, "D", at(13, 0), at(14, 0), false);
        let v = today(&store, None, at(10, 45)).unwrap();
        let kinds: Vec<&str> = v
            .items
            .iter()
            .map(|i| match i {
                Item::Event { .. } => "event",
                Item::Group { .. } => "group",
                Item::Task { .. } => "task",
                Item::Gap { .. } => "gap",
            })
            .collect();
        assert_eq!(kinds, vec!["gap", "group", "gap", "event", "gap"]);
        let Item::Group {
            start,
            end,
            minutes,
            current,
            left_min,
            columns,
            events,
        } = &v.items[1]
        else {
            panic!("{:?}", v.items[1]);
        };
        assert_eq!(
            (start.as_str(), end.as_str(), *minutes),
            ("10:00", "12:00", 120)
        );
        assert!(current);
        // A (to 12:00) and B (to 11:00) are on at 10:45: B ends first.
        assert_eq!(*left_min, Some(15));
        assert_eq!(*columns, 2);
        let placed: Vec<(u32, i64)> = events.iter().map(|p| (p.column, p.offset_min)).collect();
        assert_eq!(placed, vec![(0, 0), (1, 30), (1, 60)]);

        let json = serde_json::to_value(&v.items[1]).unwrap();
        assert_eq!(json["kind"], "group");
        assert_eq!(json["events"][1]["kind"], "event");
        assert_eq!(json["events"][1]["title"], "B");
        assert_eq!(json["events"][1]["column"], 1);
    }

    #[test]
    fn another_day_is_not_today() {
        let store = Store::open_in_memory().unwrap();
        let tomorrow = NaiveDate::from_ymd_opt(2026, 12, 12).unwrap();
        let v = today(&store, Some(tomorrow), at(10, 30)).unwrap();
        assert!(!v.is_today);
        assert_eq!(v.free_minutes, 990);
    }
}
