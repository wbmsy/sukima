//! Google sync engine against the real database and an in-memory fake of Google.
#![allow(clippy::assert_is_empty)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use chrono::{DateTime, TimeDelta, TimeZone, Utc};
use sukima_calendar::remote::{EventPage, GoogleEvent, ListMode, RemoteCalendar};
use sukima_calendar::{CalendarError, GoogleSync, SyncReport};
use sukima_core::{CalendarRef, Event, Tz};
use sukima_store::{GoogleCalendar, Store};

const TZ: Tz = Tz::Asia__Tokyo;

fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 11, 0, 0, 0).unwrap()
}

#[derive(Default)]
struct State {
    /// calendar id → events (cancelled ones stay, as on Google).
    calendars: HashMap<String, Vec<(u64, GoogleEvent)>>,
    seq: u64,
    next_id: u64,
    expired: bool,
    /// Inserts fail with 403 (e.g. no permission).
    refuse_inserts: bool,
}

/// An in-memory Google Calendar.
struct FakeGoogle {
    state: RefCell<State>,
    now: Cell<DateTime<Utc>>,
    calls: RefCell<Vec<String>>,
}

impl FakeGoogle {
    fn new() -> Self {
        Self {
            state: RefCell::default(),
            now: Cell::new(t0()),
            calls: RefCell::default(),
        }
    }

    fn call(&self, what: &str) {
        self.calls.borrow_mut().push(what.to_owned());
    }

    fn take_calls(&self) -> Vec<String> {
        std::mem::take(&mut self.calls.borrow_mut())
    }

    /// Stores a new version of an event with a fresh etag and `updated`.
    fn write(&self, calendar_id: &str, mut event: GoogleEvent) -> GoogleEvent {
        let mut s = self.state.borrow_mut();
        s.seq += 1;
        let seq = s.seq;
        event.etag = Some(format!("\"{seq}\""));
        event.updated = Some(self.now.get());
        let list = s.calendars.entry(calendar_id.to_owned()).or_default();
        list.retain(|(_, e)| e.id != event.id);
        list.push((seq, event.clone()));
        event
    }

    fn find(&self, calendar_id: &str, event_id: &str) -> Option<GoogleEvent> {
        self.state
            .borrow()
            .calendars
            .get(calendar_id)?
            .iter()
            .find(|(_, e)| e.id == event_id)
            .map(|(_, e)| e.clone())
    }

