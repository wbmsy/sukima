//! sukima desktop app: Tauri commands that call the sukima crates. The
//! frontend only displays what these return and sends user input back.
// Tauri hands command arguments over by value (`State`, `AppHandle`).
#![allow(clippy::needless_pass_by_value)]

#[cfg(target_os = "android")]
mod android;
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
mod colors;
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
mod deeplink;
mod devsync;
mod error;
mod events;
mod month;
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
mod notify;
mod review;
mod settings;
mod tasks;
mod theme;
mod timetable;
mod view;
mod week;
// Only Android has the widget and links; other builds keep them for the tests.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
mod widget;

/// A store that knows the main Google calendar `me` (events need one).
#[cfg(test)]
pub(crate) fn test_store() -> sukima_store::Store {
    let mut store = sukima_store::Store::open_in_memory().expect("store");
    store
        .replace_google_calendars(&[sukima_store::GoogleCalendar {
            id: "me".into(),
            name: "me".into(),
            access_role: "owner".into(),
            primary: true,
            color: String::new(),
            visible: true,
        }])
        .expect("calendars");
    store
}

use std::path::PathBuf;
use std::sync::Mutex;

use chrono::{DateTime, NaiveDate, Utc};
use sukima_core::{Energy, Uuid};
use sukima_store::{Store, TaskFavorite};
use tauri::{Manager, State};

pub use error::AppError;
use month::MonthView;
use settings::{SettingsView, Syncer};
use tasks::{SuggestView, TaskInput, TaskItem};
use view::TodayView;

/// The open database, shared by all commands.
/// Sent to the page with a `YYYY-MM-DD` when a link asks for a day.
#[cfg(target_os = "android")]
const OPEN_DAY_EVENT: &str = "open-day";

/// Sent to the page when a link asks for a task (see `deeplink::TaskLink`).
#[cfg(target_os = "android")]
const OPEN_TASK_EVENT: &str = "open-task";

#[derive(Debug)]
pub struct AppState {
    store: Mutex<Store>,
    db_path: PathBuf,
    syncer: Syncer,
    /// When the process started, to measure startup time.
    started: std::time::Instant,
    /// Milliseconds from process start to setup and to the window existing.
    setup_start_ms: u128,
    window_ms: u128,
}

type CmdResult<T> = Result<T, AppError>;

impl AppState {
    fn store(&self) -> CmdResult<std::sync::MutexGuard<'_, Store>> {
        self.store.lock().map_err(|_| {
            AppError::new("データベースの状態が壊れました。アプリを再起動してください")
        })
    }

    fn settings(&self) -> CmdResult<SettingsView> {
        settings::view(&*self.store()?, &self.db_path, self.syncer.status())
    }
}

/// The timeline of a day (today when `date` is omitted).
#[tauri::command]
fn today(state: State<'_, AppState>, date: Option<NaiveDate>) -> CmdResult<TodayView> {
    let store = state.store()?;
    view::today(&store, date, Utc::now())
}

#[tauri::command]
fn tasks(state: State<'_, AppState>) -> CmdResult<Vec<TaskItem>> {
    tasks::list(&*state.store()?, Utc::now())
}

/// Tasks whose title or notes have every word of `query`.
#[tauri::command]
fn task_search(state: State<'_, AppState>, query: String) -> CmdResult<Vec<TaskItem>> {
    tasks::search(&*state.store()?, &query, Utc::now())
}

#[tauri::command]
fn task_add(state: State<'_, AppState>, input: TaskInput) -> CmdResult<TaskItem> {
    let item = tasks::add(&mut *state.store()?, input, Utc::now())?;
    state.syncer.soon();
    Ok(item)
}

/// The notification switches of this device.
#[tauri::command]
fn notify_settings(state: State<'_, AppState>) -> CmdResult<notify::NotifySettings> {
    notify::settings(&*state.store()?)
}

/// Turns notifications on or off. Turning one on asks for the permission
/// (Android 13 and later); refused, they stay off. Async: the question
/// must not block the main thread.
#[tauri::command]
async fn notify_set(
    state: State<'_, AppState>,
    gaps: bool,
    tasks: bool,
) -> CmdResult<notify::NotifySettings> {
    #[cfg(target_os = "android")]
    if (gaps || tasks) && !android::notifications_allowed(true)? {
        return Err(AppError::new(
            "通知が許可されていません。端末の設定 → アプリ → sukima → 通知 で許可してから、もう一度オンにしてください",
        ));
    }
    let store = &mut *state.store()?;
    let view = notify::set(store, gaps, tasks)?;
    #[cfg(target_os = "android")]
    android::refresh_notices(store);
    Ok(view)
}

