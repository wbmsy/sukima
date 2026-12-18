//! The week view: seven days (Sunday first) side by side on one time
//! scale, with events, time for tasks and gaps placed by the minute.
//! Shown in the month tab.

use chrono::{DateTime, Datelike, Days, NaiveDate, NaiveTime, Utc};
use serde::Serialize;
use sukima_core::{EntryKind, Event, TaskStatus, Tz, Uuid, day_of, day_span, timeline};
use sukima_store::Store;

use crate::AppError;
use crate::month::{DayEvent, Part, bar_lanes, is_long};
use crate::view::{Item, calendar_colors, clock, event_color, left};

/// Something placed on a day's column. Times are minutes from the top of
/// the scale ([`WeekView::from_min`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Block {
    /// `event` or `task`.
    pub kind: &'static str,
    pub id: Uuid,
    pub title: String,
    pub color: String,
    pub top: i64,
    pub height: i64,
    /// Side by side with overlapping ones: its column of `columns`.
    pub column: u32,
    pub columns: u32,
    /// A task done or over.
    pub done: bool,
    /// "10:00〜11:00"
    pub range: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WeekGap {
    pub top: i64,
    pub height: i64,
    /// An [`Item::Gap`], to ask for suggestions as from the day view.
    pub gap: Item,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WeekDay {
    pub date: NaiveDate,
    pub day: u32,
    /// 0 = Sunday … 6 = Saturday.
    pub weekday: u32,
    pub is_today: bool,
    /// All-day events and those of a day or more (bars keep their row
    /// across the week, as in the month).
    pub all_day: Vec<DayEvent>,
    pub blocks: Vec<Block>,
    pub gaps: Vec<WeekGap>,
    /// Gaps not over yet.
    pub free_minutes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hour {
    /// "9"
    pub label: String,
    pub top: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WeekView {
    /// The Sunday.
    pub start: NaiveDate,
    /// "2026年12月13日〜19日", "2026年12月27日〜1月2日"
    pub title: String,
    pub prev: NaiveDate,
    pub next: NaiveDate,
    /// The month to show when switching to the month view.
    pub year: i32,
    pub month: u32,
    pub has_today: bool,
    /// The scale: minutes after midnight at the top, and its length.
    pub from_min: i64,
    pub length_min: i64,
    pub hours: Vec<Hour>,
    pub days: Vec<WeekDay>,
    /// Where now is on today's column.
    pub now_top: Option<i64>,
}

fn out_of_range() -> AppError {
    AppError::new("日付が範囲外です")
}

/// Minutes from the local midnight that begins `day` (over 1440 the next day).
fn minute_of(t: DateTime<Utc>, day: NaiveDate, tz: Tz) -> i64 {
    (t.with_timezone(&tz).naive_local() - day.and_time(NaiveTime::MIN)).num_minutes()
}

/// A timed thing of one day before it is laid out.
struct Raw {
    kind: &'static str,
    id: Uuid,
    title: String,
    color: String,
    start: i64,
    end: i64,
    done: bool,
    range: String,
}

/// The week holding `date` (today's when omitted).
// One pass per day over the timeline, as the day view.
#[allow(clippy::too_many_lines)]
pub fn week(
    store: &Store,
    date: Option<NaiveDate>,
    now: DateTime<Utc>,
) -> Result<WeekView, AppError> {
    let settings = store.settings()?;
    let tz = settings.tz;
    let today = day_of(now, &settings)?;
    let any = date.unwrap_or(today);
    let start = any
        .checked_sub_days(Days::new(u64::from(any.weekday().num_days_from_sunday())))
        .ok_or_else(out_of_range)?;
    let dates: Vec<NaiveDate> = (0..7)
        .map(|i| start.checked_add_days(Days::new(i)))
        .collect::<Option<_>>()
        .ok_or_else(out_of_range)?;
    let spans: Vec<_> = dates
        .iter()
        .map(|&d| Ok((d, day_span(d, &settings)?)))
        .collect::<Result<_, AppError>>()?;
    let from = spans[0].1.start();
    let to = spans[6].1.end();
    let pad = chrono::TimeDelta::minutes(i64::from(settings.buffer_min));
    let events = store.events_between(from - pad, to + pad)?;
    let tasks = store.tasks()?;
    let colors = calendar_colors(store)?;
    let mut lanes = bar_lanes(&spans, &events, &colors).into_iter();

    let mut lo = i64::MAX;
    let mut hi = i64::MIN;
    let mut days = Vec::with_capacity(7);
    for (day, span) in &spans {
        let near: Vec<Event> = events
            .iter()
            .filter(|e| e.start < span.end() + pad && span.start() - pad < e.end)
            .cloned()
            .collect();
        let t = timeline(*day, &settings, &near, &tasks)?;
        lo = lo.min(minute_of(t.window_start, *day, tz));
        hi = hi.max(minute_of(t.window_end, *day, tz));
        let mut all_day = lanes.next().unwrap_or_default();
        let mut raws = Vec::new();
        let mut gaps = Vec::new();
        let mut free_minutes = 0;
        for entry in t.entries {
            let (s, e) = (entry.start.max(span.start()), entry.end.min(span.end()));
            match entry.kind {
                EntryKind::Event {
                    calendar,
                    title,
                    all_day: is_all_day,
                    color,
                    ..
                } if is_all_day || (entry.end - entry.start).num_hours() >= 24 => {
                    // Bars are in their lanes already.
                    if !is_long(entry.start, entry.end, is_all_day) {
                        all_day.push(DayEvent {
                            title,
                            color: event_color(&calendar, &color, &colors),
                            all_day: true,
                            part: Part::Single,
                            label: true,
                        });
                    }
                }
                EntryKind::Event {
                    id,
                    calendar,
                    title,
                    color,
                    ..
                } => raws.push(Raw {
                    kind: "event",
                    id,
                    title,
                    color: event_color(&calendar, &color, &colors),
                    start: minute_of(s, *day, tz),
                    end: minute_of(e, *day, tz),
                    done: false,
                    range: format!("{}〜{}", clock(s, tz), clock(e, tz)),
                }),
                EntryKind::Task { id, title } => {
                    let status = tasks
                        .iter()
                        .find(|t| t.meta.id == id)
                        .map_or(TaskStatus::Scheduled, |t| t.status(now, tz));
                    raws.push(Raw {
                        kind: "task",
                        id,
                        title,
                        color: String::new(),
                        start: minute_of(s, *day, tz),
                        end: minute_of(e, *day, tz),
                        done: status != TaskStatus::Scheduled,
                        range: format!("{}〜{}", clock(s, tz), clock(e, tz)),
                    });
                }
                EntryKind::Gap { minutes } => {
                    let past = entry.end <= now;
                    if !past {
                        free_minutes += (entry.end - entry.start.max(now)).num_minutes();
                    }
                    let current = entry.contains(now);
                    gaps.push((
                        minute_of(entry.start, *day, tz),
                        minute_of(entry.end, *day, tz),
                        Item::Gap {
                            start_at: entry.start,
                            end_at: entry.end,
                            start: clock(entry.start, tz),
                            end: clock(entry.end, tz),
                            minutes,
                            current,
                            left_min: left(entry.end, now, current),
                            past,
                        },
                    ));
                }
            }
        }
        for r in &raws {
            lo = lo.min(r.start);
            hi = hi.max(r.end);
        }
        while all_day.last().is_some_and(|e| e.part == Part::Blank) {
            all_day.pop();
        }
        days.push((
            WeekDay {
                date: *day,
                day: day.day(),
                weekday: day.weekday().num_days_from_sunday(),
                is_today: *day == today,
                all_day,
                blocks: Vec::new(),
                gaps: Vec::new(),
                free_minutes,
            },
            raws,
            gaps,
        ));
    }
    // Whole hours around everything.
    let from_min = (lo.max(0) / 60) * 60;
    let to_min = ((hi.max(from_min + 60) + 59) / 60) * 60;
    let days: Vec<WeekDay> = days
        .into_iter()
        .map(|(mut d, raws, gaps)| {
            d.blocks = layout(raws, from_min);
            d.gaps = gaps
                .into_iter()
                .map(|(s, e, gap)| WeekGap {
                    top: s - from_min,
                    height: e - s,
                    gap,
                })
                .collect();
            d
        })
        .collect();
    let hours = (from_min / 60..to_min / 60)
        .map(|h| Hour {
            label: (h % 24).to_string(),
            top: h * 60 - from_min,
        })
        .collect();
    let has_today = dates.contains(&today);
    let now_top = has_today
        .then(|| minute_of(now, today, tz) - from_min)
        .filter(|m| (0..=to_min - from_min).contains(m));
    let last = dates[6];
    let middle = dates[3];
    let title = if start.month() == last.month() {
        format!(
            "{}年{}月{}日〜{}日",
            start.year(),
            start.month(),
            start.day(),
            last.day()
        )
    } else {
        format!(
            "{}年{}月{}日〜{}月{}日",
            start.year(),
            start.month(),
            start.day(),
            last.month(),
            last.day()
        )
    };
    Ok(WeekView {
        start,
        title,
        prev: start
            .checked_sub_days(Days::new(7))
            .ok_or_else(out_of_range)?,
        next: start
            .checked_add_days(Days::new(7))
            .ok_or_else(out_of_range)?,
        year: middle.year(),
        month: middle.month(),
        has_today,
        from_min,
        length_min: to_min - from_min,
        hours,
        days,
        now_top,
    })
}

/// Columns for overlapping things: each cluster of overlaps is as wide as
/// its most at once, and each takes the first free column.
fn layout(mut raws: Vec<Raw>, from_min: i64) -> Vec<Block> {
    raws.sort_by_key(|r| (r.start, std::cmp::Reverse(r.end)));
    let mut out: Vec<Block> = Vec::with_capacity(raws.len());
    let mut cluster_from = 0;
    let mut cluster_end = i64::MIN;
    // End of the last one in each column of the current cluster.
    let mut columns: Vec<i64> = Vec::new();
    let close = |out: &mut Vec<Block>, from: usize, n: usize| {
        for b in &mut out[from..] {
            b.columns = u32::try_from(n).unwrap_or(1);
        }
    };
    for r in raws {
        if r.start >= cluster_end && !out.is_empty() {
            close(&mut out, cluster_from, columns.len());
            cluster_from = out.len();
            columns.clear();
        }
        let column = columns
            .iter()
            .position(|&end| end <= r.start)
            .unwrap_or(columns.len());
        // Zero-length ones still take their place for a moment.
        let end = r.end.max(r.start + 1);
        if column == columns.len() {
            columns.push(end);
        } else {
            columns[column] = end;
        }
        cluster_end = cluster_end.max(end);
        out.push(Block {
            kind: r.kind,
            id: r.id,
            title: r.title,
            color: r.color,
            top: r.start - from_min,
            height: r.end - r.start,
            column: u32::try_from(column).unwrap_or(0),
            columns: 1,
            done: r.done,
            range: r.range,
        });
    }
    let n = columns.len();
    close(&mut out, cluster_from, n);
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use chrono::TimeZone;
    use sukima_core::CalendarRef;

    use super::*;

    fn at(d: u32, h: u32, m: u32) -> DateTime<Utc> {
        Tz::Asia__Tokyo
            .with_ymd_and_hms(2026, 12, d, h, m, 0)
            .unwrap()
            .to_utc()
    }

    fn event(
        store: &mut Store,
        title: &str,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        all_day: bool,
    ) {
        let mut e = Event {
            meta: store.new_meta(at(1, 0, 0)),
            calendar: CalendarRef::Sukima,
            title: title.into(),
            start,
            end,
            all_day,
            color: String::new(),
            notes: String::new(),
        };
        store.save_event(&mut e, at(1, 0, 0)).unwrap();
    }

    #[test]
    fn places_a_week_by_the_minute() {
        let mut store = Store::open_in_memory().unwrap();
        // Friday 12-18: two overlapping events and one after.
        event(&mut store, "A", at(18, 10, 0), at(18, 11, 0), false);
        event(&mut store, "B", at(18, 10, 30), at(18, 12, 0), false);
        event(&mut store, "C", at(18, 13, 0), at(18, 14, 0), false);
        // Early on Monday: the scale starts at 6.
        event(&mut store, "早朝", at(14, 6, 15), at(14, 6, 45), false);
        // All day on Tuesday, and a trip over Wednesday–Thursday.
        event(&mut store, "休み", at(15, 0, 0), at(16, 0, 0), true);
        event(&mut store, "旅行", at(16, 0, 0), at(18, 0, 0), true);

        let v = week(
            &store,
            Some(NaiveDate::from_ymd_opt(2026, 12, 18).unwrap()),
            at(18, 10, 15),
        )
        .unwrap();
        assert_eq!(v.start, NaiveDate::from_ymd_opt(2026, 12, 13).unwrap());
        assert_eq!(v.title, "2026年12月13日〜19日");
        assert_eq!((v.year, v.month), (2026, 12));
        assert_eq!(v.from_min, 6 * 60);
        // The window ends at 23:30: whole hours to 24.
        assert_eq!(v.length_min, 18 * 60);
        assert_eq!(v.hours[0].label, "6");
        assert!(v.has_today);
        assert_eq!(v.now_top, Some(4 * 60 + 15));

        let fri = &v.days[5];
        assert!(fri.is_today);
        let place: Vec<(&str, i64, i64, u32, u32)> = fri
            .blocks
            .iter()
            .map(|b| (b.title.as_str(), b.top, b.height, b.column, b.columns))
            .collect();
        assert_eq!(
            place,
            vec![
                ("A", 4 * 60, 60, 0, 2),
                ("B", 4 * 60 + 30, 90, 1, 2),
                ("C", 7 * 60, 60, 0, 1),
            ]
        );
        assert_eq!(fri.blocks[0].range, "10:00〜11:00");
        // Gaps are there to tap, from the window's start.
        let first = &fri.gaps[0];
        assert_eq!(first.top, 60);
        assert!(matches!(first.gap, Item::Gap { ref start, .. } if start == "07:00"));

        assert_eq!(v.days[2].all_day.len(), 1);
        assert_eq!(v.days[2].all_day[0].title, "休み");
        // The trip is a bar in the same row on both days.
        assert_eq!(v.days[3].all_day[0].part, Part::Start);
        assert_eq!(v.days[4].all_day[0].part, Part::End);
        assert!(v.days[3].all_day[0].label && !v.days[4].all_day[0].label);

        // Another week: crosses the year, no today.
        let v = week(
            &store,
            Some(NaiveDate::from_ymd_opt(2026, 12, 31).unwrap()),
            at(18, 10, 0),
        )
        .unwrap();
        assert_eq!(v.title, "2026年12月27日〜1月2日");
        assert_eq!((v.year, v.month), (2026, 12));
        assert_eq!(v.now_top, None);
    }
}
