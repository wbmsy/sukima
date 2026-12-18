//! Text formatting and JSON views.

use chrono::{DateTime, Datelike, NaiveDate, Utc};
use serde::Serialize;
use std::collections::HashMap;

use sukima_core::{
    CalendarRef, Context, Energy, Entry, EntryKind, Event, Gap, Place, Repeat, Task, TaskStatus, Tz,
};
use sukima_store::short_id;

const WEEKDAYS: [&str; 7] = ["月", "火", "水", "木", "金", "土", "日"];

/// "12月11日（金）"
pub fn date_heading(day: NaiveDate) -> String {
    let wd = WEEKDAYS[day.weekday().num_days_from_monday() as usize];
    format!("{}月{}日（{wd}）", day.month(), day.day())
}

/// Local "HH:MM", prefixed with 翌 / 前日 when on another day than `day`.
pub fn clock(t: DateTime<Utc>, day: NaiveDate, tz: Tz) -> String {
    let local = t.with_timezone(&tz);
    let hm = local.format("%H:%M");
    match (local.date_naive() - day).num_days() {
        0 => hm.to_string(),
        1 => format!("翌{hm}"),
        -1 => format!("前日{hm}"),
        _ => format!("{}/{} {hm}", local.month(), local.day()),
    }
}

pub fn range(start: DateTime<Utc>, end: DateTime<Utc>, day: NaiveDate, tz: Tz) -> String {
    format!("{}〜{}", clock(start, day, tz), clock(end, day, tz))
}

pub fn entry_line(
    entry: &Entry,
    day: NaiveDate,
    tz: Tz,
    now: DateTime<Utc>,
    names: &HashMap<String, String>,
) -> String {
    let when = range(entry.start, entry.end, day, tz);
    let here = if entry.contains(now) { "  ← 今" } else { "" };
    match &entry.kind {
        EntryKind::Event {
            id,
            calendar,
            title,
            all_day,
            ..
        } => {
            let when = if *all_day {
                all_day_label(entry.start, entry.end, tz)
            } else {
                when
            };
            let cal = calendar_label(calendar, names);
            format!("{when:<13}  {title}{cal}  [{}]{here}", short_id(*id))
        }
        EntryKind::Task { id, title } => {
            format!("{when:<13}  ▣ {title}（タスク）  [{}]{here}", short_id(*id))
        }
        EntryKind::Gap { minutes } => format!("{when:<13}  ░ 隙間 {minutes}分{here}"),
    }
}

/// Heading for `next`: the current gap with time left, or the upcoming one.
/// "2時間5分", "45分", "0分".
pub fn minutes(total: u32) -> String {
    match (total / 60, total % 60) {
        (0, m) => format!("{m}分"),
        (h, 0) => format!("{h}時間"),
        (h, m) => format!("{h}時間{m}分"),
    }
}

pub fn gap_heading(gap: Gap, now: DateTime<Utc>, day: NaiveDate, tz: Tz) -> String {
    let when = range(gap.start, gap.end, day, tz);
    if gap.start <= now {
        let left = (gap.end - now).num_minutes();
        format!("今の隙間 {when}（残り{left}分）")
    } else {
        let until = (gap.start - now).num_minutes();
        format!(
            "次の隙間 {when}（{}分、あと{until}分で始まる）",
            gap.minutes()
        )
    }
}

fn place_ja(p: Place) -> &'static str {
    match p {
        Place::Anywhere => "どこでも",
        Place::Home => "家",
        Place::Out => "外",
    }
}

fn energy_ja(e: Energy) -> &'static str {
    match e {
        Energy::Low => "低",
        Energy::Mid => "中",
        Energy::High => "高",
    }
}

fn repeat_ja(r: Repeat) -> &'static str {
    match r {
        Repeat::Never => "",
        Repeat::Daily => "毎日",
        Repeat::Weekly => "毎週",
    }
}

pub fn task_line(task: &Task, ctx: &Context) -> String {
    let status = if task.meta.deleted {
        "削除"
    } else {
        match task.status(ctx.now, ctx.tz) {
            TaskStatus::Open => "  ",
            TaskStatus::Scheduled => "予",
            TaskStatus::Done => "済",
            TaskStatus::Passed => "過",
        }
    };
    let mut line = format!(
        "{} {}  {:>3}分  {}  体力:{}  優先度{}",
        short_id(task.meta.id),
        status,
        task.estimate_min,
        place_ja(task.place),
        energy_ja(task.energy),
        task.priority.level(),
    );
    let repeat = repeat_ja(task.repeat);
    if !repeat.is_empty() {
        line.push_str("  ");
        line.push_str(repeat);
    }
    if let Some(slot) = task.scheduled {
        let local = slot.start.with_timezone(&ctx.tz);
        let when = range(slot.start, slot.end, local.date_naive(), ctx.tz);
        line.push_str("  ");
        line.push_str(&local.format("%m/%d ").to_string());
        line.push_str(&when);
    }
    line.push_str("  ");
    line.push_str(&task.title);
    line
}

/// "  （Google: 仕事）" for Google events, nothing for sukima events.
pub fn calendar_label(calendar: &CalendarRef, names: &HashMap<String, String>) -> String {
    match calendar {
        CalendarRef::Sukima => String::new(),
        CalendarRef::Google(id) => {
            let name = names.get(id).map_or(id.as_str(), String::as_str);
            format!("  （Google: {name}）")
        }
    }
}

/// "終日", or "終日 12/18〜12/20" over several days.
fn all_day_label(start: DateTime<Utc>, end: DateTime<Utc>, tz: Tz) -> String {
    let first = start.with_timezone(&tz).date_naive();
    // Ends at midnight after its last day.
    let last = end
        .with_timezone(&tz)
        .date_naive()
        .pred_opt()
        .unwrap_or(first);
    if last <= first {
        "終日".to_owned()
    } else {
        format!(
            "終日 {}/{}〜{}/{}",
            first.month(),
            first.day(),
            last.month(),
            last.day()
        )
    }
}

pub fn event_line(
    event: &Event,
    day: NaiveDate,
    tz: Tz,
    names: &HashMap<String, String>,
) -> String {
    let when = if event.all_day {
        all_day_label(event.start, event.end, tz)
    } else {
        range(event.start, event.end, day, tz)
    };
    format!(
        "{when}  {}{}  [{}]",
        event.title,
        calendar_label(&event.calendar, names),
        short_id(event.meta.id)
    )
}

#[derive(Debug, Serialize)]
pub struct TaskView<'a> {
    #[serde(flatten)]
    pub task: &'a Task,
    pub short_id: String,
    pub available: bool,
    pub status: TaskStatus,
}

impl<'a> TaskView<'a> {
    pub fn new(task: &'a Task, ctx: &Context) -> Self {
        Self {
            task,
            short_id: short_id(task.meta.id),
            available: task.is_available(ctx.now, ctx.tz),
            status: task.status(ctx.now, ctx.tz),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct EventView<'a> {
    #[serde(flatten)]
    pub event: &'a Event,
    pub short_id: String,
}

impl<'a> EventView<'a> {
    pub fn new(event: &'a Event) -> Self {
        Self {
            event,
            short_id: short_id(event.meta.id),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct GapView {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub minutes: i64,
}