/// The color themes and the one chosen on this device.
#[tauri::command]
fn theme(state: State<'_, AppState>) -> CmdResult<theme::ThemeView> {
    theme::view(&*state.store()?)
}

#[tauri::command]
fn set_theme(state: State<'_, AppState>, id: String) -> CmdResult<theme::ThemeView> {
    theme::set(&mut *state.store()?, &id)
}

/// The task favorites ("よく使う") of this device.
#[tauri::command]
fn task_favorites(state: State<'_, AppState>) -> CmdResult<Vec<TaskFavorite>> {
    Ok(state.store()?.task_favorites()?)
}

#[tauri::command]
fn task_favorite_add(
    state: State<'_, AppState>,
    favorite: TaskFavorite,
) -> CmdResult<Vec<TaskFavorite>> {
    Ok(state.store()?.add_task_favorite(&favorite)?)
}

#[tauri::command]
fn task_favorite_remove(state: State<'_, AppState>, title: String) -> CmdResult<Vec<TaskFavorite>> {
    Ok(state.store()?.remove_task_favorite(&title)?)
}

#[tauri::command]
fn task_update(state: State<'_, AppState>, id: Uuid, input: TaskInput) -> CmdResult<TaskItem> {
    let item = tasks::update(&mut *state.store()?, id, input, Utc::now())?;
    state.syncer.soon();
    Ok(item)
}

#[tauri::command]
fn task_done(state: State<'_, AppState>, id: Uuid, done: bool) -> CmdResult<TaskItem> {
    let item = tasks::set_done(&mut *state.store()?, id, done, Utc::now())?;
    state.syncer.soon();
    Ok(item)
}

#[tauri::command]
fn task_unschedule(state: State<'_, AppState>, id: Uuid) -> CmdResult<TaskItem> {
    let item = tasks::unschedule(&mut *state.store()?, id, Utc::now())?;
    state.syncer.soon();
    Ok(item)
}

/// Sets or moves a task's time (from the task sheet).
#[tauri::command]
fn task_schedule(
    state: State<'_, AppState>,
    id: Uuid,
    date: NaiveDate,
    start: String,
    end: String,
) -> CmdResult<TaskItem> {
    let item = tasks::reschedule(&mut *state.store()?, id, date, &start, &end, Utc::now())?;
    state.syncer.soon();
    Ok(item)
}

#[tauri::command]
fn task_remove(state: State<'_, AppState>, id: Uuid) -> CmdResult<()> {
    tasks::remove(&mut *state.store()?, id, Utc::now())?;
    state.syncer.soon();
    Ok(())
}

/// Brings back a task deleted a moment ago (元に戻す).
#[tauri::command]
fn task_restore(state: State<'_, AppState>, id: Uuid) -> CmdResult<()> {
    state.store()?.restore_task(id, Utc::now())?;
    state.syncer.soon();
    Ok(())
}

/// Brings back an event deleted a moment ago (元に戻す).
#[tauri::command]
fn event_restore(state: State<'_, AppState>, id: Uuid) -> CmdResult<()> {
    state.store()?.restore_event(id, Utc::now())?;
    state.syncer.soon();
    Ok(())
}

/// The event form: an existing event (`id`), or a new one on `date`.
#[tauri::command]
fn event_form(
    state: State<'_, AppState>,
    id: Option<String>,
    date: NaiveDate,
) -> CmdResult<events::EventForm> {
    let store = state.store()?;
    match id {
        Some(id) => events::form(&store, &id),
        None => events::new_form(&store, date, Utc::now()),
    }
}

/// Saves the event form; returns the event's date.
#[tauri::command]
fn event_save(state: State<'_, AppState>, input: events::EventInput) -> CmdResult<NaiveDate> {
    let date = events::save(&mut *state.store()?, input, Utc::now())?;
    state.syncer.soon();
    Ok(date)
}

/// The student page: adds a timetable as sukima events; with `dry_run`,
/// only says how many there would be.
#[tauri::command]
fn timetable_add(
    state: State<'_, AppState>,
    input: timetable::TimetableInput,
    dry_run: bool,
) -> CmdResult<usize> {
    let n = timetable::add(&mut *state.store()?, input, Utc::now(), dry_run)?;
    if !dry_run {
        state.syncer.soon();
    }
    Ok(n)
}

