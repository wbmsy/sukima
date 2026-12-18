//! End-to-end tests: run the `sukima` binary against a temporary database.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

/// 2026-12-11 14:05 in Tokyo.
const NOW: &str = "2026-12-11T14:05:00+09:00";

struct Env {
    dir: PathBuf,
}

impl Env {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sukima-cli-test-{}-{}",
            std::process::id(),
            std::thread::current()
                .name()
                .unwrap_or("t")
                .replace("::", "-")
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }

    fn run(&self, args: &[&str]) -> (bool, String, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_sukima"))
            .arg("--db")
            .arg(self.dir.join("test.db"))
            .args(["--now", NOW])
            .args(args)
            .env_remove("SUKIMA_DB")
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    }

    fn ok(&self, args: &[&str]) -> String {
        let (ok, stdout, stderr) = self.run(args);
        assert!(ok, "sukima {args:?} failed: {stderr}");
        stdout
    }

    fn json(&self, args: &[&str]) -> Value {
        let mut all = args.to_vec();
        all.push("--json");
        serde_json::from_str(&self.ok(&all)).unwrap()
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn short_id(v: &Value) -> String {
    v["short_id"].as_str().unwrap().to_owned()
}

#[test]
fn task_lifecycle() {
    let env = Env::new();
    let task = env.json(&[
        "task",
        "add",
        "スケール練習",
        "-m",
        "12",
        "--place",
        "home",
        "-p",
        "1",
    ]);
    assert_eq!(task["title"], "スケール練習");
    assert_eq!(task["estimate_min"], 12);
    assert_eq!(task["place"], "home");
    assert_eq!(task["priority"], 1);
    let id = short_id(&task);

    let list = env.json(&["task", "ls"]);
    assert_eq!(list.as_array().unwrap().len(), 1);

    let done = env.json(&["done", &id]);
    assert_eq!(done["available"], false);
    assert!(done["done_at"].is_string());
    assert_eq!(env.json(&["task", "ls"]).as_array().unwrap().len(), 0);
    assert_eq!(
        env.json(&["task", "ls", "--all"]).as_array().unwrap().len(),
        1
    );

    let (ok, _, stderr) = env.run(&["done", &id]);
    assert!(!ok);
    assert!(stderr.contains("完了済み"), "{stderr}");

    env.ok(&["task", "rm", &id]);
    assert_eq!(
        env.json(&["task", "ls", "--all"]).as_array().unwrap().len(),
        0
    );
}

#[test]
fn events_shape_the_timeline_and_gaps() {
    let env = Env::new();
    env.ok(&["event", "add", "--cal", "sukima", "会議", "10:00", "11:00"]);
    // `block` stays as an alias of `event`.
    env.ok(&["block", "add", "--cal", "sukima", "作業", "13:00", "14:00"]);

    let gaps = env.json(&["gaps"]);
    let minutes: Vec<i64> = gaps
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["minutes"].as_i64().unwrap())
        .collect();
    // 7:00–9:55, 11:05–12:55, 14:05–23:30 (5 min buffer).
    assert_eq!(minutes, vec![175, 110, 565]);

    let today = env.json(&["today"]);
    assert_eq!(today["date"], "2026-12-11");
    assert_eq!(today["tz"], "Asia/Tokyo");
    let kinds: Vec<&str> = today["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, vec!["gap", "event", "gap", "event", "gap"]);
    assert_eq!(today["entries"][1]["calendar"], "sukima");

    let text = env.ok(&["today"]);
    assert!(text.contains("12月11日（金）"), "{text}");
    assert!(text.contains("14:05〜23:30"), "{text}");
    assert!(text.contains("← 今"), "{text}");
}

#[test]
fn event_can_cross_midnight_and_be_removed() {
    let env = Env::new();
    let event = env.json(&["event", "add", "--cal", "sukima", "夜", "23:00", "01:00"]);
    assert_eq!(event["start"], "2026-12-11T14:00:00Z");
    assert_eq!(event["end"], "2026-12-11T16:00:00Z");
    assert_eq!(event["calendar"], "sukima");
    env.ok(&["event", "rm", &short_id(&event)]);
    assert_eq!(env.json(&["event", "ls"]).as_array().unwrap().len(), 0);
}

#[test]
fn next_suggests_tasks_for_the_current_gap() {
    let env = Env::new();
    env.ok(&["event", "add", "--cal", "sukima", "作業", "13:00", "14:00"]);
    env.ok(&["event", "add", "--cal", "sukima", "移動", "14:20", "15:00"]);
    env.ok(&["task", "add", "英単語", "-m", "10"]);
    env.ok(&["task", "add", "長い作業", "-m", "60"]);
    env.ok(&["task", "add", "買い物", "-m", "5", "--place", "out"]);

    let next = env.json(&["next", "--at", "home"]);
    assert_eq!(next["gap"]["minutes"], 10);
    let titles: Vec<&str> = next["suggestions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["task"]["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, vec!["英単語"]);
    let reason = next["suggestions"][0]["reason"].as_str().unwrap();
    assert!(
        reason.starts_with("10分の隙間にぴったり（見積もり10分）"),
        "{reason}"
    );

    let text = env.ok(&["next"]);
    assert!(text.contains("今の隙間 14:05〜14:15（残り10分）"), "{text}");
}

#[test]
fn config_changes_the_activity_window() {
    let env = Env::new();
    env.ok(&["config", "set", "activity_start", "09:00"]);
    let config = env.json(&["config"]);
    assert_eq!(config["activity_start"], "09:00");
    let gaps = env.json(&["gaps"]);
    assert_eq!(gaps[0]["start"], "2026-12-11T00:00:00Z");

    let (ok, _, stderr) = env.run(&["config", "set", "ical_url", "https://example.com"]);
    assert!(!ok);
    assert!(stderr.contains("設定できません"), "{stderr}");
}

#[test]
fn unknown_id_is_reported_in_japanese() {
    let env = Env::new();
    let (ok, _, stderr) = env.run(&["done", "abcdef0"]);
    assert!(!ok);
    assert!(stderr.contains("一致するものがありません"), "{stderr}");
}

#[test]
fn secret_store_can_be_switched_to_a_private_file() {
    let env = Env::new();
    let (ok, _, stderr) = env.run(&["config", "set", "secret_store", "plaintext"]);
    assert!(!ok);
    assert!(stderr.contains("keyring か file"), "{stderr}");

    let config = env.json(&["config", "set", "secret_store", "file"]);
    assert_eq!(config["secret_store"], "file");

    let status = env.json(&["cal", "status"]);
    assert_eq!(status["secret_store"], "file");
    assert_eq!(status["logged_in"], false);

    let (ok, _, stderr) = env.run(&["cal", "login"]);
    assert!(!ok);
    assert!(stderr.contains("--client-json"), "{stderr}");

    let (ok, _, stderr) = env.run(&["cal", "ls"]);
    assert!(!ok);
    assert!(stderr.contains("ログインしていません"), "{stderr}");
}

#[test]
fn event_edit_changes_only_given_fields() {
    let env = Env::new();
    let event = env.json(&[
        "event", "add", "--cal", "sukima", "会議", "10:00", "11:00", "--notes", "部屋A",
    ]);
    let id = short_id(&event);

    let edited = env.json(&["event", "edit", &id, "--start", "10:30"]);
    assert_eq!(edited["start"], "2026-12-11T01:30:00Z");
    assert_eq!(edited["end"], "2026-12-11T02:00:00Z");
    assert_eq!(edited["title"], "会議");
    assert_eq!(edited["notes"], "部屋A");

    let moved = env.json(&[
        "event",
        "edit",
        &id,
        "--date",
        "2026-12-12",
        "--title",
        "定例",
    ]);
    assert_eq!(moved["start"], "2026-12-12T01:30:00Z");
    assert_eq!(moved["title"], "定例");
    assert_eq!(env.json(&["event", "ls"]).as_array().unwrap().len(), 0);
    assert_eq!(
        env.json(&["event", "ls", "--date", "2026-12-12"])
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let (ok, _, stderr) = env.run(&["event", "edit", &id, "--start", "11:00", "--end", "11:00"]);
    assert!(!ok);
    assert!(stderr.contains("同じ時刻"), "{stderr}");
}

#[test]
fn google_calendars_need_the_calendar_list_first() {
    let env = Env::new();
    let event = env.json(&["event", "add", "--cal", "sukima", "会議", "10:00", "11:00"]);
    let id = short_id(&event);

    let (ok, _, stderr) = env.run(&["event", "mv", &id, "--cal", "google"]);
    assert!(!ok);
    assert!(stderr.contains("sukima cal ls"), "{stderr}");

    let (ok, _, stderr) = env.run(&[
        "event",
        "add",
        "x",
        "09:00",
        "09:30",
        "--cal",
        "google:primary",
    ]);
    assert!(!ok);
    assert!(stderr.contains("sukima cal ls"), "{stderr}");

    let (ok, _, stderr) = env.run(&["event", "mv", &id, "--cal", "sukima"]);
    assert!(!ok);
    assert!(stderr.contains("すでに"), "{stderr}");

    let config = env.json(&["config", "set", "default_calendar", "sukima"]);
    assert_eq!(config["default_calendar"], "sukima");
}

#[test]
fn event_without_times_is_all_day() {
    let env = Env::new();
    let event = env.json(&[
        "event",
        "add",
        "--cal",
        "sukima",
        "休み",
        "--date",
        "2026-12-12",
    ]);
    assert_eq!(event["all_day"], true);
    assert_eq!(event["start"], "2026-12-11T15:00:00Z");
    assert_eq!(event["end"], "2026-12-12T15:00:00Z");
    let id = short_id(&event);

    let (ok, _, stderr) = env.run(&["event", "add", "--cal", "sukima", "片方だけ", "10:00"]);
    assert!(!ok, "a start without an end is refused");
    assert!(stderr.contains("<END>"), "{stderr}");

    // Moving the day keeps it all-day.
    let moved = env.json(&["event", "edit", &id, "--date", "2026-12-13"]);
    assert_eq!(moved["all_day"], true);
    assert_eq!(moved["start"], "2026-12-12T15:00:00Z");

    let (ok, _, stderr) = env.run(&["event", "edit", &id, "--start", "10:00"]);
    assert!(!ok);
    assert!(stderr.contains("両方"), "{stderr}");

    // Adding times makes it a timed event, and --all-day turns it back.
    let timed = env.json(&["event", "edit", &id, "--start", "10:00", "--end", "11:00"]);
    assert_eq!(timed["all_day"], false);
    assert_eq!(timed["start"], "2026-12-13T01:00:00Z");
    let back = env.json(&["event", "edit", &id, "--all-day"]);
    assert_eq!(back["all_day"], true);
    assert_eq!(back["start"], "2026-12-12T15:00:00Z");
    assert_eq!(back["end"], "2026-12-13T15:00:00Z");

    let text = env.ok(&["event", "ls", "--date", "2026-12-13"]);
    assert!(text.contains("終日"), "{text}");
}

#[test]
fn review_sums_the_gaps_of_each_week() {
    let env = Env::new();
    env.ok(&["event", "add", "--cal", "sukima", "会議", "10:00", "11:00"]);
    let weeks = env.json(&["review", "--weeks", "2"]);
    let weeks = weeks.as_array().unwrap();
    assert_eq!(weeks.len(), 2);
    // This week: Monday 12/7 to Thursday all day (7:00–23:30, 990 min
    // each) and Friday until 14:05: 7:00–9:55 and 11:05–14:05.
    assert_eq!(weeks[0]["start"], "2026-12-07");
    assert_eq!(weeks[0]["gap_min"], 4 * 990 + 175 + 180);
    assert_eq!(weeks[0]["used_min"], 0);
    assert_eq!(weeks[0]["rate"], 0);
    assert_eq!(weeks[0]["days"][5]["gap_min"], 0, "Saturday is to come");
    assert_eq!(weeks[1]["start"], "2026-11-30");
    assert_eq!(weeks[1]["gap_min"], 7 * 990);

    let text = env.ok(&["review"]);
    assert!(text.contains("活用率"), "{text}");
    assert!(text.contains("12/07〜"), "{text}");
}

#[test]
fn tasks_with_time_are_busy_then_done_or_passed() {
    let env = Env::new();
    // Now is 14:05. 30 minutes from 15:00.
    let task = env.json(&["task", "add", "読書", "-m", "30", "--at", "15:00"]);
    assert_eq!(task["status"], "scheduled");
    let reading = short_id(&task);

    let minutes: Vec<i64> = env
        .json(&["gaps"])
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["minutes"].as_i64().unwrap())
        .collect();
    // 7:00–14:55 and 15:35–23:30 (5 min buffer, as for events).
    assert_eq!(minutes, vec![475, 475]);
    let today = env.json(&["today"]);
    let kinds: Vec<&str> = today["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, vec!["gap", "task", "gap"]);

    // A task whose time is over has passed: hidden from `task ls`, and can
    // be put back (without its time).
    let old = env.json(&["task", "add", "メール", "-m", "15"]);
    let mail = short_id(&old);
    let old = env.json(&["task", "schedule", &mail, "13:00", "13:20"]);
    assert_eq!(old["status"], "passed");
    let listed = env.json(&["task", "ls"]);
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(
        env.json(&["task", "ls", "--all"]).as_array().unwrap().len(),
        2
    );
    let back = env.json(&["task", "reopen", &mail]);
    assert_eq!(back["status"], "open");
    assert!(back["scheduled"].is_null());

    let done = env.json(&["done", &reading]);
    assert_eq!(done["status"], "done");
    let (ok, _, stderr) = env.run(&["task", "reopen", &mail]);
    assert!(!ok && stderr.contains("完了していません"), "{stderr}");
}
