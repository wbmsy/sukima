//! Notifications (Android): when a gap begins (with what to do in it) and
//! when a task's time comes. This module decides what to tell and when;
//! the plugin only sets the alarms and shows them. Chosen per device.

use chrono::{DateTime, Days, Utc};
use serde::Serialize;
use sukima_core::{EntryKind, TaskStatus, day_of, timeline};
use sukima_store::Store;

use crate::AppError;
use crate::view::{clock, date_heading};

/// `local_state` keys ("1" when on).
const GAPS_KEY: &str = "notify_gaps";
const TASKS_KEY: &str = "notify_tasks";
/// Shorter gaps are not worth a notification.
pub const MIN_GAP_MIN: i64 = 15;
/// At most this many are set at once (today and tomorrow are plenty).
const MAX_NOTICES: usize = 24;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NotifySettings {
    /// Whether this device can show them (Android).
    pub available: bool,
    pub gaps: bool,
    pub tasks: bool,
}

pub fn settings(store: &Store) -> Result<NotifySettings, AppError> {
    let on =
        |key| -> Result<bool, AppError> { Ok(store.local_value(key)?.as_deref() == Some("1")) };
    Ok(NotifySettings {
        available: cfg!(target_os = "android"),
        gaps: on(GAPS_KEY)?,
        tasks: on(TASKS_KEY)?,
    })
}

pub fn set(store: &mut Store, gaps: bool, tasks: bool) -> Result<NotifySettings, AppError> {
    for (key, value) in [(GAPS_KEY, gaps), (TASKS_KEY, tasks)] {
        if value {
            store.set_local_value(key, "1")?;
        } else {
            store.delete_local_value(key)?;
        }
    }
    settings(store)
}

/// One notification to show at `at_ms`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Notice {
    /// Stable for the same notice, so setting them again keeps an alarm
    /// that is due but has not gone off yet (alarms may come a little late).
    pub id: i32,
    /// Milliseconds since the Unix epoch.
    pub at_ms: i64,
    pub title: String,
    pub body: String,
    /// Opened on tap: `sukima://day/<date>` or `sukima://task/<id>`.
    pub link: String,
}

/// What to notify from `now` to the end of tomorrow, by the settings.
pub fn upcoming(store: &Store, now: DateTime<Utc>) -> Result<Vec<Notice>, AppError> {
    let wanted = settings(store)?;
    if !wanted.gaps && !wanted.tasks {
        return Ok(Vec::new());
    }
    let settings = store.settings()?;
    let tz = settings.tz;
    let today = day_of(now, &settings)?;
    let tasks = store.tasks()?;
    let mut found: Vec<(DateTime<Utc>, String, String, String)> = Vec::new();
    for day in [Some(today), today.checked_add_days(Days::new(1))]
        .into_iter()
        .flatten()
    {
        let events = store.day_events(day, &settings)?;
        let t = timeline(day, &settings, &events, &tasks)?;
        for entry in t.entries.iter().filter(|e| e.start > now) {
            let range = format!("{}〜{}", clock(entry.start, tz), clock(entry.end, tz));
            match &entry.kind {
                EntryKind::Gap { minutes } if wanted.gaps && *minutes >= MIN_GAP_MIN => {
                    let pick =
                        crate::tasks::suggest(store, entry.start, entry.end, None, None, now)
                            .ok()
                            .and_then(|s| s.suggestions.into_iter().next());
                    let body = pick.map_or_else(
                        || "何をするか決めましょう。タップで候補を見る".to_owned(),
                        |s| format!("おすすめ：{}（{}分）", s.task.title, s.task.estimate_min),
                    );
                    found.push((
                        entry.start,
                        format!("隙間 {}（{range}）", crate::widget::length(*minutes)),
                        body,
                        format!("sukima://day/{day}"),
                    ));
                }
                EntryKind::Task { id, title } if wanted.tasks => {
                    let open = tasks
                        .iter()
                        .find(|t| t.meta.id == *id)
                        .is_some_and(|t| t.status(now, tz) == TaskStatus::Scheduled);
                    if open {
                        found.push((
                            entry.start,
                            format!("□ {title}"),
                            format!("{range} タスクの時間です（{}）", date_heading(day)),
                            format!("sukima://task/{id}"),
                        ));
                    }
                }
                _ => {}
            }
        }
    }
    found.sort_by_key(|f| f.0);
    found.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
    Ok(found
        .into_iter()
        .take(MAX_NOTICES)
        .map(|(at, title, body, link)| Notice {
            id: stable_id(at.timestamp_millis(), &title, &link),
            at_ms: at.timestamp_millis(),
            title,
            body,
            link,
        })
        .collect())
}

