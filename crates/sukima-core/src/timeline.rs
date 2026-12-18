//! A day's timeline: events and gaps in display order.

use chrono::{DateTime, NaiveDate, Utc};
use chrono_tz::Tz;
use serde::Serialize;
use uuid::Uuid;

use crate::error::CoreError;
use crate::gap::{Gap, activity_window, day_span, gaps_for_day};
use crate::model::{CalendarRef, Event, Settings, Task};

/// What a timeline entry is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EntryKind {
    Event {
        id: Uuid,
        calendar: CalendarRef,
        title: String,
        all_day: bool,
        color: String,
    },
    /// Time set aside for a task.
    Task {
        id: Uuid,
        title: String,
    },
    Gap {
        minutes: i64,
    },
}

/// One row of the timeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    #[serde(flatten)]
    pub kind: EntryKind,
}

impl Entry {
    /// Whether `now` falls inside this entry.
    pub fn contains(&self, now: DateTime<Utc>) -> bool {
        self.start <= now && now < self.end
    }
}

/// Everything shown for one local day.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Timeline {
    pub date: NaiveDate,
    pub tz: Tz,
    pub window_start: DateTime<Utc>,
    pub window_end: DateTime<Utc>,
    pub entries: Vec<Entry>,
}

impl Timeline {
    pub fn gaps(&self) -> impl Iterator<Item = Gap> + '_ {
        self.entries.iter().filter_map(|e| match e.kind {
            EntryKind::Gap { .. } => Some(Gap {
                start: e.start,
                end: e.end,
            }),
            EntryKind::Event { .. } | EntryKind::Task { .. } => None,
        })
    }
}

/// Builds the timeline for local `day`.
///
/// Lists every non-deleted event that overlaps the day's span
/// (all-day events always, even when they are ignored for gap detection), the
/// tasks with time set aside in it, and the gaps. Gaps are only looked for in
/// the activity window, but events and tasks outside it (late at night, early
/// in the morning) are listed too, so nothing that was added there is hidden. All-day events come first,
/// then entries by start time.
pub fn timeline(
    day: NaiveDate,
    settings: &Settings,
    events: &[Event],
    tasks: &[Task],
) -> Result<Timeline, CoreError> {
    let window = activity_window(day, settings)?;
    let span = day_span(day, settings)?;
    let overlaps = |start: DateTime<Utc>, end: DateTime<Utc>| {
        start < span.end() && span.start() < end
            || (start == end && span.start() <= start && start < span.end())
    };

    let mut entries: Vec<Entry> = events
        .iter()
        .filter(|e| !e.meta.deleted && e.start <= e.end && overlaps(e.start, e.end))
        .map(|e| Entry {
            start: e.start,
            end: e.end,
            kind: EntryKind::Event {
                id: e.meta.id,
                calendar: e.calendar.clone(),
                title: e.title.clone(),
                all_day: e.all_day,
                color: e.color.clone(),
            },
        })
        .chain(tasks.iter().filter(|t| !t.meta.deleted).filter_map(|t| {
            let slot = t
                .scheduled
                .filter(|s| s.start < s.end && overlaps(s.start, s.end))?;
            Some(Entry {
                start: slot.start,
                end: slot.end,
                kind: EntryKind::Task {
                    id: t.meta.id,
                    title: t.title.clone(),
                },
            })
        }))
        .chain(
            gaps_for_day(day, settings, events, tasks)?
                .into_iter()
                .map(|g| Entry {
                    start: g.start,
                    end: g.end,
                    kind: EntryKind::Gap {
                        minutes: g.minutes(),
                    },
                }),
        )
        .collect();

    let all_day_first = |e: &Entry| !matches!(e.kind, EntryKind::Event { all_day: true, .. });
    entries.sort_by_key(|e| (all_day_first(e), e.start, e.end));

    Ok(Timeline {
        date: day,
        tz: settings.tz,
        window_start: window.start(),
        window_end: window.end(),
        entries,
    })
}

