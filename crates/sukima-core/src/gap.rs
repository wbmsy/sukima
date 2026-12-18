//! Gap detection.

use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeDelta, TimeZone, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::model::{Event, Settings, Task};

/// A half-open time range `[start, end)` with `start <= end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Interval {
    start: DateTime<Utc>,
    end: DateTime<Utc>,
}

impl Interval {
    /// Returns `None` if `end` is before `start`.
    pub fn new(start: DateTime<Utc>, end: DateTime<Utc>) -> Option<Self> {
        (start <= end).then_some(Self { start, end })
    }

    pub fn start(self) -> DateTime<Utc> {
        self.start
    }

    pub fn end(self) -> DateTime<Utc> {
        self.end
    }

    pub fn duration(self) -> TimeDelta {
        self.end - self.start
    }
}

/// Free time between scheduled items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Gap {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
}

impl Gap {
    pub fn duration(self) -> TimeDelta {
        self.end - self.start
    }

    /// Length in whole minutes.
    pub fn minutes(self) -> i64 {
        self.duration().num_minutes()
    }
}

/// Finds the gaps in `window` not covered by `busy`.
///
/// Each busy interval is widened by `buffer` on both sides and clipped to the
/// window; overlapping or touching intervals merge. Gaps shorter than `min_gap`
/// are dropped. Runs in O(n log n).
///
/// The buffer is applied before clipping, so an event that ends just before the
/// window still blocks the buffer time at the window's start.
pub fn find_gaps(
    window: Interval,
    busy: impl IntoIterator<Item = Interval>,
    buffer: TimeDelta,
    min_gap: TimeDelta,
) -> Vec<Gap> {
    let mut spans: Vec<Interval> = busy
        .into_iter()
        .filter_map(|b| {
            let start = b.start.checked_sub_signed(buffer).unwrap_or(b.start);
            let end = b.end.checked_add_signed(buffer).unwrap_or(b.end);
            let start = start.max(window.start);
            let end = end.min(window.end);
            (start < end).then_some(Interval { start, end })
        })
        .collect();
    spans.sort_unstable();

    let mut gaps = Vec::new();
    let mut push = |start: DateTime<Utc>, end: DateTime<Utc>| {
        if end - start >= min_gap {
            gaps.push(Gap { start, end });
        }
    };
    let mut cursor = window.start;
    for span in spans {
        if span.start > cursor {
            push(cursor, span.start);
        }
        cursor = cursor.max(span.end);
    }
    if cursor < window.end {
        push(cursor, window.end);
    }
    gaps
}

/// The activity window for local `day`, in UTC.
///
/// If `activity_end` is not after `activity_start`, the window ends on the next day.
pub fn activity_window(day: NaiveDate, settings: &Settings) -> Result<Interval, CoreError> {
    let start = resolve_local(settings.tz, day.and_time(settings.activity_start))?;
    let end_day = if settings.activity_end <= settings.activity_start {
        day.succ_opt().ok_or(CoreError::DateOutOfRange)?
    } else {
        day
    };
    let end = resolve_local(settings.tz, end_day.and_time(settings.activity_end))?;
    Interval::new(start, end)
        .filter(|w| w.start < w.end)
        .ok_or(CoreError::EmptyWindow)
}

/// The stretch of time that belongs to local `day`: from local midnight to the
/// next one, pushed later where an activity window runs past midnight (with a
/// window of 7:00–1:00, 0:30 belongs to the day before).
///
/// It always contains the activity window. Events and tasks outside the window
/// but inside this span (say, at 3:00) are still shown for the day.
pub fn day_span(day: NaiveDate, settings: &Settings) -> Result<Interval, CoreError> {
    let next = day.succ_opt().ok_or(CoreError::DateOutOfRange)?;
    let prev = day.pred_opt().ok_or(CoreError::DateOutOfRange)?;
    let start = resolve_local(settings.tz, day.and_time(chrono::NaiveTime::MIN))?
        .max(activity_window(prev, settings)?.end());
    let end = resolve_local(settings.tz, next.and_time(chrono::NaiveTime::MIN))?
        .max(activity_window(day, settings)?.end());
    Interval::new(start, end).ok_or(CoreError::EmptyWindow)
}

/// Finds the gaps on local `day` from events of every calendar and the
/// time set aside for tasks.
///
/// Deleted events and events whose end is before their start are skipped.
/// All-day events are skipped when `settings.ignore_all_day` is set.
pub fn gaps_for_day(
    day: NaiveDate,
    settings: &Settings,
    events: &[Event],
    tasks: &[Task],
) -> Result<Vec<Gap>, CoreError> {
    let window = activity_window(day, settings)?;
    let busy = events
        .iter()
        .filter(|e| !e.meta.deleted && (!e.all_day || !settings.ignore_all_day))
        .filter_map(|e| Interval::new(e.start, e.end))
        .chain(
            tasks
                .iter()
                .filter(|t| !t.meta.deleted)
                .filter_map(|t| t.scheduled)
                .filter_map(|s| Interval::new(s.start, s.end)),
        );
    Ok(find_gaps(
        window,
        busy,
        TimeDelta::minutes(i64::from(settings.buffer_min)),
        TimeDelta::minutes(i64::from(settings.min_gap_min)),
    ))
}

