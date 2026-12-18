//! Data for the Android widgets (the month and the task list). They compute
//! nothing: they draw what this module writes (the previous month to two
//! months ahead, and the tasks not done yet).

use chrono::{DateTime, Datelike, Utc};
use serde::Serialize;
use sukima_core::{Energy, Place, Repeat, TaskStatus, Uuid, day_of};
use sukima_store::Store;

use crate::AppError;
use crate::month::{self, Part, shift};
use crate::tasks::TaskItem;
use crate::view::{self, Item, date_heading};

/// The most tasks the task widget lists.
const MAX_TASKS: usize = 50;

/// Months before and after the current one that the widget can page to.
const MONTHS_BEFORE: i32 = 1;
const MONTHS_AFTER: i32 = 2;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WidgetData {
    pub generated_at: DateTime<Utc>,
    /// The local date when this was written (the widget uses the device's
    /// own date to highlight today, so it stays right after midnight).
    pub today: String,
    pub months: Vec<WidgetMonth>,
    /// Tasks not done yet: those with a time (soonest first), then the rest.
    pub tasks: Vec<WidgetTask>,
    /// The task widget's header.
    pub summary: WidgetSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WidgetSummary {
    /// "12月18日（金）"
    pub heading: String,
    /// "まだ 6件", or empty without tasks.
    pub counts: String,
    /// The gap now or next: "今の隙間 あと45分（〜11:00）",
    /// "次の隙間 13:00〜14:00（1時間）", or "今日の隙間はもうありません".
    pub gap: String,
    /// What is left of today's gaps: "残り 4時間35分", or empty.
    pub free: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WidgetTask {
    pub id: Uuid,
    pub title: String,
    /// "今日 13:00〜13:30", "12/20（日） 09:00〜09:30", or empty without a time.
    pub when: String,
    /// "today", "later" (a time on another day) or "open" (no time).
    pub section: &'static str,
    /// "13:00" / "13:30" for tasks with a time, else empty.
    pub start: String,
    pub end: String,
    /// "12/20 日" for later tasks, else empty.
    pub day: String,
    /// "30分・家・体力 低・毎日" (only what differs from the defaults, plus
    /// the length).
    pub meta: String,
    /// Priority 1 (high).
    pub important: bool,
    /// "いま" while its time runs, "次" for the next one today, else empty.
    pub badge: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WidgetMonth {
    pub year: i32,
    pub month: u32,
    /// "2026年12月"
    pub title: String,
    /// Six weeks of seven days, Sunday first.
    pub weeks: Vec<Vec<WidgetDay>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WidgetDay {
    /// `YYYY-MM-DD`, for the `sukima://day/…` link.
    pub date: String,
    pub day: u32,
    pub in_month: bool,
    /// 0 = Sunday … 6 = Saturday.
    pub weekday: u32,
    /// Number of events that day.
    pub events: usize,
    /// Total gap time, in minutes.
    pub gap_min: i64,
    /// The first events (all-day first), for the cells' chips.
    pub items: Vec<WidgetEvent>,
    /// Events not in `items`.
    pub more: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WidgetEvent {
    pub title: String,
    /// `#rrggbb`
    pub color: String,
    /// What to draw the title with (soft background, deep text), when the
    /// color can be read.
    #[serde(flatten)]
    pub chip: Option<crate::colors::ChipColors>,
}

pub fn data(store: &Store, now: DateTime<Utc>) -> Result<WidgetData, AppError> {
    let today = day_of(now, &store.settings()?)?;
    let mut months = Vec::new();
    for offset in -MONTHS_BEFORE..=MONTHS_AFTER {
        let (year, month) = shift(today.year(), today.month(), offset)
            .ok_or_else(|| AppError::new("月を計算できません"))?;
        let view = month::month(store, Some(year), Some(month), now)?;
        months.push(WidgetMonth {
            year: view.year,
            month: view.month,
            title: view.title,
            weeks: view
                .weeks
                .into_iter()
                .map(|week| {
                    week.into_iter()
                        .map(|d| WidgetDay {
                            date: d.date.to_string(),
                            day: d.day,
                            in_month: d.in_month,
                            weekday: d.weekday,
                            events: d.events.iter().filter(|e| e.part != Part::Blank).count()
                                + d.more,
                            gap_min: d.free_minutes,
                            more: d.more,
                            items: d
                                .events
                                .into_iter()
                                // The widget lists events; it draws no bars.
                                .filter(|e| e.part != Part::Blank)
                                .map(|e| WidgetEvent {
                                    title: e.title,
                                    chip: crate::colors::chip(&e.color),
                                    color: e.color,
                                })
                                .collect(),
                        })
                        .collect()
                })
                .collect(),
        });
    }
    let tasks = tasks(store, now)?;
    Ok(WidgetData {
        generated_at: now,
        today: today.to_string(),
        months,
        summary: summary(store, now, &tasks)?,
        tasks,
    })
}

/// "45分", "1時間", "1時間30分".
pub(crate) fn length(minutes: i64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m}分"),
        (h, 0) => format!("{h}時間"),
        (h, m) => format!("{h}時間{m}分"),
    }
}

fn summary(
    store: &Store,
    now: DateTime<Utc>,
    tasks: &[WidgetTask],
) -> Result<WidgetSummary, AppError> {
    let today = view::today(store, None, now)?;
    let gap = today
        .items
        .iter()
        .find_map(|item| match item {
            Item::Gap {
                end_at,
                start,
                end,
                minutes,
                current,
                past: false,
                ..
            } => Some(if *current {
                let left = (*end_at - now).num_minutes().max(1);
                format!("今の隙間 あと{}（〜{end}）", length(left))
            } else {
                format!("次の隙間 {start}〜{end}（{}）", length(*minutes))
            }),
            _ => None,
        })
        .unwrap_or_else(|| "今日の隙間はもうありません".to_owned());
    let counts = if tasks.is_empty() {
        String::new()
    } else {
        format!("まだ {}件", tasks.len())
    };
    Ok(WidgetSummary {
        heading: date_heading(today.date),
        counts,
        gap,
        free: if today.free_minutes > 0 {
            format!("残り {}", length(today.free_minutes))
        } else {
            String::new()
        },
    })
}

/// "30分・家・体力 低・毎日"
fn meta(t: &TaskItem) -> String {
    let mut parts = vec![length(i64::from(t.estimate_min))];
    match t.place {
        Place::Home => parts.push("家".to_owned()),
        Place::Out => parts.push("外".to_owned()),
        Place::Anywhere => {}
    }
    match t.energy {
        Energy::Low => parts.push("体力 低".to_owned()),
        Energy::High => parts.push("体力 高".to_owned()),
        Energy::Mid => {}
    }
    match t.repeat {
        Repeat::Daily => parts.push("毎日".to_owned()),
        Repeat::Weekly => parts.push("毎週".to_owned()),
        Repeat::Never => {}
    }
    parts.join("・")
}

/// Tasks checked off on the widget (`id`, when), which the app applies
/// later: each is done then, unless it is gone or done already. Returns
/// how many changed.
pub fn apply_done(store: &mut Store, checked: &[(Uuid, DateTime<Utc>)]) -> usize {
    let tz = match store.settings() {
        Ok(s) => s.tz,
        Err(_) => return 0,
    };
    let mut changed = 0;
    for (id, at) in checked {
        let Ok(task) = store.find_task(&id.to_string()) else {
            continue;
        };
        if matches!(task.status(*at, tz), TaskStatus::Done) {
            continue;
        }
        if store.complete_task(&id.to_string(), *at).is_ok() {
            changed += 1;
        }
    }
    changed
}

fn tasks(store: &Store, now: DateTime<Utc>) -> Result<Vec<WidgetTask>, AppError> {
    let today = day_of(now, &store.settings()?)?;
    // The task list puts open tasks first; the widget wants the timed ones first.
    let (timed, open): (Vec<_>, Vec<_>) = crate::tasks::list(store, now)?
        .into_iter()
        .filter(|t| matches!(t.status, TaskStatus::Open | TaskStatus::Scheduled))
        .partition(|t| t.scheduled.is_some());
    let tz = store.settings()?.tz;
    let local_now = crate::view::clock(now, tz);
    let mut next_given = false;
    Ok(timed
        .into_iter()
        .chain(open)
        .take(MAX_TASKS)
        .map(|t| {
            let meta = meta(&t);
            let important = t.priority == 1;
            let Some(s) = t.scheduled else {
                return WidgetTask {
                    id: t.id,
                    title: t.title,
                    when: String::new(),
                    section: "open",
                    start: String::new(),
                    end: String::new(),
                    day: String::new(),
                    meta,
                    important,
                    badge: "",
                };
            };
            let is_today = s.date == today;
            // "HH:MM" strings of the same day compare like times. A task
            // past midnight of a long day is never "now" here; that is fine.
            let badge = if !is_today {
                ""
            } else if s.start <= local_now && local_now < s.end {
                "いま"
            } else if !next_given && local_now < s.start {
                next_given = true;
                "次"
            } else {
                ""
            };
            WidgetTask {
                id: t.id,
                title: t.title,
                when: if is_today {
                    format!("今日 {}〜{}", s.start, s.end)
                } else {
                    s.label.clone()
                },
                section: if is_today { "today" } else { "later" },
                day: if is_today {
                    String::new()
                } else {
                    let wd = ["月", "火", "水", "木", "金", "土", "日"]
                        [s.date.weekday().num_days_from_monday() as usize];
                    format!("{} {wd}", s.date.format("%-m/%-d"))
                },
                start: s.start,
                end: s.end,
                meta,
                important,
                badge,
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use chrono::TimeZone;

    use super::*;

    #[test]
    fn covers_last_month_to_two_months_ahead() {
        let store = Store::open_in_memory().unwrap();
        let now = Utc.with_ymd_and_hms(2026, 12, 15, 3, 0, 0).unwrap();
        let d = data(&store, now).unwrap();
        assert_eq!(d.today, "2026-12-15");
        let months: Vec<_> = d.months.iter().map(|m| (m.year, m.month)).collect();
        assert_eq!(months, [(2026, 11), (2026, 12), (2027, 1), (2027, 2)]);
        let dec = &d.months[1];
        assert_eq!(dec.weeks.len(), 6);
        assert!(dec.weeks.iter().all(|w| w.len() == 7));
        let first = dec.weeks.iter().flatten().find(|c| c.in_month).unwrap();
        assert_eq!((first.date.as_str(), first.weekday), ("2026-12-01", 2));
        // An empty day is all gap within the activity window (07:00–23:30).
        assert_eq!(first.events, 0);
        assert_eq!(first.gap_min, 16 * 60 + 30);
        let json = serde_json::to_string(&d).unwrap();
        assert!(json.contains("\"gap_min\""));
        assert_eq!(d.tasks, Vec::<WidgetTask>::new());
        assert_eq!(d.summary.counts, "");
    }

    #[test]
    fn days_carry_their_first_events() {
        use sukima_core::{CalendarRef, Event};
        let mut store = Store::open_in_memory().unwrap();
        let now = Utc.with_ymd_and_hms(2026, 12, 15, 3, 0, 0).unwrap();
        for (i, title) in ["朝会", "昼", "夜", "深夜"].iter().enumerate() {
            let start = now + chrono::TimeDelta::hours(i64::try_from(i).unwrap());
            let mut e = Event {
                meta: store.new_meta(now),
                calendar: CalendarRef::Sukima,
                title: (*title).into(),
                start,
                end: start + chrono::TimeDelta::minutes(30),
                all_day: false,
                color: "#ff0000".into(),
                notes: String::new(),
            };
            store.save_event(&mut e, now).unwrap();
        }
        let d = data(&store, now).unwrap();
        let day = d.months[1]
            .weeks
            .iter()
            .flatten()
            .find(|c| c.date == "2026-12-15")
            .unwrap();
        let titles: Vec<&str> = day.items.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, ["朝会", "昼", "夜"]);
        assert_eq!((day.more, day.events), (1, 4));
        assert_eq!(day.items[0].color, "#ff0000");
    }

    #[test]
    fn lists_tasks_not_done_timed_first() {
        use crate::tasks::{TaskInput, add, set_done};
        use sukima_core::{Energy, Place, Repeat};
        let mut store = Store::open_in_memory().unwrap();
        let now = Utc.with_ymd_and_hms(2026, 12, 15, 3, 0, 0).unwrap();
        let input = |title: &str, start: Option<&str>| TaskInput {
            title: title.into(),
            estimate_min: 30,
            place: Place::Anywhere,
            energy: Energy::Low,
            priority: 2,
            repeat: Repeat::Never,
            notes: String::new(),
            date: None,
            start: start.map(Into::into),
        };
        add(&mut store, input("いつか", None), now).unwrap();
        add(&mut store, input("午後", Some("15:00")), now).unwrap();
        let done = add(&mut store, input("済んだ", None), now).unwrap();
        set_done(&mut store, done.id, true, now).unwrap();
        let d = data(&store, now).unwrap();
        let got: Vec<(&str, &str)> = d
            .tasks
            .iter()
            .map(|t| (t.title.as_str(), t.when.as_str()))
            .collect();
        assert_eq!(got, [("午後", "今日 15:00〜15:30"), ("いつか", "")]);
        let t = &d.tasks[0];
        assert_eq!(
            (t.section, t.start.as_str(), t.badge, t.meta.as_str()),
            ("today", "15:00", "次", "30分・体力 低")
        );
        assert_eq!(d.tasks[1].section, "open");
        assert_eq!(d.summary.heading, "12月15日（火）");
        assert_eq!(d.summary.counts, "まだ 2件");
        // 12:00 now; the task at 15:00 (5 minutes' buffer) ends this gap.
        assert_eq!(d.summary.gap, "今の隙間 あと2時間55分（〜14:55）");
        assert!(d.summary.free.starts_with("残り "), "{}", d.summary.free);

        // Checked on the widget: done then (a gone task is skipped).
        let later = now + chrono::TimeDelta::minutes(5);
        let n = apply_done(
            &mut store,
            &[
                (d.tasks[1].id, later),
                (Uuid::from_u128(1), later),
                (done.id, later),
            ],
        );
        assert_eq!(n, 1);
        let d = data(&store, later).unwrap();
        assert_eq!(d.tasks.len(), 1);
    }
}
