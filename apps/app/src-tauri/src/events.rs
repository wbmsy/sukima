//! Adding and editing events from the app (the rules are in `sukima_store`).

use chrono::{DateTime, NaiveDate, NaiveTime, Timelike, Utc};
use serde::{Deserialize, Serialize};
use sukima_core::{CalendarRef, day_of};
use sukima_store::{EventChange, NewEvent, Store, When};

use crate::AppError;
use crate::view::SUKIMA_COLOR;

/// A calendar an event can be put in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CalendarChoice {
    /// `sukima` or `google:<id>`.
    pub value: String,
    pub name: String,
    /// The calendar's color (what an event without its own color shows).
    pub color: String,
}

/// What the event form shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EventForm {
    /// `None` for a new event.
    pub id: Option<String>,
    pub title: String,
    pub date: NaiveDate,
    /// The day it ends: the last day of an all-day event, the day of the
    /// end time otherwise.
    pub end_date: NaiveDate,
    pub all_day: bool,
    /// "HH:MM"
    pub start: String,
    pub end: String,
    pub calendar: String,
    /// `#rrggbb`, or empty for the calendar's color.
    pub color: String,
    pub notes: String,
    /// False for events that cannot be changed (holidays, Google
    /// birthdays…): shown only.
    pub editable: bool,
    /// Why it cannot be changed (empty when editable).
    pub read_only: String,
    pub calendars: Vec<CalendarChoice>,
}

/// What the form sends back.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct EventInput {
    pub id: Option<String>,
    pub title: String,
    pub date: NaiveDate,
    /// As in [`EventForm::end_date`]; without it an all-day event lasts one
    /// day (or keeps its days) and an end before the start is the next day.
    #[serde(default)]
    pub end_date: Option<NaiveDate>,
    pub all_day: bool,
    pub start: String,
    pub end: String,
    pub calendar: String,
    pub color: String,
    pub notes: String,
}

fn hm(t: NaiveTime) -> String {
    t.format("%H:%M").to_string()
}

fn parse_hm(s: &str, what: &str) -> Result<NaiveTime, AppError> {
    sukima_core::parse_hm(s).ok_or_else(|| {
        AppError::new(format!(
            "{what}の時刻が正しくありません（00:00〜23:59 で入力してください）"
        ))
    })
}

fn sukima_choice() -> CalendarChoice {
    CalendarChoice {
        value: CalendarRef::Sukima.to_string(),
        name: "sukima（Googleには送らない）".to_owned(),
        color: SUKIMA_COLOR.to_owned(),
    }
}

/// sukima and the writable Google calendars.
fn choices(store: &Store) -> Result<Vec<CalendarChoice>, AppError> {
    let mut list = vec![sukima_choice()];
    list.extend(
        store
            .google_calendars()?
            .into_iter()
            .filter(sukima_store::GoogleCalendar::writable)
            .map(|c| CalendarChoice {
                value: CalendarRef::Google(c.id).to_string(),
                name: format!("Google：{}", c.name),
                color: if c.color.is_empty() {
                    SUKIMA_COLOR.to_owned()
                } else {
                    c.color
                },
            }),
    );
    Ok(list)
}

/// A blank form for `date`: the next full hour for one hour when it is
/// today, otherwise 09:00–10:00.
pub fn new_form(store: &Store, date: NaiveDate, now: DateTime<Utc>) -> Result<EventForm, AppError> {
    let settings = store.settings()?;
    let today = day_of(now, &settings)?;
    let start_hour = if date == today {
        (now.with_timezone(&settings.tz).hour() + 1).min(23)
    } else {
        9
    };
    let start = NaiveTime::from_hms_opt(start_hour, 0, 0).unwrap_or(NaiveTime::MIN);
    let end = NaiveTime::from_hms_opt((start_hour + 1) % 24, 0, 0).unwrap_or(NaiveTime::MIN);
    Ok(EventForm {
        id: None,
        title: String::new(),
        date,
        // 23:00 starts end the next day.
        end_date: if end < start {
            date.succ_opt().unwrap_or(date)
        } else {
            date
        },
        all_day: false,
        start: hm(start),
        end: hm(end),
        calendar: store.default_event_calendar(&settings)?.to_string(),
        color: String::new(),
        notes: String::new(),
        editable: true,
        read_only: String::new(),
        calendars: choices(store)?,
    })
}

