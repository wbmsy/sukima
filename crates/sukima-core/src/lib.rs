//! Domain model, gap detection and rule-based suggestions.
//!
//! This crate is pure logic: it must not perform file or network I/O and must not
//! read the current time. Callers pass the current time in as an argument.

mod error;
mod gap;
mod gcache;
mod hlc;
mod hm;
mod model;
mod review;
mod suggest;
mod synclocal;
mod timeline;
mod timetable;

pub use error::CoreError;
pub use gap::{Gap, Interval, activity_window, day_span, find_gaps, gaps_for_day};
pub use gcache::GoogleCache;
pub use hlc::{Hlc, MAX_DRIFT_MS};
pub use hm::parse_hm;
pub use model::{
    CachedEvent, CalendarRef, DeviceId, Energy, Event, GapLog, GoogleLink, Meta, Place, Priority,
    Repeat, Secret, Settings, Slot, Task, TaskStatus,
};
pub use review::{DayReview, WeekReview, review_day, review_week, week_start};
pub use suggest::{Context, Location, RuleSuggester, Suggester, Suggestion};
pub use synclocal::{SyncLocal, SyncRecord};
pub use timeline::{Entry, EntryKind, Timeline, current_or_next_gap, day_of, timeline};
pub use timetable::{Class, Lesson, Period, lessons};

pub use chrono_tz::Tz;
pub use uuid::Uuid;

/// IANA time zone names for choosing a setting (the canonical regional
/// ones, plus `UTC`), sorted.
#[must_use]
pub fn time_zone_names() -> Vec<&'static str> {
    const REGIONS: [&str; 9] = [
        "Africa/",
        "America/",
        "Antarctica/",
        "Asia/",
        "Atlantic/",
        "Australia/",
        "Europe/",
        "Indian/",
        "Pacific/",
    ];
    let mut names: Vec<&'static str> = chrono_tz::TZ_VARIANTS
        .iter()
        .map(|tz| tz.name())
        .filter(|name| *name == "UTC" || REGIONS.iter().any(|r| name.starts_with(r)))
        .collect();
    names.sort_unstable();
    names
}

#[cfg(test)]
mod tests {
    #[test]
    fn time_zone_names_are_sorted_regional_names() {
        let names = super::time_zone_names();
        assert!(names.contains(&"Asia/Tokyo") && names.contains(&"UTC"));
        assert!(!names.contains(&"Japan") && !names.contains(&"US/Pacific"));
        assert!(names.windows(2).all(|w| w[0] < w[1]));
    }
}