/// The local day whose activity window `now` belongs to.
///
/// When the window runs past midnight (e.g. 7:00–1:00), 0:30 still belongs to the
/// previous day.
pub fn day_of(now: DateTime<Utc>, settings: &Settings) -> Result<NaiveDate, CoreError> {
    let today = now.with_timezone(&settings.tz).date_naive();
    if let Some(yesterday) = today.pred_opt()
        && now < activity_window(yesterday, settings)?.end()
    {
        return Ok(yesterday);
    }
    Ok(today)
}

/// The gap containing `now`, or else the next one after it.
///
/// `gaps` must be sorted by start time, as [`gaps_for_day`] returns them.
pub fn current_or_next_gap(gaps: &[Gap], now: DateTime<Utc>) -> Option<Gap> {
    gaps.iter().copied().find(|g| now < g.end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hlc::Hlc;
    use crate::model::{DeviceId, Meta};
    use chrono::{TimeDelta, TimeZone};
    use chrono_tz::Tz;

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 11).unwrap()
    }

    fn at(day_offset: i64, h: u32, m: u32) -> DateTime<Utc> {
        let d = day() + TimeDelta::days(day_offset);
        Tz::Asia__Tokyo
            .from_local_datetime(&d.and_hms_opt(h, m, 0).unwrap())
            .unwrap()
            .to_utc()
    }

    fn event(start: DateTime<Utc>, end: DateTime<Utc>, all_day: bool) -> Event {
        Event {
            meta: Meta::new(Uuid::from_u128(7), Hlc::default(), DeviceId::new("d")),
            calendar: CalendarRef::Google("primary".into()),
            title: "event".into(),
            start,
            end,
            all_day,
            color: String::new(),
            notes: String::new(),
        }
    }

    fn kinds(t: &Timeline) -> Vec<&'static str> {
        t.entries
            .iter()
            .map(|e| match e.kind {
                EntryKind::Event { all_day: true, .. } => "all_day",
                EntryKind::Event { .. } => "event",
                EntryKind::Task { .. } => "task",
                EntryKind::Gap { .. } => "gap",
            })
            .collect()
    }

    #[test]
    fn entries_are_in_display_order() {
        let t = timeline(
            day(),
            &Settings::default(),
            &[
                event(at(0, 12, 0), at(0, 13, 0), false),
                event(at(0, 0, 0), at(1, 0, 0), true),
                event(at(0, 9, 0), at(0, 10, 0), false),
            ],
            &[],
        )
        .unwrap();
        assert_eq!(
            kinds(&t),
            vec!["all_day", "gap", "event", "gap", "event", "gap"]
        );
        assert_eq!(t.gaps().count(), 3);
        assert_eq!(t.window_start, at(0, 7, 0));
    }

    fn scheduled_task(start: DateTime<Utc>, end: DateTime<Utc>) -> Task {
        Task {
            meta: Meta::new(Uuid::from_u128(9), Hlc::default(), DeviceId::new("d")),
            title: "task".into(),
            estimate_min: 30,
            place: crate::model::Place::Anywhere,
            energy: crate::model::Energy::Low,
            priority: crate::model::Priority::Normal,
            notes: String::new(),
            done_at: None,
            repeat: crate::model::Repeat::Never,
            scheduled: Some(crate::model::Slot { start, end }),
        }
    }

    #[test]
    fn tasks_with_time_are_entries_and_busy() {
        let mut task = Task {
            meta: Meta::new(Uuid::from_u128(9), Hlc::default(), DeviceId::new("d")),
            title: "読書".into(),
            estimate_min: 30,
            place: crate::model::Place::Anywhere,
            energy: crate::model::Energy::Low,
            priority: crate::model::Priority::Normal,
            notes: String::new(),
            done_at: None,
            repeat: crate::model::Repeat::Never,
            scheduled: Some(crate::model::Slot {
                start: at(0, 9, 0),
                end: at(0, 9, 30),
            }),
        };
        let t = timeline(day(), &Settings::default(), &[], &[task.clone()]).unwrap();
        assert_eq!(kinds(&t), vec!["gap", "task", "gap"]);
        assert_eq!(t.entries[0].end, at(0, 8, 55), "buffered like an event");

        task.scheduled = None;
        let t = timeline(day(), &Settings::default(), &[], &[task]).unwrap();
        assert_eq!(kinds(&t), vec!["gap"]);
    }

    #[test]
    fn entries_of_other_days_are_left_out() {
        let mut deleted = event(at(0, 9, 0), at(0, 10, 0), false);
        deleted.meta.deleted = true;
        let t = timeline(
            day(),
            &Settings::default(),
            &[
                event(at(-1, 23, 0), at(-1, 23, 59), false),
                event(at(1, 9, 0), at(1, 10, 0), false),
                event(at(1, 0, 0), at(1, 1, 0), false),
                deleted,
            ],
            &[],
        )
        .unwrap();
        assert_eq!(kinds(&t), vec!["gap"]);
    }

    #[test]
    fn entries_outside_the_window_are_listed_without_gaps() {
        let mut task = scheduled_task(at(0, 23, 45), at(1, 0, 0));
        task.title = "寝る前".into();
        let t = timeline(
            day(),
            &Settings::default(),
            &[event(at(0, 3, 0), at(0, 4, 0), false)],
            &[task],
        )
        .unwrap();
        assert_eq!(kinds(&t), vec!["event", "gap", "task"]);
        assert_eq!(t.entries[1].start, at(0, 7, 0));
        assert_eq!(t.entries[1].end, t.window_end);
    }

    #[test]
    fn late_window_moves_the_span() {
        let late = Settings {
            activity_end: chrono::NaiveTime::from_hms_opt(1, 0, 0).unwrap(),
            ..Settings::default()
        };
        // 0:30 belongs to the day before; 2:00 to this day.
        let t = timeline(
            day(),
            &late,
            &[
                event(at(0, 0, 0), at(0, 0, 30), false),
                event(at(0, 2, 0), at(0, 3, 0), false),
            ],
            &[],
        )
        .unwrap();
        assert_eq!(kinds(&t), vec!["event", "gap"]);
        assert_eq!(t.entries[0].start, at(0, 2, 0));
        let span = day_span(day(), &late).unwrap();
        assert_eq!((span.start(), span.end()), (at(0, 1, 0), at(1, 1, 0)));
    }

    #[test]
    fn event_crossing_into_the_window_is_listed() {
        let t = timeline(
            day(),
            &Settings::default(),
            &[event(at(-1, 23, 0), at(0, 8, 0), false)],
            &[],
        )
        .unwrap();
        assert_eq!(kinds(&t), vec!["event", "gap"]);
    }

    #[test]
    fn day_of_follows_windows_past_midnight() {
        let normal = Settings::default();
        assert_eq!(
            day_of(at(1, 0, 30), &normal).unwrap(),
            day() + TimeDelta::days(1)
        );
        let late = Settings {
            activity_end: chrono::NaiveTime::from_hms_opt(1, 0, 0).unwrap(),
            ..Settings::default()
        };
        assert_eq!(day_of(at(1, 0, 30), &late).unwrap(), day());
        assert_eq!(
            day_of(at(1, 1, 0), &late).unwrap(),
            day() + TimeDelta::days(1)
        );
        assert_eq!(day_of(at(0, 12, 0), &late).unwrap(), day());
    }

    #[test]
    fn current_or_next_gap_picks_the_right_one() {
        let gaps = [
            Gap {
                start: at(0, 9, 0),
                end: at(0, 10, 0),
            },
            Gap {
                start: at(0, 12, 0),
                end: at(0, 13, 0),
            },
        ];
        assert_eq!(current_or_next_gap(&gaps, at(0, 8, 0)), Some(gaps[0]));
        assert_eq!(current_or_next_gap(&gaps, at(0, 9, 30)), Some(gaps[0]));
        assert_eq!(current_or_next_gap(&gaps, at(0, 10, 0)), Some(gaps[1]));
        assert_eq!(current_or_next_gap(&gaps, at(0, 13, 0)), None);
    }

    #[test]
    fn empty_day_is_one_gap() {
        let t = timeline(day(), &Settings::default(), &[], &[]).unwrap();
        let entry = &t.entries[0];
        assert_eq!(entry.kind, EntryKind::Gap { minutes: 990 });
    }
}