#[tauri::command]
fn event_remove(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    events::remove(&mut *state.store()?, &id, Utc::now())?;
    state.syncer.soon();
    Ok(())
}

/// Suggestions for a gap of the today screen.
#[tauri::command]
fn suggest(
    state: State<'_, AppState>,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    location: Option<String>,
    energy: Option<Energy>,
) -> CmdResult<SuggestView> {
    tasks::suggest(
        &*state.store()?,
        start,
        end,
        location.as_deref(),
        energy,
        Utc::now(),
    )
}

/// "Done" for a suggested task: done, in this gap.
#[tauri::command]
fn task_done_in_gap(
    state: State<'_, AppState>,
    id: Uuid,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> CmdResult<()> {
    tasks::done_in_gap(&mut *state.store()?, id, start, end, Utc::now())?;
    state.syncer.soon();
    Ok(())
}

/// Blocks time in a gap for a suggested task.
#[tauri::command]
fn task_start(
    state: State<'_, AppState>,
    id: Uuid,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    at: Option<String>,
) -> CmdResult<()> {
    tasks::start(
        &mut *state.store()?,
        id,
        start,
        end,
        at.as_deref(),
        Utc::now(),
    )?;
    state.syncer.soon();
    Ok(())
}

/// The week holding `date` (this week when omitted).
#[tauri::command]
fn week(state: State<'_, AppState>, date: Option<NaiveDate>) -> CmdResult<week::WeekView> {
    week::week(&*state.store()?, date, Utc::now())
}

/// A month grid (the current month when omitted).
#[tauri::command]
fn month(
    state: State<'_, AppState>,
    year: Option<i32>,
    month: Option<u32>,
) -> CmdResult<MonthView> {
    month::month(&*state.store()?, year, month, Utc::now())
}

#[tauri::command]
fn review(state: State<'_, AppState>) -> CmdResult<review::ReviewView> {
    review::review(&*state.store()?, Utc::now())
}

#[tauri::command]
fn settings(state: State<'_, AppState>) -> CmdResult<SettingsView> {
    state.settings()
}

#[tauri::command]
fn set_setting(state: State<'_, AppState>, key: String, value: String) -> CmdResult<SettingsView> {
    settings::set(&mut *state.store()?, &key, &value)?;
    state.settings()
}

/// The time zones the settings screen offers.
#[tauri::command]
fn time_zones() -> Vec<&'static str> {
    sukima_core::time_zone_names()
}

#[tauri::command]
fn set_calendar_visible(
    state: State<'_, AppState>,
    id: String,
    visible: bool,
) -> CmdResult<SettingsView> {
    state.store()?.set_google_calendar_visible(&id, visible)?;
    if visible {
        // Fetch the calendar's events soon.
        state.syncer.soon();
    }
    state.settings()
}

/// Saves the OAuth client JSON the user picked.
#[tauri::command]
fn google_set_client(state: State<'_, AppState>, json: String) -> CmdResult<SettingsView> {
    settings::save_client(&*state.store()?, &state.db_path, &json)?;
    state.settings()
}

/// Logs in through Google Play services (Android): Google shows its consent
/// screen, then syncs.
#[cfg(target_os = "android")]
#[tauri::command]
async fn google_login(state: State<'_, AppState>) -> CmdResult<SettingsView> {
    tauri::async_runtime::spawn_blocking(|| android::google_token(true))
        .await
        .map_err(|e| AppError::new(format!("ログインが中断されました（{e}）")))??;
    state.store()?.record_google_login(Utc::now(), None)?;
    state.syncer.now();
    state.settings()
}

/// Logs in through the browser (waits up to 5 minutes), then syncs.
#[cfg(not(target_os = "android"))]
#[tauri::command]
async fn google_login(state: State<'_, AppState>) -> CmdResult<SettingsView> {
    let start = settings::login_start(&*state.store()?, &state.db_path)?;
    let now = Utc::now();
    let expires_at =
        tauri::async_runtime::spawn_blocking(move || settings::login_wait(&start, now))
            .await
            .map_err(|e| AppError::new(format!("ログインが中断されました（{e}）")))??;
    state.store()?.record_google_login(now, expires_at)?;
    state.syncer.now();
    state.settings()
}

/// The day a `sukima://day/…` link opened the app with, if it did.
#[cfg(target_os = "android")]
#[tauri::command]
async fn opened_day(app: tauri::AppHandle) -> CmdResult<Option<NaiveDate>> {
    use tauri_plugin_deep_link::DeepLinkExt;
    let urls = app
        .deep_link()
        .get_current()
        .map_err(|e| AppError::new(e.to_string()))?;
    Ok(urls
        .unwrap_or_default()
        .iter()
        .find_map(|u| deeplink::day_from_url(u.as_str())))
}

