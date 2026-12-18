//! Property tests for gap detection.

#![allow(clippy::unwrap_used)]

use chrono::{DateTime, TimeDelta, Utc};
use proptest::prelude::*;
use sukima_core::{Gap, Interval, find_gaps};

const WINDOW_MIN: i64 = 16 * 60;

fn base() -> DateTime<Utc> {
    DateTime::from_timestamp(1_796_950_800, 0).unwrap()
}

fn t(min: i64) -> DateTime<Utc> {
    base() + TimeDelta::minutes(min)
}

fn window() -> Interval {
    Interval::new(t(0), t(WINDOW_MIN)).unwrap()
}

/// Events may start before the window and end after it.
fn events() -> impl Strategy<Value = Vec<Interval>> {
    prop::collection::vec((-120i64..WINDOW_MIN + 120, 0i64..240), 0..40).prop_map(|v| {
        v.into_iter()
            .map(|(start, len)| Interval::new(t(start), t(start + len)).unwrap())
            .collect()
    })
}

fn overlaps(g: &Gap, start: DateTime<Utc>, end: DateTime<Utc>) -> bool {
    start < end && g.start < end && start < g.end
}

fn buffered(e: &Interval, buffer: i64) -> (DateTime<Utc>, DateTime<Utc>) {
    (
        e.start() - TimeDelta::minutes(buffer),
        e.end() + TimeDelta::minutes(buffer),
    )
}

proptest! {
    #[test]
    fn gaps_do_not_overlap_events(events in events(), buffer in 0i64..15, min_gap in 0i64..30) {
        let gaps = find_gaps(window(), events.clone(), TimeDelta::minutes(buffer), TimeDelta::minutes(min_gap));
        for g in &gaps {
            for e in &events {
                let (s, e) = buffered(e, buffer);
                prop_assert!(!overlaps(g, s, e), "gap {g:?} overlaps busy {s}..{e}");
            }
        }
    }

    #[test]
    fn gaps_are_inside_the_window_sorted_and_long_enough(
        events in events(), buffer in 0i64..15, min_gap in 0i64..30,
    ) {
        let w = window();
        let gaps = find_gaps(w, events, TimeDelta::minutes(buffer), TimeDelta::minutes(min_gap));
        for g in &gaps {
            prop_assert!(w.start() <= g.start && g.end <= w.end());
            prop_assert!(g.start < g.end);
            prop_assert!(g.duration() >= TimeDelta::minutes(min_gap));
        }
        for pair in gaps.windows(2) {
            prop_assert!(pair[0].end < pair[1].start);
        }
    }

    #[test]
    fn every_free_minute_is_in_a_gap(events in events(), buffer in 0i64..15) {
        let gaps = find_gaps(window(), events.clone(), TimeDelta::minutes(buffer), TimeDelta::zero());
        for m in 0..WINDOW_MIN {
            // Inputs are whole minutes, so the middle of each minute decides it.
            let point = t(m) + TimeDelta::seconds(30);
            let busy = events.iter().any(|e| {
                let (s, e) = buffered(e, buffer);
                s <= point && point < e
            });
            let free = gaps.iter().any(|g| g.start <= point && point < g.end);
            prop_assert!(busy != free, "minute {m}: busy={busy} free={free}");
        }
    }
}
