//! Command implementations. Each loads from the store, calls `sukima-core`, and
//! prints either text or JSON.

use std::io::{self, Write};
use std::path::PathBuf;

use anyhow::{Context as _, bail};
use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;
use sukima_core::{
    Context, Event, Gap, Priority, RuleSuggester, Settings, Suggester, Task, TaskStatus,
    current_or_next_gap, day_of, gaps_for_day, timeline,
};
use sukima_store::{SETTING_KEYS, Store, StoreError, setting_value, short_id};

use crate::format::{self, GapView, TaskView};
use crate::{Cli, Command, ConfigCommand, EventCommand, TaskAddArgs, TaskCommand};
use sukima_store::local_keys::SECRET_STORE as SECRET_STORE_KEY;

pub(crate) struct App {
    pub(crate) store: Store,
    pub(crate) settings: Settings,
    pub(crate) now: DateTime<Utc>,
    pub(crate) json: bool,
    pub(crate) out: io::StdoutLock<'static>,
    pub(crate) db_path: PathBuf,
}

pub fn run(cli: Cli) -> anyhow::Result<()> {
    let path = match cli.db {
        Some(p) => p,
        None => crate::default_db_path()?,
    };
    let store = Store::open(&path)
        .with_context(|| format!("データベースを開けません: {}", path.display()))?;
    let settings = store.settings()?;
    let mut app = App {
        store,
        settings,
        now: cli.now.unwrap_or_else(Utc::now),
        json: cli.json,
        out: io::stdout().lock(),
        db_path: path,
    };
    match cli.command {
        Command::Today(d) => app.today(d.date),
        Command::Gaps(d) => app.gaps(d.date),
        Command::Next(a) => app.next(a.at.map(Into::into), a.energy.map(Into::into)),
        Command::Task(TaskCommand::Add(a)) => app.task_add(a),
        Command::Task(TaskCommand::Ls { all }) => app.task_ls(all),
        Command::Task(TaskCommand::Rm { id }) => app.task_rm(&id),
        Command::Task(TaskCommand::Schedule {
            id,
            start,
            end,
            date,
        }) => app.task_schedule(&id, date, start, end),
        Command::Task(TaskCommand::Unschedule { id }) => app.task_unschedule(&id),
        Command::Task(TaskCommand::Reopen { id }) => app.task_reopen(&id),
        Command::Done { id } => app.done(&id),
        Command::Review { weeks } => app.review(weeks),
        Command::Event(EventCommand::Add(a)) => app.event_add(a),
        Command::Event(EventCommand::Ls(d)) => app.event_ls(d.date),
        Command::Event(EventCommand::Edit(a)) => app.event_edit(a),
        Command::Event(EventCommand::Mv { id, cal }) => app.event_mv(&id, &cal),
        Command::Event(EventCommand::Rm { id }) => app.event_rm(&id),
        Command::Config { action: None } => app.config_show(),
        Command::Config {
            action: Some(ConfigCommand::Set { key, value }),
        } => app.config_set(&key, &value),
        Command::Cal(c) => app.cal(c),
        Command::Sync { action } => app.sync(action),
    }
}

impl App {
    pub(crate) fn json(&mut self, value: &impl Serialize) -> anyhow::Result<()> {
        serde_json::to_writer_pretty(&mut self.out, value)?;
        writeln!(self.out)?;
        Ok(())
    }

    pub(crate) fn day(&self, date: Option<NaiveDate>) -> anyhow::Result<NaiveDate> {
        match date {
            Some(d) => Ok(d),
            None => Ok(day_of(self.now, &self.settings)?),
        }
    }

    /// Events that can affect `day`'s gaps (the window plus buffer).
    pub(crate) fn load_day(&self, day: NaiveDate) -> anyhow::Result<Vec<Event>> {
        Ok(self.store.day_events(day, &self.settings)?)
    }

    fn today(&mut self, date: Option<NaiveDate>) -> anyhow::Result<()> {
        let day = self.day(date)?;
        let events = self.load_day(day)?;
        let tasks = self.store.tasks()?;
        let t = timeline(day, &self.settings, &events, &tasks)?;
        if self.json {
            return self.json(&t);
        }
        let tz = self.settings.tz;
        writeln!(
            self.out,
            "{}  {}〜{}",
            format::date_heading(day),
            format::clock(t.window_start, day, tz),
            format::clock(t.window_end, day, tz)
        )?;
        let names = self.calendar_names()?;
        for entry in &t.entries {
            let line = format::entry_line(entry, day, tz, self.now, &names);
            writeln!(self.out, "  {line}")?;
        }
        if t.entries.is_empty() {
            writeln!(self.out, "  （予定も隙間もありません）")?;
        }
        Ok(())
    }

