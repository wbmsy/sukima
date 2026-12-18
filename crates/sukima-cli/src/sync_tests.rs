//! End-to-end sync between two real databases through a fake sync server.
#![allow(clippy::assert_is_empty)]

use base64::Engine as _;
use chrono::{DateTime, TimeDelta, TimeZone, Utc};
use sukima_core::{CalendarRef, Event, GoogleLink, Task};
use sukima_store::Store;
use sukima_sync::fake::FakeServer;
use sukima_sync::{KdfParams, Key, Summary, connect, sync};

const FAST: KdfParams = KdfParams {
    m_kib: 64,
    t: 1,
    p: 1,
};

fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 21, 3, 0, 0).unwrap()
}

struct Setup {
    server: FakeServer,
    key: Key,
    a: Store,
    b: Store,
    now: DateTime<Utc>,
}

impl Setup {
    fn new() -> Self {
        let server = FakeServer::new();
        let key = connect(&server, "correct horse battery", FAST).unwrap();
        Self {
            server,
            key,
            a: Store::open_in_memory().unwrap(),
            b: Store::open_in_memory().unwrap(),
            now: t0(),
        }
    }

    /// Moves the clock on, so each edit gets a later time.
    fn tick(&mut self) -> DateTime<Utc> {
        self.now += TimeDelta::seconds(1);
        self.now
    }

    fn sync_a(&mut self) -> Summary {
        let now = self.tick();
        sync(&self.server, &self.key, &mut self.a, now).unwrap()
    }

    fn sync_b(&mut self) -> Summary {
        let now = self.tick();
        sync(&self.server, &self.key, &mut self.b, now).unwrap()
    }
}

fn task(store: &Store, title: &str, now: DateTime<Utc>) -> Task {
    Task {
        meta: store.new_meta(now),
        title: title.to_owned(),
        estimate_min: 10,
        place: sukima_core::Place::Home,
        energy: sukima_core::Energy::Low,
        priority: sukima_core::Priority::High,
        notes: "メモ".to_owned(),
        done_at: None,
        repeat: sukima_core::Repeat::Daily,
        scheduled: None,
    }
}

fn event(store: &Store, title: &str, calendar: CalendarRef, now: DateTime<Utc>) -> Event {
    Event {
        meta: store.new_meta(now),
        calendar,
        title: title.to_owned(),
        start: now + TimeDelta::hours(1),
        end: now + TimeDelta::hours(2),
        all_day: false,
        color: String::new(),
        notes: String::new(),
    }
}

fn day_events(store: &Store, now: DateTime<Utc>) -> Vec<Event> {
    store
        .events_between(now - TimeDelta::days(1), now + TimeDelta::days(1))
        .unwrap()
}

#[test]
fn a_task_added_on_one_device_appears_on_the_other_unreadable_on_the_server() {
    let mut s = Setup::new();
    let now = s.tick();
    let mut t = task(&s.a, "スケール練習", now);
    s.a.save_task(&mut t, now).unwrap();
    assert_eq!(s.a.sync_info().unwrap().pending, 1);

    let sent = s.sync_a();
    assert_eq!(sent.sent, 1);
    assert_eq!(s.a.sync_info().unwrap().pending, 0);

    // What the server operator sees: no title, no notes.
    let stored = s.server.stored();
    assert_eq!(stored.len(), 1);
    let raw = base64::engine::general_purpose::STANDARD
        .decode(&stored[0].ciphertext)
        .unwrap();
    let visible = format!("{stored:?}{}", String::from_utf8_lossy(&raw));
    assert!(!visible.contains("スケール") && !visible.contains("メモ"));
    assert_eq!(stored[0].kind, "task");

    let got = s.sync_b();
    assert_eq!((got.received, got.applied), (1, 1));
    let on_b = s.b.tasks().unwrap();
    assert_eq!(on_b.len(), 1);
    assert_eq!(on_b[0], t, "every field arrives as it was");
    assert_eq!(
        s.b.sync_info().unwrap().pending,
        0,
        "received is not resent"
    );

    // Nothing more to do on either side.
    assert_eq!(s.sync_a().sent, 0);
    assert_eq!(s.sync_b().applied, 0);
}

