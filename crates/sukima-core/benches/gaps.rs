//! Benchmark: one day of gap detection (target: under 1 ms).

#![allow(clippy::unwrap_used)]

use std::hint::black_box;

use chrono::{NaiveDate, TimeDelta, TimeZone};
use criterion::{Criterion, criterion_group, criterion_main};
use sukima_core::{CalendarRef, DeviceId, Event, Hlc, Meta, Settings, Tz, Uuid, gaps_for_day};

fn day_with(count: usize) -> (NaiveDate, Vec<Event>) {
    let day = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
    let start = Tz::Asia__Tokyo
        .with_ymd_and_hms(2026, 12, 11, 6, 0, 0)
        .unwrap()
        .to_utc();
    // Deterministic pseudo-random layout: overlapping, unsorted, some outside the window.
    let mut seed: u64 = 0x5eed;
    let mut next = move |max: i64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        i64::try_from(seed >> 33).unwrap() % max
    };
    let events = (0..count)
        .map(|i| {
            let s = start + TimeDelta::minutes(next(19 * 60));
            Event {
                meta: Meta::new(Uuid::nil(), Hlc::default(), DeviceId::new("bench")),
                calendar: CalendarRef::Google(format!("cal{}", i % 3)),
                title: "event".into(),
                start: s,
                end: s + TimeDelta::minutes(next(90)),
                all_day: false,
                color: String::new(),
                notes: String::new(),
            }
        })
        .collect();
    (day, events)
}

fn bench(c: &mut Criterion) {
    let settings = Settings::default();
    for count in [15, 70, 700] {
        let (day, events) = day_with(count);
        c.bench_function(&format!("gaps_for_day/{count}"), |b| {
            b.iter(|| gaps_for_day(black_box(day), &settings, black_box(&events), &[]));
        });
    }
}

criterion_group!(benches, bench);
criterion_main!(benches);