/// Links only open the app on Android.
#[cfg(not(target_os = "android"))]
#[tauri::command]
fn opened_day() -> Option<NaiveDate> {
    None
}

/// The task a `sukima://task/…` link (the task widget) opened the app with.
#[cfg(target_os = "android")]
#[tauri::command]
async fn opened_task(app: tauri::AppHandle) -> CmdResult<Option<deeplink::TaskLink>> {
    use tauri_plugin_deep_link::DeepLinkExt;
    let urls = app
        .deep_link()
        .get_current()
        .map_err(|e| AppError::new(e.to_string()))?;
    Ok(urls
        .unwrap_or_default()
        .iter()
        .find_map(|u| deeplink::task_from_url(u.as_str())))
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
fn opened_task() -> Option<deeplink::TaskLink> {
    None
}

/// Async so it runs off the main thread: on Android the secrets and Google
/// go through a plugin that needs the main thread to answer.
#[tauri::command]
async fn google_logout(state: State<'_, AppState>) -> CmdResult<SettingsView> {
    settings::logout(&mut *state.store()?, &state.db_path)?;
    state.settings()
}

/// Checks a sync server and token: is the passphrase being chosen (new
/// server) or entered?
#[tauri::command]
async fn devsync_check(url: String, token: String) -> CmdResult<devsync::ServerCheck> {
    tauri::async_runtime::spawn_blocking(move || devsync::check(&url, &token))
        .await
        .map_err(|e| AppError::new(format!("確認が中断されました（{e}）")))?
}

/// Connects this device to a sync server, then syncs.
#[tauri::command]
async fn devsync_connect(
    state: State<'_, AppState>,
    url: String,
    token: String,
    passphrase: String,
) -> CmdResult<SettingsView> {
    let (url, key, token) = tauri::async_runtime::spawn_blocking(move || {
        devsync::connect(&url, &token, &passphrase).map(|(url, key)| (url, key, token))
    })
    .await
    .map_err(|e| AppError::new(format!("接続が中断されました（{e}）")))??;
    devsync::save(&mut *state.store()?, &state.db_path, &url, &token, &key)?;
    state.syncer.now();
    state.settings()
}

/// Async for the same reason as `google_logout`.
#[tauri::command]
async fn devsync_off(state: State<'_, AppState>) -> CmdResult<SettingsView> {
    devsync::off(&mut *state.store()?, &state.db_path)?;
    state.settings()
}

/// A typed time in "HH:MM" ("930" → "09:30"), or `None` if it is no time.
#[tauri::command]
fn format_hm(text: String) -> Option<String> {
    sukima_core::parse_hm(&text).map(|t| t.format("%H:%M").to_string())
}

#[tauri::command]
fn sync_now(state: State<'_, AppState>) {
    state.syncer.now();
}

/// Applies the tasks checked off on the task widget (when the app comes to
/// the front). `true` when any changed: the page reloads, the widget redraws
/// and the change goes out with the next sync. Async: the plugin call must
/// not block the main thread.
#[cfg(target_os = "android")]
#[tauri::command]
async fn widget_checks(state: State<'_, AppState>) -> CmdResult<bool> {
    let changed = {
        let mut store = state.store()?;
        let n = android::take_widget_checked(&mut store);
        if n > 0 {
            android::refresh_widget(&store);
        }
        n > 0
    };
    if changed {
        state.syncer.soon();
    }
    Ok(changed)
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
fn widget_checks() -> bool {
    false
}

/// Called by the frontend once the first screen is painted. With
/// `SUKIMA_STARTUP_PROBE=1` it prints the startup time and quits (with a file
/// path instead of `1`, it appends the line there: Windows GUI apps have no
/// console). For measuring the 500 ms target.
#[tauri::command]
fn startup_done(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    marks: std::collections::BTreeMap<String, f64>,
) {
    // The screen is up: now the first sync may use the network.
    state.syncer.now();
    let Some(target) = std::env::var_os("SUKIMA_STARTUP_PROBE") else {
        return;
    };
    let page = |k: &str| marks.get(k).copied().unwrap_or_default();
    let line = format!(
        "startup_ms={} (setup at {} ms, window at {} ms; page: script {} ms, painted {} ms after navigation)\n",
        state.started.elapsed().as_millis(),
        state.setup_start_ms,
        state.window_ms,
        page("script_start"),
        page("painted"),
    );
    if target == "1" {
        #[allow(clippy::print_stdout)]
        {
            print!("{line}");
        }
    } else {
        use std::io::Write as _;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(target)
        {
            let _ = f.write_all(line.as_bytes());
        }
    }
    app.exit(0);
}

/// Opens the database: `SUKIMA_DB`, else the OS data folder (desktop) or the
/// app's private storage (Android).
fn open_store(app: &tauri::App) -> Result<(Store, PathBuf), AppError> {
    let path = std::env::var_os("SUKIMA_DB")
        .map(std::path::PathBuf::from)
        .or_else(|| default_db_path(app))
        .ok_or_else(|| AppError::new("データフォルダの場所が分かりません"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| AppError::new(format!("フォルダを作れません（{e}）")))?;
    }
    Ok((Store::open(&path)?, path))
}

#[cfg(desktop)]
fn default_db_path(_app: &tauri::App) -> Option<PathBuf> {
    sukima_store::default_db_path()
}

#[cfg(mobile)]
fn default_db_path(app: &tauri::App) -> Option<PathBuf> {
    app.path().app_data_dir().ok().map(|d| d.join("sukima.db"))
}

/// Starts the app.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
// Long because of the list of commands.
#[allow(clippy::too_many_lines)]
pub fn run() {
    let started = std::time::Instant::now();
    let builder = tauri::Builder::default();
    #[cfg(target_os = "android")]
    let builder = builder
        .plugin(tauri_plugin_sukima_android::init())
        .plugin(tauri_plugin_deep_link::init());
    let result = builder
        .setup(move |app| {
            let setup_start_ms = started.elapsed().as_millis();
            #[cfg(target_os = "android")]
            {
                use tauri::Emitter;
                use tauri_plugin_deep_link::DeepLinkExt;
                android::init(app.handle());
                // A widget tap while the app is open: the page moves to that day.
                let handle = app.handle().clone();
                app.deep_link().on_open_url(move |event| {
                    let urls = event.urls();
                    if let Some(day) = urls.iter().find_map(|u| deeplink::day_from_url(u.as_str()))
                    {
                        let _ = handle.emit(OPEN_DAY_EVENT, day);
                    } else if let Some(task) = urls
                        .iter()
                        .find_map(|u| deeplink::task_from_url(u.as_str()))
                    {
                        let _ = handle.emit(OPEN_TASK_EVENT, task);
                    }
                });
            }
            let (store, db_path) = open_store(app).map_err(|e| e.message)?;
            // Today's screen goes into the page itself, so the first frame needs
            // no round trip to Rust (which waits while the window is set up).
            let first = view::today(&store, None, Utc::now())
                .ok()
                .and_then(|v| serde_json::to_string(&v).ok())
                .unwrap_or_else(|| "null".to_owned());
            let window = app
                .config()
                .app
                .windows
                .iter()
                .find(|w| w.label == "main")
                .ok_or("no main window in tauri.conf.json")?
                .clone();
            tauri::WebviewWindowBuilder::from_config(app.handle(), &window)?
                .initialization_script(format!("window.__SUKIMA_TODAY__ = {first};"))
                .build()?;
            let syncer = Syncer::start(app.handle().clone(), db_path.clone());
            app.manage(AppState {
                store: Mutex::new(store),
                db_path,
                syncer,
                started,
                setup_start_ms,
                window_ms: started.elapsed().as_millis(),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            today,
            tasks,
            task_add,
            task_restore,
            event_restore,
            task_search,
            task_favorites,
            theme,
            notify_settings,
            notify_set,
            set_theme,
            task_favorite_add,
            task_favorite_remove,
            task_update,
            task_done,
            task_remove,
            suggest,
            task_start,
            task_done_in_gap,
            task_unschedule,
            task_schedule,
            event_form,
            event_save,
            event_remove,
            timetable_add,
            month,
            week,
            review,
            settings,
            set_setting,
            time_zones,
            set_calendar_visible,
            google_set_client,
            google_login,
            google_logout,
            devsync_check,
            devsync_connect,
            devsync_off,
            sync_now,
            format_hm,
            widget_checks,
            opened_day,
            opened_task,
            startup_done
        ])
        .run(tauri::generate_context!());
    if let Err(e) = result {
        // No console on Windows; stderr is still the best place on Linux.
        #[allow(clippy::print_stderr)]
        {
            eprintln!("sukima: {e}");
        }
        std::process::exit(1);
    }
}