#[test]
fn edits_and_deletions_follow_the_last_writer() {
    let mut s = Setup::new();
    let now = s.tick();
    let mut t = task(&s.a, "最初", now);
    s.a.save_task(&mut t, now).unwrap();
    s.sync_a();
    s.sync_b();

    // Both edit while apart; b edits later and wins on both.
    let mut on_a = s.a.tasks().unwrap().remove(0);
    let mut on_b = s.b.tasks().unwrap().remove(0);
    on_a.title = "aで変更".into();
    let now = s.tick();
    s.a.save_task(&mut on_a, now).unwrap();
    on_b.title = "bで変更".into();
    let now = s.tick();
    s.b.save_task(&mut on_b, now).unwrap();
    s.sync_a();
    s.sync_b();
    s.sync_a();
    assert_eq!(s.a.tasks().unwrap()[0].title, "bで変更");
    assert_eq!(s.b.tasks().unwrap()[0].title, "bで変更");

    // A deletion travels as a tombstone.
    let mut gone = s.a.tasks().unwrap().remove(0);
    gone.meta.deleted = true;
    let now = s.tick();
    s.a.save_task(&mut gone, now).unwrap();
    s.sync_a();
    s.sync_b();
    assert!(s.b.tasks().unwrap().is_empty());
    assert!(s.server.stored()[0].deleted);
}

#[test]
fn local_edits_after_receiving_win_even_with_a_slow_clock() {
    let mut s = Setup::new();
    let now = s.tick();
    let mut t = task(&s.a, "a", now);
    s.a.save_task(&mut t, now).unwrap();
    s.sync_a();
    s.sync_b();
    // b's clock is behind, but its HLC moved past a's when it received.
    let mut on_b = s.b.tasks().unwrap().remove(0);
    on_b.title = "b".into();
    s.b.save_task(&mut on_b, t0() - TimeDelta::hours(1))
        .unwrap();
    s.sync_b();
    s.sync_a();
    assert_eq!(s.a.tasks().unwrap()[0].title, "b");
}

#[test]
fn sukima_events_sync_and_google_events_stay_off_the_server() {
    let mut s = Setup::new();
    let now = s.tick();
    let mut mine = event(&s.a, "作業", CalendarRef::Sukima, now);
    s.a.save_event(&mut mine, now).unwrap();
    let mut google = event(&s.a, "会議", CalendarRef::Google("primary".into()), now);
    s.a.save_event(&mut google, now).unwrap();
    s.sync_a();
    let stored = s.server.stored();
    assert_eq!(stored.len(), 1, "only the sukima event goes to the server");
    assert_eq!(stored[0].id, mine.meta.id.to_string());

    s.sync_b();
    let on_b = day_events(&s.b, s.now);
    assert_eq!(on_b.len(), 1);
    assert_eq!(on_b[0].title, "作業");
}

#[test]
fn moving_an_event_to_google_removes_the_copy_elsewhere() {
    let mut s = Setup::new();
    let now = s.tick();
    let mut e = event(&s.a, "作業", CalendarRef::Sukima, now);
    s.a.save_event(&mut e, now).unwrap();
    s.sync_a();
    s.sync_b();
    assert_eq!(day_events(&s.b, s.now).len(), 1);

    // On a, the event moves to Google (b will get it from Google itself).
    e.calendar = CalendarRef::Google("primary".into());
    let now = s.tick();
    s.a.save_event(&mut e, now).unwrap();
    assert_eq!(s.sync_a().sent, 1);
    let stored = s.server.stored();
    assert!(stored[0].deleted, "a tombstone, not the Google event");

    s.sync_b();
    assert!(day_events(&s.b, s.now).is_empty());

    // Later edits of the Google event do not go to the server again.
    e.title = "作業（変更）".into();
    let now = s.tick();
    s.a.save_event(&mut e, now).unwrap();
    assert_eq!(s.sync_a().sent, 0);
    assert_eq!(s.a.sync_info().unwrap().pending, 0);
}

#[test]
fn moving_back_to_sukima_elsewhere_drops_the_google_link_here() {
    let mut s = Setup::new();
    let now = s.tick();
    // b has an event that it put on Google.
    let mut e = event(&s.b, "会議", CalendarRef::Google("primary".into()), now);
    let link = GoogleLink {
        calendar_id: "primary".into(),
        event_id: "g1".into(),
        etag: Some("\"1\"".into()),
        recurring_event_id: None,
        event_type: None,
    };
    s.b.put_google_event(&mut e, &link, now).unwrap();

    // a (which knows it under the same id) moves it to sukima.
    let mut on_a = e.clone();
    on_a.calendar = CalendarRef::Sukima;
    let now = s.tick();
    s.a.save_event(&mut on_a, now).unwrap();
    s.sync_a();

    s.sync_b();
    let cached = s.b.cached_event(e.meta.id).unwrap().unwrap();
    assert_eq!(cached.event.calendar, CalendarRef::Sukima);
    assert!(
        cached.link.is_none(),
        "Google's deletion must not delete it here"
    );
    assert!(!cached.dirty);
}

