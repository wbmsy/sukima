//! A school timetable turned into dated lessons, for adding them as events
//! in one go. It is only an input aid: the result is plain events.

use chrono::{Datelike, NaiveDate, NaiveTime, Weekday};

/// The times of one period (1限, 2限, …).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Period {
    pub start: NaiveTime,
    pub end: NaiveTime,
}

/// A class held every week on `weekday` in period `period` (0 is the first).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Class {
    pub weekday: Weekday,
    pub period: usize,
    pub title: String,
}

/// One lesson on a date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lesson {
    pub date: NaiveDate,
    pub start: NaiveTime,
    pub end: NaiveTime,
    pub title: String,
}

/// Every lesson from `from` to `to` (both included), by date and then start.
///
/// Classes with a blank title, a period that does not exist, or a period
/// whose end is not after its start are skipped (the caller checks those
/// first to explain them).
#[must_use]
pub fn lessons(
    from: NaiveDate,
    to: NaiveDate,
    periods: &[Period],
    classes: &[Class],
) -> Vec<Lesson> {
    let usable: Vec<(&Class, Period)> = classes
        .iter()
        .filter(|c| !c.title.trim().is_empty())
        .filter_map(|c| Some((c, *periods.get(c.period)?)))
        .filter(|(_, p)| p.start < p.end)
        .collect();
    let mut out = Vec::new();
    for date in from.iter_days().take_while(|d| *d <= to) {
        let mut day: Vec<Lesson> = usable
            .iter()
            .filter(|(c, _)| c.weekday == date.weekday())
            .map(|(c, p)| Lesson {
                date,
                start: p.start,
                end: p.end,
                title: c.title.trim().to_owned(),
            })
            .collect();
        day.sort_by_key(|l| l.start);
        out.extend(day);
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn hm(h: u32, m: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(h, m, 0).unwrap()
    }

    fn date(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2027, 4, d).unwrap()
    }

    fn periods() -> Vec<Period> {
        vec![
            Period {
                start: hm(9, 0),
                end: hm(10, 30),
            },
            Period {
                start: hm(10, 40),
                end: hm(12, 10),
            },
            // Not set up yet.
            Period {
                start: hm(0, 0),
                end: hm(0, 0),
            },
        ]
    }

    fn class(weekday: Weekday, period: usize, title: &str) -> Class {
        Class {
            weekday,
            period,
            title: title.into(),
        }
    }

    #[test]
    fn classes_repeat_on_their_weekday_in_the_range() {
        // 2027-04-05 is a Monday; up to the next Monday.
        let got = lessons(
            date(5),
            date(12),
            &periods(),
            &[
                class(Weekday::Mon, 1, " 英語 "),
                class(Weekday::Mon, 0, "数学"),
                class(Weekday::Wed, 0, "物理"),
            ],
        );
        let short: Vec<(u32, &str, NaiveTime)> = got
            .iter()
            .map(|l| (l.date.day(), l.title.as_str(), l.start))
            .collect();
        assert_eq!(
            short,
            vec![
                (5, "数学", hm(9, 0)),
                (5, "英語", hm(10, 40)),
                (7, "物理", hm(9, 0)),
                (12, "数学", hm(9, 0)),
                (12, "英語", hm(10, 40)),
            ]
        );
        assert_eq!(got[1].end, hm(12, 10));
    }

    #[test]
    fn blank_and_unusable_classes_are_skipped() {
        let got = lessons(
            date(5),
            date(11),
            &periods(),
            &[
                class(Weekday::Mon, 0, "  "),
                class(Weekday::Mon, 2, "時間なし"),
                class(Weekday::Mon, 9, "ない時限"),
            ],
        );
        assert_eq!(got, Vec::<Lesson>::new());
    }

    #[test]
    fn an_empty_range_has_no_lessons() {
        let got = lessons(
            date(6),
            date(5),
            &periods(),
            &[class(Weekday::Mon, 0, "数学")],
        );
        assert_eq!(got, Vec::<Lesson>::new());
    }
}
