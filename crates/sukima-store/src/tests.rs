use chrono::{NaiveDate, NaiveTime, TimeDelta, TimeZone};
use sukima_core::{CalendarRef, Energy, Place, Priority, Repeat, TaskStatus};

use super::*;

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 11, 3, 0, 0).unwrap()
}

fn new_task(store: &Store, title: &str) -> Task {
    Task {
        meta: store.new_meta(now()),
        title: title.into(),
        estimate_min: 12,
        place: Place::Home,
        energy: Energy::Low,
        priority: Priority::High,
        notes: "メモ".into(),
        done_at: None,
        repeat: Repeat::Daily,
        scheduled: None,
    }
}

fn new_event(store: &Store, start_h: i64, end_h: i64) -> Event {
    Event {
        meta: store.new_meta(now()),
        calendar: CalendarRef::Sukima,
        title: "作業".into(),
        start: now() + TimeDelta::hours(start_h),
        end: now() + TimeDelta::hours(end_h),
        all_day: false,
        color: "#4a90d9".into(),
        notes: String::new(),
    }
}

fn google_calendar(id: &str, primary: bool, access_role: &str) -> GoogleCalendar {
    GoogleCalendar {
        id: id.into(),
        name: id.into(),
        access_role: access_role.into(),
        primary,
        color: "#9fe1e7".into(),
        visible: true,
    }
}