    fn gaps(&mut self, date: Option<NaiveDate>) -> anyhow::Result<()> {
        let day = self.day(date)?;
        let events = self.load_day(day)?;
        let gaps = gaps_for_day(day, &self.settings, &events, &self.store.tasks()?)?;
        if self.json {
            let views: Vec<GapView> = gaps.iter().map(|g| GapView::from(*g)).collect();
            return self.json(&views);
        }
        let total: i64 = gaps.iter().map(|g| g.minutes()).sum();
        writeln!(
            self.out,
            "{}の隙間  {}件・合計{}分",
            format::date_heading(day),
            gaps.len(),
            total
        )?;
        for g in &gaps {
            writeln!(
                self.out,
                "  {}  {}分",
                format::range(g.start, g.end, day, self.settings.tz),
                g.minutes()
            )?;
        }
        Ok(())
    }

    fn next(
        &mut self,
        location: Option<sukima_core::Location>,
        energy: Option<sukima_core::Energy>,
    ) -> anyhow::Result<()> {
        let day = day_of(self.now, &self.settings)?;
        let events = self.load_day(day)?;
        let tasks = self.store.tasks()?;
        let gaps = gaps_for_day(day, &self.settings, &events, &tasks)?;
        let gap = current_or_next_gap(&gaps, self.now);
        let ctx = Context {
            now: self.now,
            tz: self.settings.tz,
            location,
            energy,
        };
        let suggestions = gap.map_or_else(Vec::new, |g| {
            RuleSuggester::default().suggest(&g, &ctx, &tasks)
        });
        let find = |id| tasks.iter().find(|t| t.meta.id == id);

        if self.json {
            #[derive(Serialize)]
            struct SuggestionView<'a> {
                task: TaskView<'a>,
                score: i32,
                reason: &'a str,
            }
            #[derive(Serialize)]
            struct NextView<'a> {
                gap: Option<GapView>,
                suggestions: Vec<SuggestionView<'a>>,
            }
            let view = NextView {
                gap: gap.map(GapView::from),
                suggestions: suggestions
                    .iter()
                    .filter_map(|s| {
                        Some(SuggestionView {
                            task: TaskView::new(find(s.task_id)?, &ctx),
                            score: s.score,
                            reason: &s.reason,
                        })
                    })
                    .collect(),
            };
            return self.json(&view);
        }

        let Some(gap) = gap else {
            writeln!(self.out, "今日はもう隙間がありません")?;
            return Ok(());
        };
        writeln!(
            self.out,
            "{}",
            format::gap_heading(gap, self.now, day, self.settings.tz)
        )?;
        if suggestions.is_empty() {
            writeln!(self.out, "  この隙間に合うタスクがありません")?;
        }
        for (i, s) in suggestions.iter().enumerate() {
            let Some(task) = find(s.task_id) else {
                continue;
            };
            writeln!(
                self.out,
                "  {}. {}  [{}]",
                i + 1,
                task.title,
                short_id(task.meta.id)
            )?;
            writeln!(self.out, "     {}", s.reason)?;
        }
        Ok(())
    }

    fn task_add(&mut self, a: TaskAddArgs) -> anyhow::Result<()> {
        if a.title.trim().is_empty() {
            bail!("タイトルを入力してください");
        }
        let mut task = Task {
            meta: self.store.new_meta(self.now),
            title: a.title,
            estimate_min: a.minutes,
            place: a.place.into(),
            energy: a.energy.into(),
            priority: Priority::from_level(a.priority).unwrap_or_default(),
            notes: a.notes,
            done_at: None,
            repeat: a.repeat.into(),
            scheduled: None,
        };
        self.store.save_task(&mut task, self.now)?;
        if let Some(at) = a.at {
            let date = self.day(a.date)?;
            let id = task.meta.id.to_string();
            task = self
                .store
                .schedule_task_at(&id, date, at, None, &self.settings, self.now)?;
        }
        self.print_task("追加しました", &task)
    }

    fn task_schedule(
        &mut self,
        id: &str,
        date: Option<NaiveDate>,
        start: chrono::NaiveTime,
        end: Option<chrono::NaiveTime>,
    ) -> anyhow::Result<()> {
        let date = self.day(date)?;
        let task = self
            .store
            .schedule_task_at(id, date, start, end, &self.settings, self.now)
            .map_err(not_found_ja)?;
        self.print_task("時間を決めました", &task)
    }

    fn task_unschedule(&mut self, id: &str) -> anyhow::Result<()> {
        let task = self
            .store
            .unschedule_task(id, self.now)
            .map_err(not_found_ja)?;
        self.print_task("時間を外しました", &task)
    }

    fn task_reopen(&mut self, id: &str) -> anyhow::Result<()> {
        let task = self.store.find_task(id).map_err(not_found_ja)?;
        if !matches!(
            task.status(self.now, self.settings.tz),
            TaskStatus::Done | TaskStatus::Passed
        ) {
            bail!("「{}」は完了していません", task.title);
        }
        let task = self.store.reopen_task(id, self.now)?;
        self.print_task("戻しました", &task)
    }

    fn print_task(&mut self, verb: &str, task: &Task) -> anyhow::Result<()> {
        let ctx = self.context();
        if self.json {
            return self.json(&TaskView::new(task, &ctx));
        }
        writeln!(self.out, "{verb}：{}", format::task_line(task, &ctx))?;
        Ok(())
    }

    fn context(&self) -> Context {
        Context {
            now: self.now,
            tz: self.settings.tz,
            location: None,
            energy: None,
        }
    }

    fn task_ls(&mut self, all: bool) -> anyhow::Result<()> {
        let ctx = self.context();
        let tasks: Vec<Task> = self
            .store
            .tasks()?
            .into_iter()
            .filter(|t| {
                all || matches!(
                    t.status(ctx.now, ctx.tz),
                    TaskStatus::Open | TaskStatus::Scheduled
                )
            })
            .collect();
        if self.json {
            let views: Vec<TaskView> = tasks.iter().map(|t| TaskView::new(t, &ctx)).collect();
            return self.json(&views);
        }
        if tasks.is_empty() {
            writeln!(self.out, "タスクはありません（sukima task add で追加）")?;
        }
        for t in &tasks {
            writeln!(self.out, "  {}", format::task_line(t, &ctx))?;
        }
        Ok(())
    }

    fn task_rm(&mut self, id: &str) -> anyhow::Result<()> {
        let task = self.store.remove_task(id, self.now).map_err(not_found_ja)?;
        self.print_task("削除しました", &task)
    }

    fn done(&mut self, id: &str) -> anyhow::Result<()> {
        let task = self.store.find_task(id).map_err(not_found_ja)?;
        if task.status(self.now, self.settings.tz) == TaskStatus::Done {
            bail!("「{}」は完了済みです", task.title);
        }
        let task = self.store.complete_task(id, self.now)?;
        self.print_task("完了しました", &task)
    }

    fn review(&mut self, weeks: u32) -> anyhow::Result<()> {
        let weeks = self.store.review_weeks(&self.settings, weeks, self.now)?;
        if self.json {
            #[derive(Serialize)]
            struct WeekJson<'a> {
                #[serde(flatten)]
                week: &'a sukima_core::WeekReview,
                rate: Option<u32>,
            }
            let views: Vec<WeekJson> = weeks
                .iter()
                .map(|week| WeekJson {
                    week,
                    rate: week.rate(),
                })
                .collect();
            return self.json(&views);
        }
        writeln!(
            self.out,
            "週            隙間        使った      活用率  完了"
        )?;
        for w in &weeks {
            let rate = w.rate().map_or_else(|| "—".to_owned(), |r| format!("{r}%"));
            writeln!(
                self.out,
                "{}〜  {:<10}  {:<10}  {:>5}  {}件",
                w.start.format("%m/%d"),
                format::minutes(w.gap_min),
                format::minutes(w.used_min),
                rate,
                w.done
            )?;
        }
        Ok(())
    }

    fn config_show(&mut self) -> anyhow::Result<()> {
        let mut pairs: Vec<(&str, String)> = SETTING_KEYS
            .iter()
            .filter_map(|k| Some((*k, setting_value(&self.settings, k)?)))
            .collect();
        pairs.push((SECRET_STORE_KEY, self.store.secret_store_kind()?));
        if self.json {
            let map: serde_json::Map<String, serde_json::Value> = pairs
                .into_iter()
                .map(|(k, v)| (k.to_owned(), serde_json::Value::String(v)))
                .collect();
            return self.json(&map);
        }
        for (k, v) in pairs {
            writeln!(self.out, "{k} = {v}")?;
        }
        Ok(())
    }

    fn config_set(&mut self, key: &str, value: &str) -> anyhow::Result<()> {
        let resolved;
        let value = if key == "default_calendar" {
            resolved = self.resolve_calendar(value)?.to_string();
            resolved.as_str()
        } else {
            value
        };
        if key == SECRET_STORE_KEY {
            if !matches!(value, "keyring" | "file") {
                bail!("secret_store は keyring か file を指定してください");
            }
            self.store.set_local_value(SECRET_STORE_KEY, value)?;
            return self.config_show();
        }
        self.settings = self.store.set_setting(key, value).map_err(|e| match e {
            StoreError::InvalidSetting { key, value } => anyhow::anyhow!(
                "設定できません: {key} = {value}（キー：{}, {SECRET_STORE_KEY}）",
                SETTING_KEYS.join(", ")
            ),
            other => other.into(),
        })?;
        self.config_show()
    }
}

pub(crate) fn not_found_ja(e: StoreError) -> anyhow::Error {
    match e {
        StoreError::NotFound { query, .. } => {
            anyhow::anyhow!("「{query}」に一致するものがありません")
        }
        StoreError::Ambiguous { query, .. } => {
            anyhow::anyhow!(
                "「{query}」に一致するものが複数あります。もっと長いIDを指定してください"
            )
        }
        other => other.into(),
    }
}

impl From<Gap> for GapView {
    fn from(g: Gap) -> Self {
        Self {
            start: g.start,
            end: g.end,
            minutes: g.minutes(),
        }
    }
}