/// FNV-1a of the notice, folded to a positive `i32` (Android's ids).
fn stable_id(at_ms: i64, title: &str, link: &str) -> i32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in at_ms
        .to_le_bytes()
        .iter()
        .chain(title.as_bytes())
        .chain(link.as_bytes())
    {
        h ^= u32::from(*b);
        h = h.wrapping_mul(0x0100_0193);
    }
    i32::try_from(h & 0x7fff_ffff).unwrap_or(1)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use chrono::TimeZone;
    use sukima_core::{Event, Tz};

    use super::*;

    fn at(d: u32, h: u32, m: u32) -> DateTime<Utc> {
        Tz::Asia__Tokyo
            .with_ymd_and_hms(2026, 12, d, h, m, 0)
            .unwrap()
            .to_utc()
    }

    #[test]
    fn gaps_and_task_times_ahead() {
        let mut store = Store::open_in_memory().unwrap();
        // Off: nothing.
        assert_eq!(upcoming(&store, at(18, 9, 0)).unwrap(), Vec::new());
        set(&mut store, true, true).unwrap();
        // 10:00–12:00 busy; the window is 07:00–23:30 with 5 minutes of buffer.
        let mut e = Event {
            meta: store.new_meta(at(18, 6, 0)),
            calendar: sukima_core::CalendarRef::Sukima,
            title: "授業".into(),
            start: at(18, 10, 0),
            end: at(18, 12, 0),
            all_day: false,
            color: String::new(),
            notes: String::new(),
        };
        store.save_event(&mut e, at(18, 6, 0)).unwrap();
        let input = crate::tasks::TaskInput {
            title: "メールを返す".into(),
            estimate_min: 15,
            place: sukima_core::Place::Anywhere,
            energy: sukima_core::Energy::Mid,
            priority: 2,
            repeat: sukima_core::Repeat::Never,
            notes: String::new(),
            date: Some(chrono::NaiveDate::from_ymd_opt(2026, 12, 18).unwrap()),
            start: Some("18:00".into()),
        };
        crate::tasks::add(&mut store, input, at(18, 6, 0)).unwrap();

        let n = upcoming(&store, at(18, 9, 0)).unwrap();
        let first: Vec<(&str, &str)> = n
            .iter()
            .take(3)
            .map(|n| (n.title.as_str(), n.link.as_str()))
            .collect();
        // The gap that began at 07:00 is not ahead; the one after class is.
        assert_eq!(
            first[0],
            ("隙間 5時間50分（12:05〜17:55）", "sukima://day/2026-12-18")
        );
        assert_eq!(first[1].0, "□ メールを返す");
        assert!(first[1].1.starts_with("sukima://task/"));
        assert_eq!(n[0].at_ms, at(18, 12, 5).timestamp_millis());
        assert!(n[1].body.starts_with("18:00〜18:15"), "{}", n[1].body);
        // Tomorrow's first gap is there too.
        assert!(n.iter().any(|n| n.link == "sukima://day/2026-12-19"));
        // Ids differ, and stay the same when set again later.
        let mut ids: Vec<i32> = n.iter().map(|n| n.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), n.len());
        let later = upcoming(&store, at(18, 12, 30)).unwrap();
        let task = n.iter().find(|n| n.title == "□ メールを返す").unwrap();
        assert!(later.iter().any(|l| l.id == task.id));

        // Only tasks.
        set(&mut store, false, true).unwrap();
        let n = upcoming(&store, at(18, 9, 0)).unwrap();
        assert_eq!(n.len(), 1);
    }
}