/// Maps a local time to UTC. Ambiguous times (DST fall-back) take the earlier
/// instant; nonexistent times (DST spring-forward) move to the first valid time
/// after the transition.
fn resolve_local(tz: Tz, naive: NaiveDateTime) -> Result<DateTime<Utc>, CoreError> {
    const STEP_MIN: i64 = 15;
    const MAX_STEPS: i64 = 16;
    for step in 0..=MAX_STEPS {
        let candidate = naive
            .checked_add_signed(TimeDelta::minutes(step * STEP_MIN))
            .ok_or(CoreError::DateOutOfRange)?;
        if let Some(t) = tz.from_local_datetime(&candidate).earliest() {
            return Ok(t.to_utc());
        }
    }
    Err(CoreError::NonexistentLocalTime(naive))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hlc::Hlc;
    use crate::model::{CalendarRef, DeviceId, Meta};
    use chrono::NaiveTime;
    use uuid::Uuid;

    const DAY: (i32, u32, u32) = (2026, 12, 11);

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(DAY.0, DAY.1, DAY.2).unwrap()
    }

    /// Tokyo local time on `DAY` plus `day_offset` days.
    fn at(day_offset: i64, h: u32, m: u32) -> DateTime<Utc> {
        let d = day() + TimeDelta::days(day_offset);
        Tz::Asia__Tokyo
            .from_local_datetime(&d.and_hms_opt(h, m, 0).unwrap())
            .unwrap()
            .to_utc()
    }

    fn event(start: DateTime<Utc>, end: DateTime<Utc>) -> Event {
        Event {
            meta: Meta::new(Uuid::nil(), Hlc::default(), DeviceId::new("d")),
            calendar: CalendarRef::Google("primary".into()),
            title: "event".into(),
            start,
            end,
            all_day: false,
            color: String::new(),
            notes: String::new(),
        }
    }

    fn google(start: DateTime<Utc>, end: DateTime<Utc>) -> Event {
        Event {
            calendar: CalendarRef::Google("primary".into()),
            ..event(start, end)
        }
    }

    fn gap(start: DateTime<Utc>, end: DateTime<Utc>) -> Gap {
        Gap { start, end }
    }

    /// 7:00–23:30, buffer 5, min gap 5 (the defaults).
    fn settings() -> Settings {
        Settings::default()
    }

    fn no_buffer() -> Settings {
        Settings {
            buffer_min: 0,
            min_gap_min: 0,
            ..Settings::default()
        }
    }

    fn gaps(settings: &Settings, events: &[Event]) -> Vec<Gap> {
        gaps_for_day(day(), settings, events, &[]).unwrap()
    }

    #[test]
    fn empty_day_is_one_gap() {
        assert_eq!(
            gaps(&settings(), &[]),
            vec![gap(at(0, 7, 0), at(0, 23, 30))]
        );
    }

    #[test]
    fn single_event_with_buffer() {
        let got = gaps(&settings(), &[event(at(0, 10, 0), at(0, 11, 0))]);
        assert_eq!(
            got,
            vec![
                gap(at(0, 7, 0), at(0, 9, 55)),
                gap(at(0, 11, 5), at(0, 23, 30))
            ]
        );
    }

    #[test]
    fn sukima_and_google_events_are_combined() {
        let got = gaps(
            &no_buffer(),
            &[
                google(at(0, 8, 0), at(0, 12, 0)),
                event(at(0, 13, 0), at(0, 23, 0)),
            ],
        );
        assert_eq!(
            got,
            vec![
                gap(at(0, 7, 0), at(0, 8, 0)),
                gap(at(0, 12, 0), at(0, 13, 0)),
                gap(at(0, 23, 0), at(0, 23, 30)),
            ]
        );
    }

    #[test]
    fn deleted_events_are_ignored() {
        let mut e = event(at(0, 8, 0), at(0, 20, 0));
        e.meta.deleted = true;
        let got = gaps(&settings(), &[e]);
        assert_eq!(got, vec![gap(at(0, 7, 0), at(0, 23, 30))]);
    }

    #[test]
    fn event_spanning_midnight_is_clipped() {
        let got = gaps(&settings(), &[event(at(-1, 22, 0), at(0, 8, 0))]);
        assert_eq!(got, vec![gap(at(0, 8, 5), at(0, 23, 30))]);
        let got = gaps(&settings(), &[event(at(0, 23, 0), at(1, 2, 0))]);
        assert_eq!(got, vec![gap(at(0, 7, 0), at(0, 22, 55))]);
    }

    #[test]
    fn all_day_events_are_ignored_by_default() {
        let mut e = event(at(0, 0, 0), at(1, 0, 0));
        e.all_day = true;
        assert_eq!(
            gaps(&settings(), std::slice::from_ref(&e)),
            vec![gap(at(0, 7, 0), at(0, 23, 30))]
        );
        let respect = Settings {
            ignore_all_day: false,
            ..settings()
        };
        assert_eq!(gaps(&respect, &[e]), vec![]);
    }

    #[test]
    fn zero_minute_event_splits_only_with_buffer() {
        let e = event(at(0, 12, 0), at(0, 12, 0));
        assert_eq!(
            gaps(&no_buffer(), std::slice::from_ref(&e)),
            vec![gap(at(0, 7, 0), at(0, 23, 30))]
        );
        assert_eq!(
            gaps(&settings(), &[e]),
            vec![
                gap(at(0, 7, 0), at(0, 11, 55)),
                gap(at(0, 12, 5), at(0, 23, 30))
            ]
        );
    }

    #[test]
    fn overlapping_and_contained_events_merge() {
        let got = gaps(
            &no_buffer(),
            &[
                event(at(0, 9, 0), at(0, 12, 0)),
                event(at(0, 10, 0), at(0, 11, 0)),
                event(at(0, 9, 0), at(0, 12, 0)),
                event(at(0, 11, 30), at(0, 13, 0)),
            ],
        );
        assert_eq!(
            got,
            vec![
                gap(at(0, 7, 0), at(0, 9, 0)),
                gap(at(0, 13, 0), at(0, 23, 30))
            ]
        );
    }

    #[test]
    fn touching_events_leave_no_gap() {
        let got = gaps(
            &no_buffer(),
            &[
                event(at(0, 9, 0), at(0, 10, 0)),
                event(at(0, 10, 0), at(0, 11, 0)),
            ],
        );
        assert_eq!(
            got,
            vec![
                gap(at(0, 7, 0), at(0, 9, 0)),
                gap(at(0, 11, 0), at(0, 23, 30))
            ]
        );
    }

    #[test]
    fn events_outside_the_window_are_ignored() {
        let got = gaps(
            &settings(),
            &[
                event(at(0, 3, 0), at(0, 5, 0)),
                event(at(0, 23, 45), at(1, 1, 0)),
            ],
        );
        assert_eq!(got, vec![gap(at(0, 7, 0), at(0, 23, 30))]);
    }

    #[test]
    fn buffer_of_event_just_before_window_blocks_window_start() {
        let got = gaps(&settings(), &[event(at(0, 6, 0), at(0, 6, 58))]);
        assert_eq!(got, vec![gap(at(0, 7, 3), at(0, 23, 30))]);
    }

    #[test]
    fn short_gaps_are_dropped() {
        // Events at 9:00–10:00 and 10:14–11:00 with 5 min buffer leave 10:05–10:09 (4 min).
        let got = gaps(
            &settings(),
            &[
                event(at(0, 9, 0), at(0, 10, 0)),
                event(at(0, 10, 14), at(0, 11, 0)),
            ],
        );
        assert!(got.iter().all(|g| g.start != at(0, 10, 5)));
        // 10:15 leaves exactly 5 min, which is kept.
        let got = gaps(
            &settings(),
            &[
                event(at(0, 9, 0), at(0, 10, 0)),
                event(at(0, 10, 15), at(0, 11, 0)),
            ],
        );
        assert!(got.contains(&gap(at(0, 10, 5), at(0, 10, 10))));
    }

    #[test]
    fn inverted_events_are_skipped() {
        let got = gaps(&settings(), &[event(at(0, 12, 0), at(0, 10, 0))]);
        assert_eq!(got, vec![gap(at(0, 7, 0), at(0, 23, 30))]);
    }

    #[test]
    fn window_can_end_after_midnight() {
        let late = Settings {
            activity_end: NaiveTime::from_hms_opt(1, 0, 0).unwrap(),
            ..no_buffer()
        };
        let got = gaps(&late, &[event(at(0, 23, 0), at(0, 23, 30))]);
        assert_eq!(
            got,
            vec![
                gap(at(0, 7, 0), at(0, 23, 0)),
                gap(at(0, 23, 30), at(1, 1, 0))
            ]
        );
    }

    #[test]
    fn window_start_in_dst_gap_moves_to_transition() {
        // 2026-03-08 02:00 does not exist in New York (clocks jump to 03:00 EDT).
        let ny = Settings {
            tz: Tz::America__New_York,
            activity_start: NaiveTime::from_hms_opt(2, 30, 0).unwrap(),
            ..Settings::default()
        };
        let w = activity_window(NaiveDate::from_ymd_opt(2026, 3, 8).unwrap(), &ny).unwrap();
        let expected = Tz::America__New_York
            .with_ymd_and_hms(2026, 3, 8, 3, 0, 0)
            .unwrap()
            .to_utc();
        assert_eq!(w.start(), expected);
    }

    #[test]
    fn gap_minutes() {
        assert_eq!(gap(at(0, 10, 0), at(0, 10, 15)).minutes(), 15);
    }
}
