//! Tasks and suggestions: the task screen and the suggestion sheet.

use chrono::{DateTime, NaiveDate, NaiveTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use sukima_core::{
    Context, Energy, Gap, GapLog, Location, Place, Priority, Repeat, RuleSuggester, Suggester,
    Task, TaskStatus, Tz, Uuid, day_of,
};
use sukima_store::{Store, short_id};

use crate::AppError;
use crate::view::clock;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TaskItem {
    pub id: Uuid,
    pub short_id: String,
    pub title: String,
    pub estimate_min: u32,
    pub place: Place,
    pub energy: Energy,
    /// 1 (highest) to 3.
    pub priority: u8,
    pub repeat: Repeat,
    pub notes: String,
    /// Not done (or, for repeating tasks, not done today / this week).
    pub available: bool,
    pub status: TaskStatus,
    pub scheduled: Option<SlotItem>,
}

/// A task's time, in local time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SlotItem {
    pub date: NaiveDate,
    /// "13:00"
    pub start: String,
    pub end: String,
    /// "12/18（金） 13:00〜13:30"
    pub label: String,
}

impl TaskItem {
    fn new(task: &Task, now: DateTime<Utc>, tz: Tz) -> Self {
        Self {
            id: task.meta.id,
            short_id: short_id(task.meta.id),
            title: task.title.clone(),
            estimate_min: task.estimate_min,
            place: task.place,
            energy: task.energy,
            priority: task.priority.level(),
            repeat: task.repeat,
            notes: task.notes.clone(),
            available: task.is_available(now, tz),
            status: task.status(now, tz),
            scheduled: task.scheduled.map(|slot| {
                let start = slot.start.with_timezone(&tz);
                let wd = ["月", "火", "水", "木", "金", "土", "日"]
                    [chrono::Datelike::weekday(&start).num_days_from_monday() as usize];
                SlotItem {
                    date: start.date_naive(),
                    start: clock(slot.start, tz),
                    end: clock(slot.end, tz),
                    label: format!(
                        "{}（{wd}） {}〜{}",
                        start.format("%-m/%-d"),
                        clock(slot.start, tz),
                        clock(slot.end, tz)
                    ),
                }
            }),
        }
    }
}

/// What the task form sends.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TaskInput {
    pub title: String,
    pub estimate_min: u32,
    pub place: Place,
    pub energy: Energy,
    pub priority: u8,
    pub repeat: Repeat,
    #[serde(default)]
    pub notes: String,
    /// The time to set aside: its date and start ("HH:MM"); it lasts the
    /// estimate. Without `start` the task has no time (an upcoming time is
    /// cleared on update).
    #[serde(default)]
    pub date: Option<NaiveDate>,
    #[serde(default)]
    pub start: Option<String>,
}

fn parse_hm(s: &str) -> Result<NaiveTime, AppError> {
    sukima_core::parse_hm(s).ok_or_else(|| {
        AppError::new("開始時刻が正しくありません（00:00〜23:59 で入力してください）")
    })
}

impl TaskInput {
    fn apply(&self, task: &mut Task) -> Result<(), AppError> {
        let title = self.title.trim();
        if title.is_empty() {
            return Err(AppError::new("タイトルを入力してください"));
        }
        if !(1..=24 * 60).contains(&self.estimate_min) {
            return Err(AppError::new("所要時間は1分から24時間の間にしてください"));
        }
        title.clone_into(&mut task.title);
        task.estimate_min = self.estimate_min;
        task.place = self.place;
        task.energy = self.energy;
        task.priority = Priority::from_level(self.priority)
            .ok_or_else(|| AppError::new("優先度は1から3です"))?;
        task.repeat = self.repeat;
        task.notes.clone_from(&self.notes);
        Ok(())
    }

    /// The local date and start asked for, if any (today by default).
    fn when(
        &self,
        store: &Store,
        now: DateTime<Utc>,
    ) -> Result<Option<(NaiveDate, NaiveTime)>, AppError> {
        let Some(start) = self.start.as_deref().filter(|s| !s.trim().is_empty()) else {
            return Ok(None);
        };
        let date = match self.date {
            Some(d) => d,
            None => day_of(now, &store.settings()?)?,
        };
        Ok(Some((date, parse_hm(start)?)))
    }
}

