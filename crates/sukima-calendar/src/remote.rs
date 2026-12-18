//! Google events: the API's JSON shape, conversion to and from sukima events,
//! and the operations the sync engine needs from Google.

use chrono::{DateTime, FixedOffset, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use sukima_core::{Event, Tz};

use crate::Result;

/// An event as returned by the Calendar API (only the fields sukima uses).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoogleEvent {
    pub id: String,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub etag: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub start: Option<EventTime>,
    #[serde(default)]
    pub end: Option<EventTime>,
    /// Last modification time on Google.
    #[serde(default)]
    pub updated: Option<DateTime<Utc>>,
    #[serde(default)]
    pub event_type: Option<String>,
    #[serde(default)]
    pub recurring_event_id: Option<String>,
}

/// `start` / `end` of a Google event: `dateTime` for timed events, `date` for
/// all-day events.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventTime {
    #[serde(default)]
    pub date_time: Option<DateTime<FixedOffset>>,
    #[serde(default)]
    pub date: Option<NaiveDate>,
    #[serde(default, skip_serializing)]
    pub time_zone: Option<String>,
}

impl GoogleEvent {
    pub fn is_cancelled(&self) -> bool {
        self.status.as_deref() == Some("cancelled")
    }

    /// Event types sukima does not show: working-location markers are not
    /// appointments.
    pub fn is_ignored_type(&self) -> bool {
        self.event_type.as_deref() == Some("workingLocation")
    }
}

/// The parts of a Google event that sukima stores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteFields {
    pub title: String,
    pub notes: String,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub all_day: bool,
}

/// Converts a Google event. Returns `None` for cancelled events and events
/// without usable times. All-day dates are placed at local midnight in `tz`.
pub fn remote_fields(event: &GoogleEvent, tz: Tz) -> Option<RemoteFields> {
    if event.is_cancelled() {
        return None;
    }
    let start = event.start.as_ref()?;
    let end = event.end.as_ref()?;
    let (start, end, all_day) = match (start.date_time, end.date_time, start.date, end.date) {
        (Some(s), Some(e), _, _) => (s.to_utc(), e.to_utc(), false),
        (_, _, Some(s), Some(e)) => (local_midnight(s, tz)?, local_midnight(e, tz)?, true),
        _ => return None,
    };
    Some(RemoteFields {
        title: event.summary.clone().unwrap_or_default(),
        notes: event.description.clone().unwrap_or_default(),
        start,
        end,
        all_day,
    })
}

fn local_midnight(date: NaiveDate, tz: Tz) -> Option<DateTime<Utc>> {
    tz.from_local_datetime(&date.and_hms_opt(0, 0, 0)?)
        .earliest()
        .map(|t| t.to_utc())
}

/// Request body for insert and patch.
pub fn event_body(event: &Event, tz: Tz) -> serde_json::Value {
    let time = |t: DateTime<Utc>| {
        if event.all_day {
            serde_json::json!({ "date": t.with_timezone(&tz).date_naive().to_string() })
        } else {
            serde_json::json!({ "dateTime": t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true) })
        }
    };
    serde_json::json!({
        "summary": event.title,
        "description": event.notes,
        "start": time(event.start),
        "end": time(event.end),
    })
}

/// Request body for patch: like [`event_body`], but also clears the other
/// time field (`dateTime` for all-day events, `date` for timed ones), since
/// patch merges nested objects and an event may switch between the two.
pub fn patch_body(event: &Event, tz: Tz) -> serde_json::Value {
    let mut body = event_body(event, tz);
    let other = if event.all_day { "dateTime" } else { "date" };
    for key in ["start", "end"] {
        body[key][other] = serde_json::Value::Null;
    }
    body
}

/// How to list a calendar's events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListMode<'a> {
    /// Everything from `time_min` on; ends with a new sync token.
    Full { time_min: DateTime<Utc> },
    /// Only changes (including deletions) since the token was issued.
    Incremental { sync_token: &'a str },
}

/// All pages of a listing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EventPage {
    pub events: Vec<GoogleEvent>,
    pub next_sync_token: Option<String>,
}