pub fn form(store: &Store, id: &str) -> Result<EventForm, AppError> {
    let settings = store.settings()?;
    let event = store.find_event(id)?;
    let calendars = choices(store)?;
    let calendar = event.calendar.to_string();
    let read_only = match store.read_only_reason(&event)? {
        Some(reason) => reason,
        None if !calendars.iter().any(|c| c.value == calendar) => {
            "このカレンダーの予定は変更できません".to_owned()
        }
        None => String::new(),
    };
    let editable = read_only.is_empty();
    let start = event.start.with_timezone(&settings.tz);
    let end = event.end.with_timezone(&settings.tz);
    Ok(EventForm {
        id: Some(event.meta.id.to_string()),
        title: event.title,
        date: start.date_naive(),
        end_date: if event.all_day {
            // Ends at midnight after its last day.
            end.date_naive()
                .pred_opt()
                .unwrap_or(end.date_naive())
                .max(start.date_naive())
        } else {
            end.date_naive()
        },
        all_day: event.all_day,
        start: hm(start.time()),
        end: hm(end.time()),
        calendar,
        color: event.color,
        notes: event.notes,
        editable,
        read_only,
        calendars,
    })
}

/// Saves the form: a new event, or the changes (and calendar) of one.
/// Returns the event's date, for the screen to show.
pub fn save(
    store: &mut Store,
    input: EventInput,
    now: DateTime<Utc>,
) -> Result<NaiveDate, AppError> {
    let settings = store.settings()?;
    let times = if input.all_day {
        None
    } else {
        Some((
            parse_hm(&input.start, "開始")?,
            parse_hm(&input.end, "終了")?,
        ))
    };
    let Some(id) = input.id else {
        let when = match (times, input.end_date) {
            (None, None) => When::AllDay(input.date),
            (None, Some(last)) => When::AllDays {
                first: input.date,
                last,
            },
            (Some((start, end)), None) => When::Timed {
                date: input.date,
                start,
                end,
            },
            (Some((start, end)), Some(last)) => When::Span {
                start: input.date.and_time(start),
                end: last.and_time(end),
            },
        };
        store.add_event(
            NewEvent {
                title: input.title,
                calendar: Some(input.calendar),
                when,
                color: input.color,
                notes: input.notes,
            },
            &settings,
            now,
        )?;
        return Ok(input.date);
    };
    let current = store.find_event(&id)?;
    let change = EventChange {
        title: Some(input.title),
        date: Some(input.date),
        start: times.map(|t| t.0),
        end: times.map(|t| t.1),
        end_date: input.end_date,
        // An all-day event that stays all-day keeps its length (only the
        // date moves); a timed one that becomes all-day is one day.
        all_day: input.all_day && !current.all_day,
        color: Some(input.color),
        notes: Some(input.notes),
    };
    store.edit_event(&id, &change, &settings, now)?;
    if input.calendar != current.calendar.to_string() {
        store.move_event(&id, &input.calendar, now)?;
    }
    Ok(input.date)
}