#[test]
fn a_tombstone_does_not_delete_what_this_device_has_on_google() {
    let mut s = Setup::new();
    let now = s.tick();
    let mut e = event(&s.a, "作業", CalendarRef::Sukima, now);
    s.a.save_event(&mut e, now).unwrap();
    s.sync_a();
    s.sync_b();

    // b moves it to Google first (and pushes it there)...
    let mut on_b = day_events(&s.b, s.now).remove(0);
    on_b.calendar = CalendarRef::Google("primary".into());
    let now = s.tick();
    s.b.save_event(&mut on_b, now).unwrap();
    let link = GoogleLink {
        calendar_id: "primary".into(),
        event_id: "g2".into(),
        etag: None,
        recurring_event_id: None,
        event_type: None,
    };
    s.b.set_google_link(on_b.meta.id, Some(&link)).unwrap();
    // ...then a deletes it later.
    e.meta.deleted = true;
    let now = s.tick();
    s.a.save_event(&mut e, now).unwrap();
    s.sync_a();
    s.sync_b();
    let cached = s.b.cached_event(on_b.meta.id).unwrap().unwrap();
    assert!(
        !cached.event.meta.deleted,
        "Google decides about events on Google"
    );
}

#[test]
fn data_from_before_sync_goes_out_on_the_first_sync() {
    let mut s = Setup::new();
    let now = s.tick();
    for title in ["一", "二", "三"] {
        let mut t = task(&s.a, title, now);
        s.a.save_task(&mut t, now).unwrap();
    }
    // Connecting starts over: everything is marked to send.
    s.a.start_sync("https://sync.example").unwrap();
    assert_eq!(s.a.sync_info().unwrap().pending, 3);
    assert_eq!(s.sync_a().sent, 3);
    assert_eq!(s.sync_b().applied, 3);
}

#[test]
fn records_from_a_clock_far_ahead_still_arrive() {
    let mut s = Setup::new();
    let ahead = t0() + TimeDelta::hours(1);
    let mut t = task(&s.a, "未来", ahead);
    s.a.save_task(&mut t, ahead).unwrap();
    sync(&s.server, &s.key, &mut s.a, ahead).unwrap();
    assert_eq!(s.sync_b().applied, 1, "the sync does not get stuck");
    assert_eq!(s.b.tasks().unwrap()[0].title, "未来");
    // b's own clock did not jump an hour ahead.
    let mut other = task(&s.b, "いま", s.now);
    let now = s.tick();
    s.b.save_task(&mut other, now).unwrap();
    assert!(other.meta.updated_at.wall_ms() < u64::try_from(ahead.timestamp_millis()).unwrap());
}

#[test]
fn a_timetable_reaches_the_other_device() {
    use chrono::{NaiveDate, NaiveTime};
    use sukima_core::{Class, Period};
    use sukima_store::Timetable;
    let mut s = Setup::new();
    let now = s.tick();
    let settings = s.a.settings().unwrap();
    let hm = |h, m| NaiveTime::from_hms_opt(h, m, 0).unwrap();
    let periods = (0..6)
        .map(|i| Period {
            start: hm(9 + i, 0),
            end: hm(9 + i, 50),
        })
        .collect();
    // Every period of every weekday for a semester: more than one page.
    let classes = [
        chrono::Weekday::Mon,
        chrono::Weekday::Tue,
        chrono::Weekday::Wed,
        chrono::Weekday::Thu,
        chrono::Weekday::Fri,
    ]
    .into_iter()
    .flat_map(|wd| {
        (0..6).map(move |p| Class {
            weekday: wd,
            period: p,
            title: format!("授業{wd}-{p}"),
        })
    })
    .collect();
    let plan = Timetable {
        from: NaiveDate::from_ymd_opt(2027, 1, 4).unwrap(),
        to: NaiveDate::from_ymd_opt(2027, 7, 30).unwrap(),
        periods,
        classes,
    };
    let n = s.a.add_timetable(&plan, &settings, now, false).unwrap();
    assert!(n > 500, "{n}");
    let sent = s.sync_a();
    assert_eq!(sent.sent, n);
    let got = s.sync_b();
    assert_eq!(got.applied, n);
    let on_b =
        s.b.events_between(t0(), t0() + TimeDelta::days(400))
            .unwrap();
    assert_eq!(on_b.len(), n);
}