/// What the sync engine needs from Google. Implemented by
/// [`GoogleClient`](crate::GoogleClient); tests use an in-memory fake.
pub trait RemoteCalendar {
    /// Lists events with recurring events expanded into instances. Returns
    /// [`CalendarError::SyncTokenExpired`](crate::CalendarError::SyncTokenExpired)
    /// when an incremental token is no longer valid.
    fn list_events(&self, calendar_id: &str, mode: ListMode<'_>) -> Result<EventPage>;
    fn get_event(&self, calendar_id: &str, event_id: &str) -> Result<GoogleEvent>;
    fn insert_event(&self, calendar_id: &str, body: &serde_json::Value) -> Result<GoogleEvent>;
    /// Patches an event. With `if_match`, fails with
    /// [`CalendarError::Conflict`](crate::CalendarError::Conflict) if the event
    /// changed on Google since that etag.
    fn patch_event(
        &self,
        calendar_id: &str,
        event_id: &str,
        body: &serde_json::Value,
        if_match: Option<&str>,
    ) -> Result<GoogleEvent>;
    /// Deletes an event. An event that is already gone is not an error.
    fn delete_event(&self, calendar_id: &str, event_id: &str) -> Result<()>;
    fn move_event(&self, from: &str, event_id: &str, to: &str) -> Result<GoogleEvent>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use sukima_core::{CalendarRef, DeviceId, Hlc, Meta, Uuid};

    fn parse(json: &str) -> GoogleEvent {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn timed_event() {
        let e = parse(
            r#"{"id":"a","status":"confirmed","etag":"\"1\"","summary":"会議","description":"部屋A",
                "start":{"dateTime":"2026-12-11T10:00:00+09:00","timeZone":"Asia/Tokyo"},
                "end":{"dateTime":"2026-12-11T11:00:00+09:00"},
                "updated":"2026-12-10T08:00:00.123Z","eventType":"default"}"#,
        );
        let f = remote_fields(&e, Tz::Asia__Tokyo).unwrap();
        assert_eq!(f.title, "会議");
        assert_eq!(f.notes, "部屋A");
        assert_eq!(
            f.start,
            Utc.with_ymd_and_hms(2026, 12, 11, 1, 0, 0).unwrap()
        );
        assert_eq!(f.end, Utc.with_ymd_and_hms(2026, 12, 11, 2, 0, 0).unwrap());
        assert!(!f.all_day);
        assert_eq!(e.updated.unwrap().timestamp_millis() % 1000, 123);
    }

    #[test]
    fn all_day_event_uses_local_midnight() {
        let e = parse(
            r#"{"id":"h","summary":"休日","start":{"date":"2026-12-23"},"end":{"date":"2026-12-24"}}"#,
        );
        let f = remote_fields(&e, Tz::Asia__Tokyo).unwrap();
        assert!(f.all_day);
        assert_eq!(
            f.start,
            Utc.with_ymd_and_hms(2026, 12, 22, 15, 0, 0).unwrap()
        );
        assert_eq!(f.end, Utc.with_ymd_and_hms(2026, 12, 23, 15, 0, 0).unwrap());
    }

    #[test]
    fn cancelled_and_incomplete_events_have_no_fields() {
        let cancelled = parse(
            r#"{"id":"x_20261211T010000Z","status":"cancelled","recurringEventId":"x",
                "originalStartTime":{"dateTime":"2026-12-11T10:00:00+09:00"}}"#,
        );
        assert!(cancelled.is_cancelled());
        assert_eq!(remote_fields(&cancelled, Tz::Asia__Tokyo), None);
        let no_times = parse(r#"{"id":"y","summary":"?"}"#);
        assert_eq!(remote_fields(&no_times, Tz::Asia__Tokyo), None);
        let untitled = parse(
            r#"{"id":"z","start":{"dateTime":"2026-12-11T10:00:00Z"},"end":{"dateTime":"2026-12-11T10:30:00Z"}}"#,
        );
        assert_eq!(remote_fields(&untitled, Tz::Asia__Tokyo).unwrap().title, "");
    }

    #[test]
    fn working_location_is_ignored() {
        let e = parse(r#"{"id":"w","eventType":"workingLocation"}"#);
        assert!(e.is_ignored_type());
    }

    fn event(all_day: bool) -> Event {
        Event {
            meta: Meta::new(Uuid::nil(), Hlc::default(), DeviceId::new("d")),
            calendar: CalendarRef::Google("primary".into()),
            title: "作業".into(),
            start: Utc.with_ymd_and_hms(2026, 12, 11, 4, 0, 0).unwrap(),
            end: Utc.with_ymd_and_hms(2026, 12, 11, 5, 30, 0).unwrap(),
            all_day,
            color: String::new(),
            notes: "メモ".into(),
        }
    }

    #[test]
    fn body_for_timed_and_all_day_events() {
        let timed = event_body(&event(false), Tz::Asia__Tokyo);
        assert_eq!(timed["summary"], "作業");
        assert_eq!(timed["description"], "メモ");
        assert_eq!(timed["start"]["dateTime"], "2026-12-11T04:00:00Z");
        assert!(timed["start"].get("date").is_none());

        let mut all_day = event(true);
        all_day.start = Utc.with_ymd_and_hms(2026, 12, 22, 15, 0, 0).unwrap();
        all_day.end = Utc.with_ymd_and_hms(2026, 12, 23, 15, 0, 0).unwrap();
        let body = event_body(&all_day, Tz::Asia__Tokyo);
        assert_eq!(body["start"]["date"], "2026-12-23");
        assert_eq!(body["end"]["date"], "2026-12-24");
        assert!(body["start"].get("dateTime").is_none());
    }

    #[test]
    fn patch_body_clears_the_other_time_field() {
        let timed = patch_body(&event(false), Tz::Asia__Tokyo);
        assert!(timed["start"]["date"].is_null() && timed["end"].get("date").is_some());
        assert_eq!(timed["start"]["dateTime"], "2026-12-11T04:00:00Z");
        let all_day = patch_body(&event(true), Tz::Asia__Tokyo);
        assert!(all_day["end"]["dateTime"].is_null() && all_day["end"].get("dateTime").is_some());
        assert_eq!(all_day["start"]["date"], "2026-12-11");
    }

    #[test]
    fn body_round_trips_through_remote_fields() {
        let original = event(false);
        let body = event_body(&original, Tz::Asia__Tokyo);
        let mut body = body;
        // Google adds the id.
        body["id"] = "new".into();
        let g: GoogleEvent = serde_json::from_value(body).unwrap();
        let f = remote_fields(&g, Tz::Asia__Tokyo).unwrap();
        assert_eq!(
            (f.start, f.end, f.title.as_str()),
            (original.start, original.end, "作業")
        );
    }
}