    fn live(&self, calendar_id: &str) -> Vec<GoogleEvent> {
        self.state
            .borrow()
            .calendars
            .get(calendar_id)
            .map(|l| {
                l.iter()
                    .filter(|(_, e)| !e.is_cancelled())
                    .map(|(_, e)| e.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Someone adds an event on Google.
    fn add(&self, calendar_id: &str, json: serde_json::Value) -> GoogleEvent {
        let id = {
            let mut s = self.state.borrow_mut();
            s.next_id += 1;
            format!("ext{}", s.next_id)
        };
        let mut json = json;
        json["id"] = id.into();
        self.write(calendar_id, serde_json::from_value(json).unwrap())
    }

    /// Someone renames an event on Google.
    fn rename(&self, calendar_id: &str, event_id: &str, title: &str) {
        let mut e = self.find(calendar_id, event_id).unwrap();
        e.summary = Some(title.to_owned());
        self.write(calendar_id, e);
    }

    /// Someone deletes an event on Google.
    fn cancel(&self, calendar_id: &str, event_id: &str) {
        let mut e = self.find(calendar_id, event_id).unwrap();
        e.status = Some("cancelled".into());
        self.write(calendar_id, e);
    }
}

fn merge(event: &mut GoogleEvent, body: &serde_json::Value) {
    let mut json = serde_json::to_value(&*event).unwrap();
    for (k, v) in body.as_object().unwrap() {
        json[k] = v.clone();
    }
    *event = serde_json::from_value(json).unwrap();
}

impl RemoteCalendar for FakeGoogle {
    fn list_events(
        &self,
        calendar_id: &str,
        mode: ListMode<'_>,
    ) -> sukima_calendar::Result<EventPage> {
        self.call(&format!("list {calendar_id}"));
        let s = self.state.borrow();
        let all = s.calendars.get(calendar_id).cloned().unwrap_or_default();
        let events = match mode {
            ListMode::Full { .. } => all
                .into_iter()
                .filter(|(_, e)| !e.is_cancelled())
                .map(|(_, e)| e)
                .collect(),
            ListMode::Incremental { sync_token } => {
                if s.expired {
                    return Err(CalendarError::SyncTokenExpired);
                }
                let since: u64 = sync_token.parse().unwrap();
                all.into_iter()
                    .filter(|(seq, _)| *seq > since)
                    .map(|(_, e)| e)
                    .collect()
            }
        };
        Ok(EventPage {
            events,
            next_sync_token: Some(s.seq.to_string()),
        })
    }

    fn get_event(&self, calendar_id: &str, event_id: &str) -> sukima_calendar::Result<GoogleEvent> {
        self.call(&format!("get {event_id}"));
        self.find(calendar_id, event_id)
            .ok_or(CalendarError::NotFound)
    }

    fn insert_event(
        &self,
        calendar_id: &str,
        body: &serde_json::Value,
    ) -> sukima_calendar::Result<GoogleEvent> {
        let id = {
            let mut s = self.state.borrow_mut();
            s.next_id += 1;
            format!("new{}", s.next_id)
        };
        self.call(&format!("insert {calendar_id}"));
        if self.state.borrow().refuse_inserts {
            return Err(CalendarError::Api {
                status: 403,
                message: "Forbidden".into(),
            });
        }
        let mut json = body.clone();
        json["id"] = id.into();
        json["status"] = "confirmed".into();
        Ok(self.write(calendar_id, serde_json::from_value(json).unwrap()))
    }

    fn patch_event(
        &self,
        calendar_id: &str,
        event_id: &str,
        body: &serde_json::Value,
        if_match: Option<&str>,
    ) -> sukima_calendar::Result<GoogleEvent> {
        self.call(&format!("patch {event_id}"));
        let mut e = self
            .find(calendar_id, event_id)
            .filter(|e| !e.is_cancelled())
            .ok_or(CalendarError::NotFound)?;
        if if_match.is_some_and(|m| Some(m) != e.etag.as_deref()) {
            return Err(CalendarError::Conflict);
        }
        merge(&mut e, body);
        Ok(self.write(calendar_id, e))
    }

    fn delete_event(&self, calendar_id: &str, event_id: &str) -> sukima_calendar::Result<()> {
        self.call(&format!("delete {event_id}"));
        let e = self
            .find(calendar_id, event_id)
            .filter(|e| !e.is_cancelled())
            .ok_or(CalendarError::NotFound)?;
        let mut e = e;
        e.status = Some("cancelled".into());
        self.write(calendar_id, e);
        Ok(())
    }

    fn move_event(
        &self,
        from: &str,
        event_id: &str,
        to: &str,
    ) -> sukima_calendar::Result<GoogleEvent> {
        self.call(&format!("move {event_id} {to}"));
        let e = self
            .find(from, event_id)
            .filter(|e| !e.is_cancelled())
            .ok_or(CalendarError::NotFound)?;
        let mut gone = e.clone();
        gone.status = Some("cancelled".into());
        self.write(from, gone);
        Ok(self.write(to, e))
    }
}

struct World {
    google: FakeGoogle,
    store: Store,
}

fn calendar(id: &str, primary: bool, role: &str) -> GoogleCalendar {
    GoogleCalendar {
        id: id.into(),
        name: id.into(),
        access_role: role.into(),
        primary,
        color: String::new(),
        visible: true,
    }
}

impl World {
    fn new() -> Self {
        let mut store = Store::open_in_memory().unwrap();
        store
            .replace_google_calendars(&[
                calendar("me", true, "owner"),
                calendar("work", false, "owner"),
                calendar("holidays", false, "reader"),
            ])
            .unwrap();
        Self {
            google: FakeGoogle::new(),
            store,
        }
    }

    /// Runs a sync at the fake's current time.
    fn sync(&mut self) -> SyncReport {
        let now = self.google.now.get();
        GoogleSync::new(&self.google, &mut self.store, TZ, now)
            .run()
            .unwrap()
    }

    fn advance(&self, minutes: i64) -> DateTime<Utc> {
        let t = self.google.now.get() + TimeDelta::minutes(minutes);
        self.google.now.set(t);
        t
    }

    fn add_local(&mut self, title: &str, calendar: CalendarRef) -> Event {
        let now = self.google.now.get();
        let mut e = Event {
            meta: self.store.new_meta(now),
            calendar,
            title: title.into(),
            start: t0() + TimeDelta::hours(2),
            end: t0() + TimeDelta::hours(3),
            all_day: false,
            color: String::new(),
            notes: String::new(),
        };
        self.store.save_event(&mut e, now).unwrap();
        e
    }

    fn edit_local(&mut self, event: &mut Event, f: impl FnOnce(&mut Event)) {
        let now = self.google.now.get();
        f(event);
        self.store.save_event(event, now).unwrap();
    }

    fn local(&self) -> Vec<Event> {
        self.store
            .events_between(t0() - TimeDelta::days(60), t0() + TimeDelta::days(60))
            .unwrap()
    }

    fn local_titles(&self) -> Vec<String> {
        let mut t: Vec<String> = self.local().into_iter().map(|e| e.title).collect();
        t.sort();
        t
    }

    fn reload(&self, event: &Event) -> Event {
        self.store.find_event(&event.meta.id.to_string()).unwrap()
    }
}

fn google_meeting(title: &str) -> serde_json::Value {
    serde_json::json!({
        "status": "confirmed",
        "summary": title,
        "start": {"dateTime": "2026-12-11T10:00:00+09:00"},
        "end": {"dateTime": "2026-12-11T11:00:00+09:00"},
    })
}

#[test]
fn sukima_events_never_reach_google() {
    let mut w = World::new();
    w.add_local("ひとり作業", CalendarRef::Sukima);
    let report = w.sync();
    assert_eq!(report.pushed, 0);
    assert!(w.google.live("me").is_empty());
    assert!(
        w.google.take_calls().iter().all(|c| c.starts_with("list")),
        "only reads"
    );
}

#[test]
fn local_add_edit_and_delete_reach_google() {
    let mut w = World::new();
    let mut e = w.add_local("会議", CalendarRef::Google("me".into()));
    assert_eq!(w.sync().pushed, 1);
    let on_google = w.google.live("me");
    assert_eq!(on_google.len(), 1);
    assert_eq!(on_google[0].summary.as_deref(), Some("会議"));
    assert_eq!(
        on_google[0]
            .start
            .as_ref()
            .unwrap()
            .date_time
            .unwrap()
            .to_utc(),
        e.start
    );

    // Our own insert comes back on the next pull without changing anything.
    let report = w.sync();
    assert_eq!((report.pushed, report.pulled), (0, 0));

    w.advance(1);
    w.edit_local(&mut e, |e| e.title = "定例".into());
    assert_eq!(w.sync().pushed, 1);
    assert_eq!(w.google.live("me")[0].summary.as_deref(), Some("定例"));

    w.advance(1);
    w.edit_local(&mut e, |e| e.meta.deleted = true);
    assert_eq!(w.sync().pushed, 1);
    assert!(w.google.live("me").is_empty());
    assert!(w.local().is_empty());
}

#[test]
fn changing_the_calendar_kind() {
    let mut w = World::new();
    let mut e = w.add_local("移す予定", CalendarRef::Sukima);
    w.sync();

    // sukima → Google: created on Google.
    w.advance(1);
    w.edit_local(&mut e, |e| e.calendar = CalendarRef::Google("me".into()));
    w.sync();
    assert_eq!(w.google.live("me").len(), 1);

    // Google → another Google calendar: moved, not copied.
    w.advance(1);
    w.edit_local(&mut e, |e| e.calendar = CalendarRef::Google("work".into()));
    w.sync();
    assert!(w.google.take_calls().iter().any(|c| c.starts_with("move")));
    assert!(w.google.live("me").is_empty());
    assert_eq!(w.google.live("work").len(), 1);
    assert_eq!(w.local_titles(), vec!["移す予定"]);

    // Google → sukima: deleted from Google, kept locally.
    w.advance(1);
    w.edit_local(&mut e, |e| e.calendar = CalendarRef::Sukima);
    w.sync();
    assert!(w.google.live("work").is_empty());
    let local = w.local();
    assert_eq!(local.len(), 1);
    assert_eq!(local[0].calendar, CalendarRef::Sukima);
    assert_eq!(w.store.pending_google_changes().unwrap(), 0);
}

#[test]
fn google_changes_are_pulled() {
    let mut w = World::new();
    let g = w.google.add("me", google_meeting("1on1"));
    w.google.add(
        "holidays",
        serde_json::json!({
            "summary": "祝日",
            "start": {"date": "2026-12-23"},
            "end": {"date": "2026-12-24"},
        }),
    );
    w.google.add(
        "me",
        serde_json::json!({"eventType": "workingLocation", "summary": "自宅",
            "start": {"date": "2026-12-11"}, "end": {"date": "2026-12-12"}}),
    );
    let report = w.sync();
    assert_eq!((report.pulled, report.full_syncs), (2, 3));
    assert_eq!(w.local_titles(), vec!["1on1", "祝日"]);
    let holiday = w.local().into_iter().find(|e| e.all_day).unwrap();
    assert_eq!(holiday.calendar, CalendarRef::Google("holidays".into()));

    w.advance(5);
    w.google.rename("me", &g.id, "1on1（延長）");
    let report = w.sync();
    assert_eq!((report.pulled, report.full_syncs), (1, 0));
    assert_eq!(w.local_titles(), vec!["1on1（延長）", "祝日"]);

    w.google.cancel("me", &g.id);
    assert_eq!(w.sync().removed, 1);
    assert_eq!(w.local_titles(), vec!["祝日"]);
}

#[test]
fn hidden_calendars_are_not_pulled() {
    let mut w = World::new();
    w.store
        .set_google_calendar_visible("holidays", false)
        .unwrap();
    w.sync();
    let calls = w.google.take_calls();
    assert!(calls.contains(&"list me".to_owned()));
    assert!(!calls.contains(&"list holidays".to_owned()));
}

#[test]
fn conflict_takes_the_later_change() {
    let mut w = World::new();
    let mut e = w.add_local("会議", CalendarRef::Google("me".into()));
    w.sync();
    let id = w.google.live("me")[0].id.clone();

    // Local edit first, Google edit later: Google wins.
    w.advance(1);
    w.edit_local(&mut e, |e| e.title = "ローカル".into());
    w.advance(1);
    w.google.rename("me", &id, "グーグル");
    let report = w.sync();
    assert_eq!(report.conflicts, 1);
    assert_eq!(w.google.live("me")[0].summary.as_deref(), Some("グーグル"));
    assert_eq!(w.local_titles(), vec!["グーグル"]);
    assert_eq!(w.store.pending_google_changes().unwrap(), 0);

    // Google edit first, local edit later: the local change wins.
    let mut e = w.reload(&e);
    w.advance(1);
    w.google.rename("me", &id, "グーグル2");
    w.advance(1);
    w.edit_local(&mut e, |e| e.title = "ローカル2".into());
    let report = w.sync();
    assert_eq!(report.conflicts, 1);
    assert_eq!(w.google.live("me")[0].summary.as_deref(), Some("ローカル2"));
    assert_eq!(w.local_titles(), vec!["ローカル2"]);
}

#[test]
fn deletion_on_google_wins_over_local_edits() {
    let mut w = World::new();
    let mut e = w.add_local("会議", CalendarRef::Google("me".into()));
    w.sync();
    let id = w.google.live("me")[0].id.clone();
    w.google.cancel("me", &id);
    w.advance(1);
    w.edit_local(&mut e, |e| e.title = "変更".into());
    let report = w.sync();
    assert_eq!(report.removed, 1);
    assert!(w.local().is_empty());
    assert!(w.google.live("me").is_empty());
}

#[test]
fn expired_sync_token_triggers_a_full_sync() {
    let mut w = World::new();
    let g = w.google.add("me", google_meeting("消える予定"));
    w.google.add("me", google_meeting("残る予定"));
    w.sync();
    assert_eq!(w.local().len(), 2);

    // Deleted while the token expired: the full listing no longer has it.
    w.google.cancel("me", &g.id);
    w.google.state.borrow_mut().expired = true;
    let report = w.sync();
    assert_eq!(report.removed, 1);
    assert_eq!(report.full_syncs, 3, "the fake expires every token at once");
    assert_eq!(w.local_titles(), vec!["残る予定"]);
}

#[test]
fn failures_of_one_event_do_not_stop_the_sync() {
    let mut w = World::new();
    w.add_local("送れない予定", CalendarRef::Google("me".into()));
    w.google.add("me", google_meeting("取り込む予定"));
    w.google.state.borrow_mut().refuse_inserts = true;
    let report = w.sync();
    assert_eq!(report.failures.len(), 1, "{report:?}");
    assert_eq!(report.failures[0].target, "送れない予定");
    assert_eq!(report.pulled, 1);
    assert_eq!(
        w.store.pending_google_changes().unwrap(),
        1,
        "retried next time"
    );

    // Fatal errors (here: Google overloaded) stop the run.
    w.google.state.borrow_mut().refuse_inserts = false;
    assert_eq!(w.sync().pushed, 1);
}

#[test]
fn switching_between_all_day_and_timed_reaches_google() {
    let mut w = World::new();
    let mut e = w.add_local("休み", CalendarRef::Google("me".into()));
    w.sync();

    w.advance(1);
    w.edit_local(&mut e, |e| {
        e.all_day = true;
        e.start = Utc.with_ymd_and_hms(2026, 12, 11, 15, 0, 0).unwrap();
        e.end = Utc.with_ymd_and_hms(2026, 12, 12, 15, 0, 0).unwrap();
    });
    w.sync();
    let g = &w.google.live("me")[0];
    let start = g.start.as_ref().unwrap();
    assert_eq!(start.date.unwrap().to_string(), "2026-12-12");
    assert_eq!(start.date_time, None, "the old time is cleared");
    assert_eq!(
        g.end.as_ref().unwrap().date.unwrap().to_string(),
        "2026-12-13"
    );
    let local = w.reload(&e);
    assert!(local.all_day);
}

fn birthday() -> serde_json::Value {
    serde_json::json!({
        "eventType": "birthday",
        "summary": "Aさんの誕生日",
        "start": {"date": "2026-12-12"},
        "end": {"date": "2026-12-13"},
    })
}

#[test]
fn birthdays_are_shown_but_cannot_be_changed() {
    let mut w = World::new();
    w.google.add("me", birthday());
    w.sync();
    let e = w.local().into_iter().next().unwrap();
    assert_eq!(e.title, "Aさんの誕生日");
    let id = e.meta.id.to_string();
    let reason = w.store.read_only_reason(&e).unwrap().unwrap();
    assert!(reason.contains("誕生日"), "{reason}");

    let now = w.advance(1);
    let err = w.store.remove_event(&id, now).unwrap_err();
    assert!(err.to_string().contains("誕生日"), "{err}");
    assert!(w.store.move_event(&id, "sukima", now).is_err());
    assert_eq!(w.local_titles(), vec!["Aさんの誕生日"]);
    assert_eq!(w.store.pending_google_changes().unwrap(), 0);

    // Ordinary events stay editable.
    w.google.add("me", google_meeting("会議"));
    w.sync();
    let meeting = w.local().into_iter().find(|e| e.title == "会議").unwrap();
    assert_eq!(w.store.read_only_reason(&meeting).unwrap(), None);
}

#[test]
fn birthdays_cached_before_the_type_was_kept_are_marked_on_a_full_sync() {
    let mut w = World::new();
    w.google.add("me", birthday());
    w.sync();
    let e = w.local().into_iter().next().unwrap();
    // As stored by an older version: no type, and (after the migration) no
    // sync token. Google's etag is unchanged.
    let mut link = w.store.google_link(e.meta.id).unwrap().unwrap();
    link.event_type = None;
    w.store.set_google_link(e.meta.id, Some(&link)).unwrap();
    w.store.set_google_sync_token("me", None).unwrap();
    assert_eq!(w.store.read_only_reason(&e).unwrap(), None);

    w.sync();
    assert!(w.store.read_only_reason(&e).unwrap().is_some());
}