fn google_dirty(store: &Store, id: Uuid) -> bool {
    store
        .conn
        .query_row(
            "SELECT google_dirty FROM events WHERE id = ?1",
            [id.to_string()],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
fn migrations_set_user_version_and_are_idempotent() {
    let dir = std::env::temp_dir().join(format!("sukima-store-test-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("db.sqlite");
    let device = Store::open(&path).unwrap().device_id().clone();
    let store = Store::open(&path).unwrap();
    assert_eq!(
        store.device_id(),
        &device,
        "device id persists across opens"
    );
    let version: i64 = store
        .conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, 1);
    let mode: String = store
        .conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    drop(store);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rejects_newer_schema() {
    let mut conn = Connection::open_in_memory().unwrap();
    conn.pragma_update(None, "user_version", 99).unwrap();
    assert!(matches!(
        migrate::run(&mut conn),
        Err(StoreError::SchemaTooNew { found: 99, .. })
    ));
}

#[test]
fn task_round_trip_and_update() {
    let mut store = Store::open_in_memory().unwrap();
    let mut task = new_task(&store, "スケール練習");
    store.save_task(&mut task, now()).unwrap();
    assert_eq!(task.meta.device_id, *store.device_id());
    assert_eq!(store.tasks().unwrap(), vec![task.clone()]);

    let first = task.meta.updated_at;
    task.done_at = Some(now());
    store.save_task(&mut task, now()).unwrap();
    assert!(task.meta.updated_at > first, "every save ticks the HLC");
    assert_eq!(store.find_task(&task.meta.id.to_string()).unwrap(), task);
}

#[test]
fn hlc_is_monotonic_even_if_the_clock_goes_back() {
    let mut store = Store::open_in_memory().unwrap();
    let mut a = new_task(&store, "a");
    store.save_task(&mut a, now()).unwrap();
    let mut b = new_task(&store, "b");
    store
        .save_task(&mut b, now() - TimeDelta::hours(1))
        .unwrap();
    assert!(b.meta.updated_at > a.meta.updated_at);
}

#[test]
fn deleted_tasks_are_hidden_but_kept() {
    let mut store = Store::open_in_memory().unwrap();
    let mut task = new_task(&store, "消す");
    store.save_task(&mut task, now()).unwrap();
    task.meta.deleted = true;
    store.save_task(&mut task, now()).unwrap();
    assert_eq!(store.tasks().unwrap(), vec![]);
    let rows: i64 = store
        .conn
        .query_row("SELECT count(*) FROM tasks WHERE deleted = 1", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(rows, 1);
    assert!(matches!(
        store.find_task(&short_id(task.meta.id)),
        Err(StoreError::NotFound { .. })
    ));
}

#[test]
fn find_by_short_id() {
    let mut store = Store::open_in_memory().unwrap();
    let mut task = new_task(&store, "t");
    store.save_task(&mut task, now()).unwrap();
    let short = short_id(task.meta.id);
    assert_eq!(short.len(), SHORT_ID_LEN);
    assert_eq!(store.find_task(&short).unwrap().meta.id, task.meta.id);
    assert_eq!(
        store.find_task(&short.to_uppercase()).unwrap().meta.id,
        task.meta.id
    );
    for bad in ["", "abc", "zzzzzzz", "%%%%"] {
        assert!(
            matches!(store.find_task(bad), Err(StoreError::NotFound { .. })),
            "{bad:?}"
        );
    }
}

#[test]
fn ambiguous_short_id_is_an_error() {
    let mut store = Store::open_in_memory().unwrap();
    for n in [0x1_0000_abcd_u128, 0x2_0000_abcd_u128] {
        let mut task = new_task(&store, "t");
        task.meta.id = Uuid::from_u128(n);
        store.save_task(&mut task, now()).unwrap();
    }
    assert!(matches!(
        store.find_task("abcd"),
        Err(StoreError::Ambiguous { .. })
    ));
    assert!(store.find_task("10000abcd").is_ok());
}

#[test]
fn events_between_returns_overlapping_events() {
    let mut store = Store::open_in_memory().unwrap();
    let mut early = new_event(&store, 0, 1);
    let mut late = new_event(&store, 5, 6);
    let mut point = new_event(&store, 3, 3);
    for e in [&mut early, &mut late, &mut point] {
        store.save_event(e, now()).unwrap();
    }
    let got = store
        .events_between(now() + TimeDelta::minutes(30), now() + TimeDelta::hours(3))
        .unwrap();
    assert_eq!(got, vec![early.clone(), point.clone()]);
    assert_eq!(store.find_event(&short_id(late.meta.id)).unwrap(), late);
}

#[test]
fn hidden_google_calendars_are_filtered_out() {
    let mut store = Store::open_in_memory().unwrap();
    store
        .replace_google_calendars(&[
            google_calendar("me@example.com", true, "owner"),
            google_calendar("holidays", false, "reader"),
        ])
        .unwrap();
    let mut mine = new_event(&store, 0, 1);
    mine.calendar = CalendarRef::Google("me@example.com".into());
    let mut holiday = new_event(&store, 0, 1);
    holiday.calendar = CalendarRef::Google("holidays".into());
    let mut unknown = new_event(&store, 0, 1);
    unknown.calendar = CalendarRef::Google("removed".into());
    let mut local = new_event(&store, 0, 1);
    for e in [&mut mine, &mut holiday, &mut unknown, &mut local] {
        store.save_event(e, now()).unwrap();
    }
    let range = (now(), now() + TimeDelta::hours(1));
    assert_eq!(store.events_between(range.0, range.1).unwrap().len(), 3);

    assert!(
        store
            .set_google_calendar_visible("holidays", false)
            .unwrap()
    );
    assert!(!store.set_google_calendar_visible("nope", false).unwrap());
    let ids: Vec<Uuid> = store
        .events_between(range.0, range.1)
        .unwrap()
        .iter()
        .map(|e| e.meta.id)
        .collect();
    let mut expected = vec![mine.meta.id, local.meta.id];
    expected.sort();
    let mut ids = ids;
    ids.sort();
    assert_eq!(ids, expected);
}

#[test]
fn calendar_list_keeps_visibility_and_drops_removed_calendars() {
    let mut store = Store::open_in_memory().unwrap();
    store
        .replace_google_calendars(&[
            google_calendar("b", false, "reader"),
            google_calendar("a", true, "owner"),
        ])
        .unwrap();
    store.set_google_calendar_visible("b", false).unwrap();
    let mut renamed = google_calendar("b", false, "reader");
    renamed.name = "renamed".into();
    store
        .replace_google_calendars(&[google_calendar("a", true, "owner"), renamed])
        .unwrap();
    let list = store.google_calendars().unwrap();
    assert_eq!(list[0].id, "a", "primary first");
    assert_eq!(list[1].name, "renamed");
    assert!(!list[1].visible, "visibility survives a refresh");
    assert!(list[0].writable() && !list[1].writable());

    store
        .replace_google_calendars(&[google_calendar("a", true, "owner")])
        .unwrap();
    assert_eq!(store.google_calendars().unwrap().len(), 1);
}

#[test]
fn local_edits_mark_google_events_for_push() {
    let mut store = Store::open_in_memory().unwrap();
    let mut local = new_event(&store, 0, 1);
    store.save_event(&mut local, now()).unwrap();
    assert!(
        !google_dirty(&store, local.meta.id),
        "sukima events never go to Google"
    );

    let mut google = new_event(&store, 0, 1);
    google.calendar = CalendarRef::Google("primary".into());
    store.save_event(&mut google, now()).unwrap();
    assert!(google_dirty(&store, google.meta.id));
    assert_eq!(store.pending_google_changes().unwrap(), 1);

    // An event that exists on Google and is moved back to sukima must still be
    // pushed, so that it gets deleted from Google.
    store
        .conn
        .execute(
            "UPDATE events SET google_dirty = 0, google_event_id = 'g1',
                    google_calendar_id = 'primary' WHERE id = ?1",
            [google.meta.id.to_string()],
        )
        .unwrap();
    google.calendar = CalendarRef::Sukima;
    store.save_event(&mut google, now()).unwrap();
    assert!(google_dirty(&store, google.meta.id));
}

#[test]
fn gap_log_is_saved() {
    let mut store = Store::open_in_memory().unwrap();
    let mut log = GapLog {
        meta: store.new_meta(now()),
        date: now().date_naive(),
        gap_start: now(),
        gap_min: 15,
        task_id: None,
        used_min: 12,
        completed: true,
    };
    store.save_gap_log(&mut log, now()).unwrap();
    let day = now().date_naive();
    assert_eq!(store.gap_logs_between(day, day).unwrap(), vec![log]);
    let next = day.succ_opt().unwrap();
    assert_eq!(
        store.gap_logs_between(next, next).unwrap(),
        Vec::<GapLog>::new()
    );
}

#[test]
fn completing_a_task_completes_its_gap_logs() {
    let mut store = Store::open_in_memory().unwrap();
    let task = Uuid::from_u128(9);
    let mut log = GapLog {
        meta: store.new_meta(now()),
        date: now().date_naive(),
        gap_start: now(),
        gap_min: 30,
        task_id: Some(task),
        used_min: 15,
        completed: false,
    };
    store.save_gap_log(&mut log, now()).unwrap();
    store.complete_gap_logs(Uuid::from_u128(8), now()).unwrap();
    let day = now().date_naive();
    assert!(!store.gap_logs_between(day, day).unwrap()[0].completed);
    store.complete_gap_logs(task, now()).unwrap();
    assert!(store.gap_logs_between(day, day).unwrap()[0].completed);
}

#[test]
fn settings_default_and_update() {
    let mut store = Store::open_in_memory().unwrap();
    assert_eq!(store.settings().unwrap(), Settings::default());
    store.set_setting("activity_start", "06:30").unwrap();
    store.set_setting("tz", "Europe/London").unwrap();
    store.set_setting("ignore_all_day", "false").unwrap();
    let s = store.settings().unwrap();
    assert_eq!(s.activity_start, NaiveTime::from_hms_opt(6, 30, 0).unwrap());
    assert_eq!(s.tz, Tz::Europe__London);
    assert!(!s.ignore_all_day);
    for key in SETTING_KEYS {
        let value = setting_value(&s, key).unwrap();
        store.set_setting(key, &value).unwrap();
    }
    assert_eq!(store.settings().unwrap(), s);
}

#[test]
fn event_colors_are_checked() {
    let mut store = Store::open_in_memory().unwrap();
    let settings = store.settings().unwrap();
    let day = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
    let new = |color: &str| NewEvent {
        title: "作業".into(),
        calendar: Some("sukima".into()),
        when: When::AllDay(day),
        color: color.into(),
        notes: String::new(),
    };
    for bad in ["red", "#12345", "#12345g", "4a90d9"] {
        assert!(matches!(
            store.add_event(new(bad), &settings, now()),
            Err(StoreError::Rejected(_))
        ));
    }
    let event = store.add_event(new("#4A90D9"), &settings, now()).unwrap();
    assert_eq!(event.color, "#4a90d9");
    let id = event.meta.id.to_string();
    let change = EventChange {
        color: Some(String::new()),
        ..EventChange::default()
    };
    let event = store.edit_event(&id, &change, &settings, now()).unwrap();
    assert_eq!(event.color, "");
}

#[test]
fn invalid_settings_are_rejected() {
    let mut store = Store::open_in_memory().unwrap();
    for (key, value) in [
        ("tz", "Mars/Olympus"),
        ("activity_start", "25:00"),
        ("buffer_min", "-1"),
        ("buffer_min", "100000"),
        ("ignore_all_day", "yes"),
        ("ical_url", "https://example.com"),
    ] {
        assert!(
            matches!(
                store.set_setting(key, value),
                Err(StoreError::InvalidSetting { .. })
            ),
            "{key}={value}"
        );
    }
    assert_eq!(store.settings().unwrap(), Settings::default());
}

#[test]
fn local_values_round_trip() {
    let mut store = Store::open_in_memory().unwrap();
    assert_eq!(store.local_value("secret_store").unwrap(), None);
    store.set_local_value("secret_store", "file").unwrap();
    store.set_local_value("secret_store", "keyring").unwrap();
    assert_eq!(
        store.local_value("secret_store").unwrap().as_deref(),
        Some("keyring")
    );
    store.delete_local_value("secret_store").unwrap();
    assert_eq!(store.local_value("secret_store").unwrap(), None);
    assert!(store.local_value("device_id").unwrap().is_some());
}

#[test]
fn new_events_go_to_google_by_default() {
    let mut store = Store::open_in_memory().unwrap();
    let settings = store.settings().unwrap();
    let day = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
    let new = || NewEvent {
        title: "会議".into(),
        calendar: None,
        when: When::AllDay(day),
        color: String::new(),
        notes: String::new(),
    };
    // Not logged in to Google: sukima.
    let e = store.add_event(new(), &settings, now()).unwrap();
    assert_eq!(e.calendar, CalendarRef::Sukima);
    store
        .replace_google_calendars(&[google_calendar("me@example.com", true, "owner")])
        .unwrap();
    let event = store.add_event(new(), &settings, now()).unwrap();
    assert_eq!(event.calendar, CalendarRef::Google("me@example.com".into()));
    store.set_setting("default_calendar", "sukima").unwrap();
    let settings = store.settings().unwrap();
    let event = store.add_event(new(), &settings, now()).unwrap();
    assert_eq!(event.calendar, CalendarRef::Sukima);
    store.set_setting("default_calendar", "google").unwrap();
    assert_eq!(store.settings().unwrap().default_calendar, None);
}

fn task_logs(store: &Store) -> Vec<GapLog> {
    store
        .gap_logs_between(
            NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
            NaiveDate::from_ymd_opt(2027, 1, 1).unwrap(),
        )
        .unwrap()
}

#[test]
fn scheduling_a_task_sets_its_time_and_logs_it() {
    let mut store = Store::open_in_memory().unwrap();
    let settings = store.settings().unwrap();
    let mut task = new_task(&store, "読書");
    task.repeat = Repeat::Never;
    store.save_task(&mut task, now()).unwrap();
    let id = task.meta.id.to_string();
    let tz = settings.tz;
    let h = |n: i64| now() + TimeDelta::hours(n);

    // Not after its start.
    assert!(
        store
            .schedule_task(&id, h(2), h(2), &settings, now())
            .is_err()
    );

    let t = store
        .schedule_task(&id, h(1), h(2), &settings, now())
        .unwrap();
    assert_eq!(t.status(now(), tz), TaskStatus::Scheduled);
    assert_eq!(store.find_task(&id).unwrap().scheduled, t.scheduled);
    let logs = task_logs(&store);
    assert_eq!(
        (logs.len(), logs[0].gap_start, logs[0].used_min),
        (1, h(1), 60)
    );

    // Moving a time that is not over keeps one log.
    store
        .schedule_task(&id, h(3), h(3) + TimeDelta::minutes(30), &settings, now())
        .unwrap();
    let logs = task_logs(&store);
    assert_eq!(
        (logs.len(), logs[0].gap_start, logs[0].used_min),
        (1, h(3), 30)
    );

    // Over without a report: passed; putting it back clears the time.
    let later = h(5);
    assert_eq!(
        store.find_task(&id).unwrap().status(later, tz),
        TaskStatus::Passed
    );
    let t = store.reopen_task(&id, later).unwrap();
    assert_eq!((t.status(later, tz), t.scheduled), (TaskStatus::Open, None));
    assert_eq!(task_logs(&store).len(), 0);

    // Done during its time, or before it: the time stays as it was.
    store
        .schedule_task(&id, h(6), h(7), &settings, later)
        .unwrap();
    let done_at = h(6) + TimeDelta::minutes(20);
    let t = store.complete_task(&id, done_at).unwrap();
    assert_eq!(t.status(done_at, tz), TaskStatus::Done);
    assert_eq!(t.scheduled.unwrap().end, h(7));
    let logs = task_logs(&store);
    assert_eq!(
        (logs.len(), logs[0].used_min, logs[0].completed),
        (1, 60, true)
    );

    // A done task's time can be moved; it stays done, with one log.
    let t = store
        .schedule_task(&id, h(8), h(9), &settings, done_at)
        .unwrap();
    assert_eq!(t.status(done_at, tz), TaskStatus::Done);
    let logs = task_logs(&store);
    assert_eq!(
        (logs.len(), logs[0].gap_start, logs[0].completed),
        (1, h(8), true)
    );

    // Not done after all: the time stays (scheduled again), and so does the log.
    let t = store.reopen_task(&id, done_at).unwrap();
    assert_eq!(t.status(done_at, tz), TaskStatus::Scheduled);
    assert_eq!(t.scheduled.unwrap().start, h(8));
    let logs = task_logs(&store);
    assert_eq!((logs.len(), logs[0].completed), (1, false));

    // Moving a time that is over moves its log too (no second log).
    let past = h(10);
    store
        .schedule_task(&id, h(9), h(10) - TimeDelta::minutes(30), &settings, past)
        .unwrap();
    let logs = task_logs(&store);
    assert_eq!((logs.len(), logs[0].gap_start), (1, h(9)));

    // Clearing the time drops its log.
    store.unschedule_task(&id, past).unwrap();
    assert_eq!(task_logs(&store).len(), 0);

    // Deleting the task drops all its logs, past ones too.
    store
        .schedule_task(&id, h(8), h(9), &settings, done_at)
        .unwrap();
    store.complete_task(&id, done_at).unwrap();
    store.remove_task(&id, done_at).unwrap();
    assert_eq!(task_logs(&store).len(), 0);
    let all: i64 = store
        .conn
        .query_row("SELECT count(*) FROM gap_logs WHERE deleted = 0", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(all, 0, "deleted, so other devices drop them too");
}

#[test]
fn a_repeating_task_open_again_gets_a_new_time_and_log() {
    let mut store = Store::open_in_memory().unwrap();
    let settings = store.settings().unwrap();
    let mut task = new_task(&store, "練習");
    task.repeat = Repeat::Daily;
    store.save_task(&mut task, now()).unwrap();
    let id = task.meta.id.to_string();
    let h = |n: i64| now() + TimeDelta::hours(n);
    store
        .schedule_task(&id, h(1), h(2), &settings, now())
        .unwrap();
    store.complete_task(&id, h(2)).unwrap();
    // The next day it is open again: a new time keeps yesterday's log.
    let next = h(30);
    let t = store
        .schedule_task(&id, h(31), h(32), &settings, next)
        .unwrap();
    assert_eq!(t.status(next, settings.tz), TaskStatus::Scheduled);
    assert_eq!(task_logs(&store).len(), 2);
}

#[test]
fn logs_of_deleted_tasks_are_left_out() {
    // A task deleted on another device (or before deleting dropped its logs)
    // leaves logs behind: they are not looked back on.
    let mut store = Store::open_in_memory().unwrap();
    let mut gone = new_task(&store, "消した");
    store.save_task(&mut gone, now()).unwrap();
    let kept = new_task(&store, "残す");
    let log = |store: &Store, task_id| GapLog {
        meta: store.new_meta(now()),
        date: now().date_naive(),
        gap_start: now(),
        gap_min: 15,
        task_id,
        used_min: 15,
        completed: true,
    };
    for task_id in [Some(gone.meta.id), Some(kept.meta.id), None] {
        let mut l = log(&store, task_id);
        store.save_gap_log(&mut l, now()).unwrap();
    }
    gone.meta.deleted = true;
    store.save_task(&mut gone, now()).unwrap();

    let day = now().date_naive();
    let ids: Vec<_> = store
        .gap_logs_between(day, day)
        .unwrap()
        .into_iter()
        .map(|l| l.task_id)
        .collect();
    // A task not here yet (still syncing) keeps its log.
    assert_eq!(ids.len(), 2);
    assert!(!ids.contains(&Some(gone.meta.id)));
}

#[test]
fn timetable_adds_lessons_to_sukima() {
    use chrono::{NaiveTime, Weekday};
    use sukima_core::{Class, Period};
    let mut store = Store::open_in_memory().unwrap();
    // Logged in to Google: lessons still go to sukima.
    store
        .replace_google_calendars(&[google_calendar("me@example.com", true, "owner")])
        .unwrap();
    let settings = store.settings().unwrap();
    let hm = |h, m| NaiveTime::from_hms_opt(h, m, 0).unwrap();
    let day = |d| NaiveDate::from_ymd_opt(2027, 4, d).unwrap();
    let mut plan = crate::Timetable {
        // Monday 5th to Sunday 18th: two weeks.
        from: day(5),
        to: day(18),
        periods: vec![
            Period {
                start: hm(9, 0),
                end: hm(10, 30),
            },
            Period {
                start: hm(0, 0),
                end: hm(0, 0),
            },
        ],
        classes: vec![
            Class {
                weekday: Weekday::Mon,
                period: 0,
                title: "数学".into(),
            },
            Class {
                weekday: Weekday::Fri,
                period: 0,
                title: "英語".into(),
            },
            Class {
                weekday: Weekday::Tue,
                period: 1,
                title: String::new(),
            },
        ],
    };
    assert_eq!(
        store.add_timetable(&plan, &settings, now(), true).unwrap(),
        4
    );
    let range = |s: &Store| {
        s.events_between(
            crate::edit::local(settings.tz, day(1), NaiveTime::MIN).unwrap(),
            crate::edit::local(settings.tz, day(30), NaiveTime::MIN).unwrap(),
        )
        .unwrap()
    };
    assert!(range(&store).is_empty(), "a dry run adds nothing");

    assert_eq!(
        store.add_timetable(&plan, &settings, now(), false).unwrap(),
        4
    );
    let events = range(&store);
    assert_eq!(events.len(), 4);
    assert!(events.iter().all(|e| e.calendar == CalendarRef::Sukima));
    assert_eq!(events[0].title, "数学");
    assert_eq!(
        events[0].start,
        crate::edit::local(settings.tz, day(5), hm(9, 0)).unwrap()
    );

    // A class in a period without times is explained.
    plan.classes[2].title = "物理".into();
    let e = store
        .add_timetable(&plan, &settings, now(), true)
        .unwrap_err();
    assert!(e.to_string().contains("2限の時間"), "{e}");
    plan.classes.truncate(2);
    plan.to = day(4);
    let e = store
        .add_timetable(&plan, &settings, now(), true)
        .unwrap_err();
    assert!(e.to_string().contains("終了日"), "{e}");
    plan.to = day(5) + TimeDelta::days(366);
    let e = store
        .add_timetable(&plan, &settings, now(), true)
        .unwrap_err();
    assert!(e.to_string().contains("1年以内"), "{e}");
}

#[test]
fn times_typed_without_a_colon_are_stored_as_hh_mm() {
    let mut store = Store::open_in_memory().unwrap();
    store.set_setting("activity_start", "630").unwrap();
    assert_eq!(
        store.settings().unwrap().activity_start,
        NaiveTime::from_hms_opt(6, 30, 0).unwrap()
    );
    assert!(store.set_setting("activity_end", "25:00").is_err());
}

#[test]
fn events_can_span_several_days() {
    let mut store = Store::open_in_memory().unwrap();
    let settings = store.settings().unwrap();
    let tz = settings.tz;
    let d = |day| NaiveDate::from_ymd_opt(2026, 12, day).unwrap();
    let hm = |h, m| NaiveTime::from_hms_opt(h, m, 0).unwrap();
    let local = |day, h| {
        tz.with_ymd_and_hms(2026, 12, day, h, 0, 0)
            .unwrap()
            .to_utc()
    };
    let new = |when| NewEvent {
        title: "旅行".into(),
        calendar: Some("sukima".into()),
        when,
        color: String::new(),
        notes: String::new(),
    };

    // All-day, 20th to 22nd: three days.
    let e = store
        .add_event(
            new(When::AllDays {
                first: d(20),
                last: d(22),
            }),
            &settings,
            now(),
        )
        .unwrap();
    assert!(e.all_day);
    assert_eq!((e.start, e.end), (local(20, 0), local(23, 0)));
    // Moving keeps the three days; a new last day changes them.
    let id = e.meta.id.to_string();
    let moved = EventChange {
        date: Some(d(24)),
        ..EventChange::default()
    };
    let e = store.edit_event(&id, &moved, &settings, now()).unwrap();
    assert_eq!((e.start, e.end), (local(24, 0), local(27, 0)));
    let longer = EventChange {
        end_date: Some(d(28)),
        ..EventChange::default()
    };
    let e = store.edit_event(&id, &longer, &settings, now()).unwrap();
    assert_eq!((e.start, e.end), (local(24, 0), local(29, 0)));

    // Timed, from the 20th 10:00 to the 22nd 18:00.
    let span = When::Span {
        start: d(20).and_time(hm(10, 0)),
        end: d(22).and_time(hm(18, 0)),
    };
    let e = store.add_event(new(span), &settings, now()).unwrap();
    assert!(!e.all_day);
    assert_eq!((e.start, e.end), (local(20, 10), local(22, 18)));
    // Moving only the date keeps the length.
    let id = e.meta.id.to_string();
    let e = store.edit_event(&id, &moved, &settings, now()).unwrap();
    assert_eq!((e.start, e.end), (local(24, 10), local(26, 18)));
    // New times with an end day.
    let change = EventChange {
        start: Some(hm(9, 0)),
        end: Some(hm(12, 0)),
        end_date: Some(d(25)),
        ..EventChange::default()
    };
    let e = store.edit_event(&id, &change, &settings, now()).unwrap();
    assert_eq!((e.start, e.end), (local(24, 9), local(25, 12)));

    // Ends before it starts.
    for when in [
        When::AllDays {
            first: d(20),
            last: d(19),
        },
        When::Span {
            start: d(20).and_time(hm(10, 0)),
            end: d(20).and_time(hm(9, 0)),
        },
    ] {
        assert!(matches!(
            store.add_event(new(when), &settings, now()),
            Err(StoreError::Rejected(_))
        ));
    }
}

#[test]
fn task_favorites_are_kept_in_order() {
    let mut store = Store::open_in_memory().unwrap();
    let fav = |title: &str, min| TaskFavorite {
        title: title.into(),
        estimate_min: min,
        place: Place::Home,
        energy: Energy::Low,
        priority: Priority::High,
    };
    assert_eq!(store.task_favorites().unwrap(), Vec::<TaskFavorite>::new());
    store.add_task_favorite(&fav("洗濯", 15)).unwrap();
    store.add_task_favorite(&fav(" 単語帳 ", 10)).unwrap();
    // The same title again changes it in place.
    let list = store.add_task_favorite(&fav("洗濯", 30)).unwrap();
    let titles: Vec<_> = list
        .iter()
        .map(|f| (f.title.as_str(), f.estimate_min))
        .collect();
    assert_eq!(titles, [("洗濯", 30), ("単語帳", 10)]);
    assert_eq!(list[0].place, Place::Home);
    assert_eq!(list[0].priority, Priority::High);

    assert!(store.add_task_favorite(&fav(" ", 10)).is_err());
    assert!(store.add_task_favorite(&fav("x", 0)).is_err());
    let list = store.remove_task_favorite("洗濯").unwrap();
    assert_eq!(list.len(), 1);
    for i in 1..MAX_FAVORITES {
        store.add_task_favorite(&fav(&format!("f{i}"), 5)).unwrap();
    }
    assert!(store.add_task_favorite(&fav("one more", 5)).is_err());
    // Changing one that is there still works when full.
    store.add_task_favorite(&fav("f1", 20)).unwrap();
}

#[test]
fn deleted_events_and_tasks_can_be_brought_back() {
    let mut store = Store::open_in_memory().unwrap();
    let settings = store.settings().unwrap();
    let day = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
    let event = store
        .add_event(
            NewEvent {
                title: "会議".into(),
                calendar: Some("sukima".into()),
                when: When::AllDay(day),
                color: String::new(),
                notes: String::new(),
            },
            &settings,
            now(),
        )
        .unwrap();
    let id = event.meta.id;
    store.remove_event(&id.to_string(), now()).unwrap();
    assert_eq!(store.day_events(day, &settings).unwrap().len(), 0);
    let back = store.restore_event(id, now()).unwrap();
    assert!(back.meta.updated_at > event.meta.updated_at);
    assert_eq!(store.day_events(day, &settings).unwrap().len(), 1);
    // Only a deleted one.
    assert!(matches!(
        store.restore_event(id, now()),
        Err(StoreError::NotFound { .. })
    ));

    let mut task = new_task(&store, "洗濯");
    store.save_task(&mut task, now()).unwrap();
    store.remove_task(&task.meta.id.to_string(), now()).unwrap();
    assert_eq!(store.tasks().unwrap().len(), 0);
    store.restore_task(task.meta.id, now()).unwrap();
    assert_eq!(store.tasks().unwrap().len(), 1);
}