pub fn remove(store: &mut Store, id: &str, now: DateTime<Utc>) -> Result<(), AppError> {
    store.remove_event(id, now)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::assert_is_empty)]

    use chrono::TimeZone;

    use super::*;

    fn now() -> DateTime<Utc> {
        // 2026-12-17 10:30 in Tokyo.
        Utc.with_ymd_and_hms(2026, 12, 17, 1, 30, 0).unwrap()
    }

    fn input(title: &str, all_day: bool, start: &str, end: &str) -> EventInput {
        EventInput {
            id: None,
            title: title.to_owned(),
            date: NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(),
            end_date: None,
            all_day,
            start: start.to_owned(),
            end: end.to_owned(),
            calendar: "sukima".to_owned(),
            color: String::new(),
            notes: String::new(),
        }
    }

    #[test]
    fn new_form_starts_at_the_next_hour_today() {
        let mut store = Store::open_in_memory().unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        // Not logged in to Google: sukima.
        let f = new_form(&store, today, now()).unwrap();
        assert_eq!(f.calendar, "sukima");
        store
            .replace_google_calendars(&[sukima_store::GoogleCalendar {
                id: "me@example.com".into(),
                name: "me".into(),
                access_role: "owner".into(),
                primary: true,
                color: String::new(),
                visible: true,
            }])
            .unwrap();
        let f = new_form(&store, today, now()).unwrap();
        assert_eq!((f.start.as_str(), f.end.as_str()), ("11:00", "12:00"));
        assert_eq!(f.calendar, "google:me@example.com");
        assert_eq!(f.calendars.len(), 2);
        assert_eq!(f.calendars[0].value, "sukima");
        let other = new_form(&store, today.succ_opt().unwrap(), now()).unwrap();
        assert_eq!(other.start, "09:00");
    }

    #[test]
    fn add_edit_and_remove() {
        let mut store = Store::open_in_memory().unwrap();
        save(&mut store, input("会議", false, "13:00", "14:30"), now()).unwrap();
        let day = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        let settings = store.settings().unwrap();
        let events = store.day_events(day, &settings).unwrap();
        assert_eq!(events.len(), 1);
        let id = events[0].meta.id.to_string();

        let f = form(&store, &id).unwrap();
        assert_eq!(
            (f.start.as_str(), f.end.as_str(), f.all_day),
            ("13:00", "14:30", false)
        );
        assert!(f.editable);

        // Make it all-day, then rename it.
        let mut change = input("会議（終日）", true, "", "");
        change.id = Some(id.clone());
        save(&mut store, change, now()).unwrap();
        let f = form(&store, &id).unwrap();
        assert!(f.all_day);
        assert_eq!(f.title, "会議（終日）");

        remove(&mut store, &id, now()).unwrap();
        assert!(store.day_events(day, &settings).unwrap().is_empty());
    }

    #[test]
    fn events_over_several_days() {
        let mut store = Store::open_in_memory().unwrap();
        let d = |day| NaiveDate::from_ymd_opt(2026, 12, day).unwrap();
        let settings = store.settings().unwrap();
        let only = |store: &Store, day| {
            let events = store.day_events(d(day), &settings).unwrap();
            assert_eq!(events.len(), 1, "{day}");
            events[0].meta.id.to_string()
        };

        // A trip, 18th 10:00 to 20th 18:00.
        let mut trip = input("旅行", false, "10:00", "18:00");
        trip.end_date = Some(d(20));
        save(&mut store, trip, now()).unwrap();
        let id = only(&store, 19);
        let f = form(&store, &id).unwrap();
        assert_eq!((f.date, f.end_date), (d(18), d(20)));
        assert_eq!((f.start.as_str(), f.end.as_str()), ("10:00", "18:00"));
        remove(&mut store, &id, now()).unwrap();

        // All-day, 18th to 20th; then one day longer.
        let mut camp = input("合宿", true, "", "");
        camp.end_date = Some(d(20));
        save(&mut store, camp.clone(), now()).unwrap();
        let id = only(&store, 20);
        assert_eq!(form(&store, &id).unwrap().end_date, d(20));
        camp.id = Some(id.clone());
        camp.end_date = Some(d(21));
        save(&mut store, camp, now()).unwrap();
        assert_eq!(form(&store, &id).unwrap().end_date, d(21));
        // A one-day all-day event ends on its own day.
        let mut one = input("休み", true, "", "");
        one.date = d(25);
        save(&mut store, one, now()).unwrap();
        let id = only(&store, 25);
        assert_eq!(form(&store, &id).unwrap().end_date, d(25));

        // Ending before the start.
        let mut bad = input("x", false, "10:00", "09:00");
        bad.end_date = Some(d(18));
        let e = save(&mut store, bad, now()).unwrap_err();
        assert!(e.message.contains("後にして"), "{}", e.message);
    }

    #[test]
    fn bad_input_is_explained() {
        let mut store = Store::open_in_memory().unwrap();
        let e = save(&mut store, input("x", false, "9時", "10:00"), now()).unwrap_err();
        assert!(e.message.contains("00:00〜23:59"), "{}", e.message);
        let e = save(&mut store, input(" ", false, "09:00", "10:00"), now()).unwrap_err();
        assert_eq!(e.message, "タイトルを入力してください");
        let e = save(&mut store, input("x", false, "09:00", "09:00"), now()).unwrap_err();
        assert_eq!(e.message, "開始と終了が同じ時刻です");
        let mut colored = input("x", false, "09:00", "10:00");
        colored.color = "blue".to_owned();
        let e = save(&mut store, colored, now()).unwrap_err();
        assert!(e.message.contains("#rrggbb"), "{}", e.message);
    }
}