/// Sets, moves or clears the task's time as `input` asks. An unchanged
/// time (or a done one left alone) is kept as it is.
fn apply_time(
    store: &mut Store,
    task: &Task,
    input: &TaskInput,
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    let settings = store.settings()?;
    let id = task.meta.id.to_string();
    match input.when(store, now)? {
        Some((date, start)) => {
            let current = task.scheduled.map(|s| {
                let local = s.start.with_timezone(&settings.tz);
                (local.date_naive(), local.time(), s.end - s.start)
            });
            let length = TimeDelta::minutes(i64::from(task.estimate_min));
            if current != Some((date, start, length)) {
                store.schedule_task_at(&id, date, start, None, &settings, now)?;
            }
        }
        None => {
            if task.status(now, settings.tz) == TaskStatus::Scheduled {
                store.unschedule_task(&id, now)?;
            }
        }
    }
    Ok(())
}

/// Open tasks (by priority), then scheduled ones (soonest first), then
/// done or passed ones (latest first).
/// For matching: katakana as hiragana, full-width letters and digits as
/// ASCII, lower case ("ﾒｰﾙ" is not handled; phones type full-width kana).
fn fold(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'ァ'..='ヶ' => char::from_u32(u32::from(c) - 0x60).unwrap_or(c),
            '！'..='～' => char::from_u32(u32::from(c) - 0xfee0).unwrap_or(c),
            '\u{3000}' => ' ',
            c => c,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// Whether every word of `query` is in the task's title or notes.
fn matches(query: &str, task: &TaskItem) -> bool {
    let text = fold(&format!("{}\n{}", task.title, task.notes));
    fold(query).split_whitespace().all(|w| text.contains(w))
}

/// The tasks of [`list`] that match `query` (all of them when it is blank).
pub fn search(store: &Store, query: &str, now: DateTime<Utc>) -> Result<Vec<TaskItem>, AppError> {
    Ok(list(store, now)?
        .into_iter()
        .filter(|t| matches(query, t))
        .collect())
}

pub fn list(store: &Store, now: DateTime<Utc>) -> Result<Vec<TaskItem>, AppError> {
    let tz = store.settings()?.tz;
    let mut tasks = store.tasks()?;
    tasks.sort_by_key(|t| {
        let finished = t.done_at.or(t.scheduled.map(|s| s.end));
        match t.status(now, tz) {
            TaskStatus::Open => (0, t.priority.level().into(), i64::from(t.estimate_min)),
            TaskStatus::Scheduled => (1, t.scheduled.map_or(0, |s| s.start.timestamp()), 0),
            TaskStatus::Done | TaskStatus::Passed => {
                (2, -finished.map_or(0, |at| at.timestamp()), 0)
            }
        }
    });
    Ok(tasks.iter().map(|t| TaskItem::new(t, now, tz)).collect())
}

pub fn add(store: &mut Store, input: TaskInput, now: DateTime<Utc>) -> Result<TaskItem, AppError> {
    let mut task = Task {
        meta: store.new_meta(now),
        title: String::new(),
        estimate_min: 0,
        place: Place::default(),
        energy: Energy::default(),
        priority: Priority::default(),
        notes: String::new(),
        done_at: None,
        repeat: Repeat::default(),
        scheduled: None,
    };
    input.apply(&mut task)?;
    input.when(store, now)?; // Refuse a bad time before saving anything.
    store.save_task(&mut task, now)?;
    apply_time(store, &task, &input, now)?;
    item(store, task.meta.id, now)
}

fn item(store: &Store, id: Uuid, now: DateTime<Utc>) -> Result<TaskItem, AppError> {
    Ok(TaskItem::new(&find(store, id)?, now, store.settings()?.tz))
}

fn find(store: &Store, id: Uuid) -> Result<Task, AppError> {
    Ok(store.find_task(&id.to_string())?)
}

pub fn update(
    store: &mut Store,
    id: Uuid,
    input: TaskInput,
    now: DateTime<Utc>,
) -> Result<TaskItem, AppError> {
    let mut task = find(store, id)?;
    input.apply(&mut task)?;
    input.when(store, now)?;
    store.save_task(&mut task, now)?;
    apply_time(store, &task, &input, now)?;
    item(store, id, now)
}

/// Marks a task done, or (with `done = false`) puts it back: a task whose
/// time is over then loses that time.
pub fn set_done(
    store: &mut Store,
    id: Uuid,
    done: bool,
    now: DateTime<Utc>,
) -> Result<TaskItem, AppError> {
    let id_text = id.to_string();
    if done {
        store.complete_task(&id_text, now)?;
    } else {
        store.reopen_task(&id_text, now)?;
    }
    item(store, id, now)
}

/// Clears the task's time: it is open again.
pub fn unschedule(store: &mut Store, id: Uuid, now: DateTime<Utc>) -> Result<TaskItem, AppError> {
    store.unschedule_task(&id.to_string(), now)?;
    item(store, id, now)
}

fn whole_minutes(d: TimeDelta) -> u32 {
    u32::try_from(d.num_minutes().max(0)).unwrap_or(u32::MAX)
}

/// "Done" in the suggestion sheet: the task is done, in this gap. The time
/// it took (its estimate, at most the gap) is logged as ending now.
pub fn done_in_gap(
    store: &mut Store,
    id: Uuid,
    gap_start: DateTime<Utc>,
    gap_end: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    let task = store.complete_task(&id.to_string(), now)?;
    let used = task.estimate_min.min(whole_minutes(gap_end - gap_start));
    let settings = store.settings()?;
    let mut log = GapLog {
        meta: store.new_meta(now),
        date: day_of(gap_start, &settings)?,
        gap_start: now - TimeDelta::minutes(i64::from(used)),
        gap_min: whole_minutes(gap_end - gap_start),
        task_id: Some(id),
        used_min: used,
        completed: true,
    };
    store.save_gap_log(&mut log, now)?;
    Ok(())
}

pub fn remove(store: &mut Store, id: Uuid, now: DateTime<Utc>) -> Result<(), AppError> {
    store.remove_task(&id.to_string(), now)?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SuggestionItem {
    pub task: TaskItem,
    pub reason: String,
    /// Minutes the estimate exceeds the remaining gap (0 when it fits).
    pub over_min: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SuggestView {
    /// "13:10〜14:00"
    pub range: String,
    /// Minutes left to use (from now for the current gap).
    pub minutes: i64,
    /// Where "start" puts the task unless another time is chosen ("HH:MM").
    pub start: String,
    pub current: bool,
    pub suggestions: Vec<SuggestionItem>,
}

/// The part of the gap still ahead.
fn usable(start: DateTime<Utc>, end: DateTime<Utc>, now: DateTime<Utc>) -> Result<Gap, AppError> {
    let start = start.max(now);
    if start >= end {
        return Err(AppError::new("この隙間はもう終わっています"));
    }
    Ok(Gap { start, end })
}

/// All available suggestions for a gap: fitting tasks first (best match first),
/// followed by tasks longer than the remaining gap (smallest overflow first).
/// `location` is `home`, `out` or absent; without `energy` it is inferred from
/// the time of day.
pub fn suggest(
    store: &Store,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    location: Option<&str>,
    energy: Option<Energy>,
    now: DateTime<Utc>,
) -> Result<SuggestView, AppError> {
    let tz = store.settings()?.tz;
    let gap = usable(start, end, now)?;
    let available_min = gap.minutes();
    let location = match location {
        Some("home") => Some(Location::Home),
        Some("out") => Some(Location::Out),
        _ => None,
    };
    let ctx = Context {
        now,
        tz,
        location,
        energy,
    };
    let tasks = store.tasks()?;
    let mut suggestions: Vec<SuggestionItem> = RuleSuggester { limit: usize::MAX }
        .suggest(&gap, &ctx, &tasks)
        .into_iter()
        .filter_map(|s| {
            let task = tasks.iter().find(|t| t.meta.id == s.task_id)?;
            Some(SuggestionItem {
                task: TaskItem::new(task, now, tz),
                reason: s.reason,
                over_min: 0,
            })
        })
        .collect();
    let mut overflow: Vec<(&Task, i64)> = tasks
        .iter()
        .filter(|t| t.is_available(now, tz))
        .filter(|t| {
            matches!(
                (t.place, location),
                (Place::Anywhere, _)
                    | (_, None)
                    | (Place::Home, Some(Location::Home))
                    | (Place::Out, Some(Location::Out))
            )
        })
        .filter_map(|t| {
            let over = i64::from(t.estimate_min) - available_min;
            (over > 0).then_some((t, over))
        })
        .collect();
    overflow.sort_by_key(|(t, over)| (*over, t.priority.level(), t.meta.id));
    suggestions.extend(overflow.into_iter().map(|(task, over_min)| {
        let mut reasons = vec![format!(
            "{available_min}分の隙間を{over_min}分過ぎます（見積もり{}分）",
            task.estimate_min
        )];
        if matches!(
            (task.place, location),
            (Place::Home, Some(Location::Home)) | (Place::Out, Some(Location::Out))
        ) {
            reasons.push(match task.place {
                Place::Home => "家でできる".to_owned(),
                _ => "外出先でできる".to_owned(),
            });
        }
        if task.priority == Priority::High {
            reasons.push("優先度：高".to_owned());
        }
        SuggestionItem {
            task: TaskItem::new(task, now, tz),
            reason: reasons.join("、"),
            over_min,
        }
    }));
    Ok(SuggestView {
        range: format!("{}〜{}", clock(start, tz), clock(end, tz)),
        minutes: available_min,
        start: clock(gap.start, tz),
        current: start <= now,
        suggestions,
    })
}

/// Truncates a timestamp down to whole minutes so minute-resolution clock
/// values ("HH:MM") match the displayed gap boundaries.
fn floor_minute(t: DateTime<Utc>) -> DateTime<Utc> {
    let sub = TimeDelta::seconds(i64::from(chrono::Timelike::second(&t)))
        + TimeDelta::nanoseconds(i64::from(chrono::Timelike::nanosecond(&t)));
    t - sub
}

/// "Start" in the suggestion sheet: sets aside time for the task for its
/// estimate (which may extend past the gap's end), from `at` ("HH:MM", a
/// time in the gap) or else from now (or the gap's start).
pub fn start(
    store: &mut Store,
    task_id: Uuid,
    gap_start: DateTime<Utc>,
    gap_end: DateTime<Utc>,
    at: Option<&str>,
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    let task = find(store, task_id)?;
    let settings = store.settings()?;
    let tz = settings.tz;
    let min_start = floor_minute(gap_start);
    let start = if let Some(at) = at.filter(|s| !s.trim().is_empty()) {
        let time = parse_hm(at)?;
        let local = |day: NaiveDate| {
            day.and_time(time)
                .and_local_timezone(tz)
                .earliest()
                .map(|t| t.to_utc())
        };
        let day = min_start.with_timezone(&tz).date_naive();
        let first = local(day);
        // A gap past midnight: the time may be on the next day.
        let start = match first {
            Some(t) if t >= min_start => Some(t),
            _ => day.succ_opt().and_then(local),
        };
        start
            .filter(|t| min_start <= *t && *t < gap_end)
            .ok_or_else(|| {
                AppError::new(format!(
                    "隙間（{}〜{}）の中の時刻にしてください",
                    clock(gap_start, tz),
                    clock(gap_end, tz)
                ))
            })?
    } else {
        let gap = usable(gap_start, gap_end, now)?;
        // Whole minutes, so the time lines up with the clock.
        floor_minute(gap.start)
    };
    let end = start + TimeDelta::minutes(i64::from(task.estimate_min));
    store.schedule_task(&task_id.to_string(), start, end, &settings, now)?;
    Ok(())
}

/// Sets or moves the task's time to `start..end` on `date` (local "HH:MM";
/// an end before the start is on the next day). Done tasks stay done.
pub fn reschedule(
    store: &mut Store,
    id: Uuid,
    date: NaiveDate,
    start: &str,
    end: &str,
    now: DateTime<Utc>,
) -> Result<TaskItem, AppError> {
    let start = parse_hm(start)?;
    let end = sukima_core::parse_hm(end).ok_or_else(|| {
        AppError::new("終了時刻が正しくありません（00:00〜23:59 で入力してください）")
    })?;
    let settings = store.settings()?;
    store.schedule_task_at(&id.to_string(), date, start, Some(end), &settings, now)?;
    item(store, id, now)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use chrono::TimeZone;

    use super::*;

    #[test]
    fn search_folds_kana_width_and_case() {
        let mut store = Store::open_in_memory().unwrap();
        for (title, notes) in [
            ("メールを返す", ""),
            ("Anki 単語", "ＴＯＥＩＣ"),
            ("洗濯", ""),
        ] {
            let input = super::TaskInput {
                title: title.into(),
                estimate_min: 10,
                place: sukima_core::Place::Anywhere,
                energy: sukima_core::Energy::Mid,
                priority: 2,
                repeat: sukima_core::Repeat::Never,
                notes: notes.into(),
                date: None,
                start: None,
            };
            add(&mut store, input, Utc::now()).unwrap();
        }
        let titles = |q: &str| -> Vec<String> {
            search(&store, q, Utc::now())
                .unwrap()
                .into_iter()
                .map(|t| t.title)
                .collect()
        };
        assert_eq!(titles("めーる"), ["メールを返す"]);
        assert_eq!(titles("toeic"), ["Anki 単語"]);
        assert_eq!(titles("ANKI　単語"), ["Anki 単語"]);
        assert_eq!(titles("anki 洗濯"), Vec::<String>::new());
        assert_eq!(titles(" ").len(), 3);
    }

    fn at(h: u32, m: u32) -> DateTime<Utc> {
        Tz::Asia__Tokyo
            .with_ymd_and_hms(2026, 12, 11, h, m, 0)
            .unwrap()
            .to_utc()
    }

    fn input(title: &str, minutes: u32) -> TaskInput {
        TaskInput {
            title: title.into(),
            estimate_min: minutes,
            place: Place::Anywhere,
            energy: Energy::Low,
            priority: 2,
            repeat: Repeat::Never,
            notes: String::new(),
            date: None,
            start: None,
        }
    }

    #[test]
    fn add_list_done_and_remove() {
        let mut store = Store::open_in_memory().unwrap();
        let a = add(&mut store, input("メール返信", 10), at(9, 0)).unwrap();
        let mut urgent = input("請求書", 15);
        urgent.priority = 1;
        let b = add(&mut store, urgent, at(9, 0)).unwrap();
        assert_eq!(
            list(&store, at(9, 0))
                .unwrap()
                .iter()
                .map(|t| t.id)
                .collect::<Vec<_>>(),
            vec![b.id, a.id],
            "higher priority first"
        );
        set_done(&mut store, b.id, true, at(9, 5)).unwrap();
        let tasks = list(&store, at(9, 6)).unwrap();
        assert_eq!(tasks[0].id, a.id, "done tasks go last");
        assert!(!tasks[1].available);
        remove(&mut store, a.id, at(9, 7)).unwrap();
        assert_eq!(list(&store, at(9, 8)).unwrap().len(), 1);

        assert!(add(&mut store, input("  ", 10), at(9, 0)).is_err());
        assert!(add(&mut store, input("x", 0), at(9, 0)).is_err());
    }

    #[test]
    fn suggestions_list_fitting_tasks_before_overflowing_ones() {
        let mut store = Store::open_in_memory().unwrap();
        add(&mut store, input("短い", 10), at(9, 0)).unwrap();
        add(&mut store, input("長い", 50), at(9, 0)).unwrap();
        // 13:00–14:00, but it is already 13:30: only 30 minutes are left.
        let v = suggest(&store, at(13, 0), at(14, 0), None, None, at(13, 30)).unwrap();
        assert!(v.current);
        assert_eq!(v.minutes, 30);
        assert_eq!(v.range, "13:00〜14:00");
        let summary: Vec<(&str, i64)> = v
            .suggestions
            .iter()
            .map(|s| (s.task.title.as_str(), s.over_min))
            .collect();
        assert_eq!(summary, vec![("短い", 0), ("長い", 20)]);
        assert_ne!(v.suggestions[0].reason, "");
        assert!(v.suggestions[1].reason.contains("20分過ぎます"));

        assert!(suggest(&store, at(13, 0), at(14, 0), None, None, at(14, 0)).is_err());
    }

    #[test]
    fn suggestions_are_not_limited_to_three() {
        let mut store = Store::open_in_memory().unwrap();
        for i in 1..=5 {
            add(&mut store, input(&format!("タスク{i}"), 10), at(9, 0)).unwrap();
        }
        let v = suggest(&store, at(13, 0), at(14, 0), None, None, at(12, 0)).unwrap();
        assert_eq!(v.suggestions.len(), 5);
    }

    #[test]
    fn starting_a_task_sets_its_time_in_the_gap() {
        let mut store = Store::open_in_memory().unwrap();
        let t = add(&mut store, input("読書", 45), at(9, 0)).unwrap();
        let now = at(13, 10) + TimeDelta::seconds(25);
        start(&mut store, t.id, at(13, 0), at(13, 30), None, now).unwrap();
        let item = list(&store, now).unwrap().remove(0);
        assert_eq!(item.status, TaskStatus::Scheduled);
        let slot = item.scheduled.unwrap();
        assert_eq!((slot.start.as_str(), slot.end.as_str()), ("13:10", "13:55"));
        assert_eq!(slot.label, "12/11（金） 13:10〜13:55");
        assert_eq!(store.events_between(at(13, 0), at(14, 0)).unwrap().len(), 0);

        let day = at(13, 0).with_timezone(&Tz::Asia__Tokyo).date_naive();
        let logs = store.gap_logs_between(day, day).unwrap();
        assert_eq!(logs.len(), 1);
        assert_eq!((logs[0].gap_start, logs[0].used_min), (at(13, 10), 45));
        set_done(&mut store, t.id, true, at(13, 40)).unwrap();
        assert!(store.gap_logs_between(day, day).unwrap()[0].completed);
    }

    #[test]
    fn starting_at_a_chosen_time_in_the_gap() {
        let mut store = Store::open_in_memory().unwrap();
        let t = add(&mut store, input("読書", 30), at(9, 0)).unwrap();
        let now = at(13, 5);
        let e = start(&mut store, t.id, at(13, 0), at(14, 0), Some("14:00"), now).unwrap_err();
        assert!(e.message.contains("13:00〜14:00"), "{}", e.message);
        start(&mut store, t.id, at(13, 0), at(14, 0), Some("13:45"), now).unwrap();
        let slot = list(&store, now).unwrap().remove(0).scheduled.unwrap();
        assert_eq!((slot.start.as_str(), slot.end.as_str()), ("13:45", "14:15"));
        // Even before now, within the gap ("I started a bit ago").
        start(&mut store, t.id, at(13, 0), at(14, 0), Some("13:00"), now).unwrap();
        let slot = list(&store, now).unwrap().remove(0).scheduled.unwrap();
        assert_eq!((slot.start.as_str(), slot.end.as_str()), ("13:00", "13:30"));

        // Matching the gap's displayed start minute works even if gap_start has seconds/ms.
        let subminute_start = at(13, 5) + TimeDelta::seconds(18) + TimeDelta::milliseconds(420);
        start(
            &mut store,
            t.id,
            subminute_start,
            at(14, 0),
            Some("13:05"),
            now,
        )
        .unwrap();
        let slot = list(&store, now).unwrap().remove(0).scheduled.unwrap();
        assert_eq!((slot.start.as_str(), slot.end.as_str()), ("13:05", "13:35"));

        // Starting without `at` strips nanoseconds as well as seconds.
        let now_ms = at(13, 10) + TimeDelta::seconds(25) + TimeDelta::milliseconds(750);
        start(&mut store, t.id, at(13, 0), at(14, 0), None, now_ms).unwrap();
        let scheduled = store
            .find_task(&t.id.to_string())
            .unwrap()
            .scheduled
            .unwrap();
        assert_eq!(scheduled.start, at(13, 10));
    }

    #[test]
    fn a_done_task_keeps_its_time_and_can_be_moved() {
        let mut store = Store::open_in_memory().unwrap();
        let mut timed = input("散歩", 30);
        timed.start = Some("15:00".into());
        let t = add(&mut store, timed, at(9, 0)).unwrap();
        let t = set_done(&mut store, t.id, true, at(9, 30)).unwrap();
        assert_eq!(t.status, TaskStatus::Done);
        assert_eq!(t.scheduled.as_ref().unwrap().start, "15:00");
        let day = NaiveDate::from_ymd_opt(2026, 12, 12).unwrap();
        let t = reschedule(&mut store, t.id, day, "8:00", "9:15", at(9, 40)).unwrap();
        assert_eq!(t.status, TaskStatus::Done);
        let slot = t.scheduled.unwrap();
        assert_eq!(
            (slot.date, slot.start.as_str(), slot.end.as_str()),
            (day, "08:00", "09:15")
        );
        assert!(reschedule(&mut store, t.id, day, "8:00", "8時", at(9, 40)).is_err());
        let t = set_done(&mut store, t.id, false, at(9, 50)).unwrap();
        assert_eq!(t.status, TaskStatus::Scheduled);
    }

    #[test]
    fn a_done_task_can_be_moved_from_the_task_screen() {
        let mut store = Store::open_in_memory().unwrap();
        let mut timed = input("散歩", 30);
        timed.start = Some("15:00".into());
        let t = add(&mut store, timed.clone(), at(9, 0)).unwrap();
        set_done(&mut store, t.id, true, at(9, 30)).unwrap();
        timed.start = Some("17:00".into());
        let t = update(&mut store, t.id, timed, at(9, 40)).unwrap();
        assert_eq!(t.status, TaskStatus::Done);
        assert_eq!(t.scheduled.unwrap().start, "17:00");
    }

    #[test]
    fn a_time_can_be_given_changed_and_cleared() {
        let mut store = Store::open_in_memory().unwrap();
        let mut timed = input("散歩", 30);
        timed.start = Some("15:00".into());
        let t = add(&mut store, timed.clone(), at(9, 0)).unwrap();
        assert_eq!(t.status, TaskStatus::Scheduled);
        assert_eq!(t.scheduled.as_ref().unwrap().end, "15:30");
        add(&mut store, input("読書", 10), at(9, 0)).unwrap();
        let order: Vec<_> = list(&store, at(9, 0))
            .unwrap()
            .into_iter()
            .map(|t| t.title)
            .collect();
        assert_eq!(order, vec!["読書", "散歩"], "open first, then scheduled");

        let mut bad = timed.clone();
        bad.start = Some("3時".into());
        assert!(update(&mut store, t.id, bad, at(9, 0)).is_err());

        // Over: passed; putting it back clears the time.
        assert_eq!(
            list(&store, at(16, 0)).unwrap()[1].status,
            TaskStatus::Passed
        );
        let back = set_done(&mut store, t.id, false, at(16, 0)).unwrap();
        assert_eq!((back.status, back.scheduled), (TaskStatus::Open, None));

        let again = update(&mut store, t.id, timed, at(9, 0)).unwrap();
        assert_eq!(again.status, TaskStatus::Scheduled);
        let cleared = update(&mut store, t.id, input("散歩", 30), at(9, 0)).unwrap();
        assert_eq!(
            (cleared.status, cleared.scheduled),
            (TaskStatus::Open, None)
        );
    }

    #[test]
    fn done_in_a_gap_is_logged() {
        let mut store = Store::open_in_memory().unwrap();
        let t = add(&mut store, input("メール", 45), at(9, 0)).unwrap();
        done_in_gap(&mut store, t.id, at(13, 0), at(13, 30), at(13, 5)).unwrap();
        assert!(!list(&store, at(13, 6)).unwrap()[0].available);
        let day = at(13, 0).with_timezone(&Tz::Asia__Tokyo).date_naive();
        let logs = store.gap_logs_between(day, day).unwrap();
        assert_eq!((logs[0].used_min, logs[0].completed), (30, true));
        assert_eq!(
            logs[0].gap_start,
            at(13, 5) - TimeDelta::minutes(30),
            "ends when reported"
        );
    }
}
