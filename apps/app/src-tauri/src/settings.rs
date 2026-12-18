//! Settings, Google login and background sync.
//!
//! Sync (between devices, then with Google) runs on its own thread with its
//! own database connection, so the screens never wait for the network: after
//! the first screen, every 5 minutes, 2 s after a local change, and on request.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::Serialize;
use sukima_calendar::{
    Auth, CalendarError, ClientCredentials, GoogleClient, GoogleSync, SecretStore,
};
use sukima_core::CalendarRef;
use sukima_store::{GoogleCalendar, Store, setting_value};
use tauri::{AppHandle, Emitter};

use crate::AppError;

const SYNC_PERIOD: Duration = Duration::from_secs(5 * 60);
const SYNC_DEBOUNCE: Duration = Duration::from_secs(2);
/// The first sync waits for the first screen (or this long at most), so it
/// never slows down startup.
const FIRST_SYNC_DELAY: Duration = Duration::from_secs(3);
#[cfg(not(target_os = "android"))]
const LOGIN_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// Frontend event sent whenever the sync status changes.
pub const SYNC_EVENT: &str = "sync-status";

impl From<CalendarError> for AppError {
    fn from(e: CalendarError) -> Self {
        Self::new(match e {
            CalendarError::NoKeyring(_) => {
                "OSの資格情報ストアが使えません。WSLなどでは `sukima config set secret_store file` でファイル保存に切り替えてください".to_owned()
            }
            CalendarError::NotLoggedIn => "Googleにログインしていません".to_owned(),
            CalendarError::InvalidGrant => {
                "Googleのログインが切れているか、取り消されています。もう一度ログインしてください".to_owned()
            }
            CalendarError::Timeout => "ブラウザからの応答が5分間ありませんでした".to_owned(),
            CalendarError::Denied(reason) => format!("Googleで許可されませんでした（{reason}）"),
            CalendarError::StateMismatch | CalendarError::MissingCode => {
                "ログインの応答が正しくありませんでした。もう一度ログインしてください".to_owned()
            }
            CalendarError::NoRefreshToken => {
                "Googleがリフレッシュトークンを返しませんでした。もう一度ログインしてください".to_owned()
            }
            CalendarError::ClientFile(detail) => format!(
                "OAuthクライアントのJSONを読めません（{detail}）。種類が「デスクトップアプリ」のものを選んでください"
            ),
            CalendarError::Http(_) => {
                "Googleに接続できませんでした。変更は端末に残っていて、次の同期で送ります".to_owned()
            }
            CalendarError::Api { status: 429, .. } => {
                "Googleの利用上限に達しました。しばらくしてから同期します".to_owned()
            }
            other => format!("Googleとの通信でエラーが起きました：{other}"),
        })
    }
}

/// Where secrets live: the setting on the desktop, the Keystore on Android.
#[cfg_attr(target_os = "android", allow(clippy::unnecessary_wraps))]
pub(crate) fn secret_store(store: &Store, db_path: &Path) -> Result<SecretStore, AppError> {
    #[cfg(target_os = "android")]
    let secrets = {
        let _ = (store, db_path);
        crate::android::secret_store()
    };
    #[cfg(not(target_os = "android"))]
    let secrets = SecretStore::for_setting(&store.secret_store_kind()?, db_path);
    Ok(secrets)
}

fn auth_for(store: &Store, db_path: &Path) -> Result<Auth, AppError> {
    Ok(Auth::new(secret_store(store, db_path)?))
}

/// On Android, Google Play services authorizes the app (no OAuth client JSON,
/// no refresh token): a login is only the record that the user agreed.
const PLAY_SERVICES: bool = cfg!(target_os = "android");

/// A client for Google, or `None` when not logged in.
fn google_client(store: &Store, db_path: &Path) -> Result<Option<GoogleClient>, AppError> {
    #[cfg(target_os = "android")]
    {
        let _ = db_path;
        if store.google_login_info()?.login_at.is_none() {
            return Ok(None);
        }
        Ok(Some(GoogleClient::new(crate::android::google_token(
            false,
        )?)))
    }
    #[cfg(not(target_os = "android"))]
    {
        let auth = auth_for(store, db_path)?;
        if auth.refresh_token()?.is_none() {
            return Ok(None);
        }
        Ok(Some(auth.google()?))
    }
}

/// Replaces the cached calendar list with Google's (visibility is kept).
fn refresh_calendars(store: &mut Store, google: &GoogleClient) -> Result<(), AppError> {
    let rows: Vec<GoogleCalendar> = google
        .calendar_list()?
        .iter()
        .map(|c| GoogleCalendar {
            id: c.id.clone(),
            name: c.name().to_owned(),
            access_role: c.access_role.clone(),
            primary: c.primary,
            color: c.background_color.clone().unwrap_or_default(),
            visible: true,
        })
        .collect();
    store.replace_google_calendars(&rows)?;
    Ok(())
}

/// The result of the last sync, for the settings screen and the banner.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SyncStatus {
    pub running: bool,
    /// Short summary of the last successful sync.
    pub summary: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trigger {
    Now,
    /// After a local change: wait for more changes first.
    Soon,
}

/// Handle to the background sync thread.
#[derive(Debug)]
pub struct Syncer {
    tx: mpsc::Sender<Trigger>,
    status: Arc<Mutex<SyncStatus>>,
    /// The widgets' redraw after a local change (Android), apart from the
    /// sync so it does not wait for the network.
    #[cfg(target_os = "android")]
    widget: mpsc::Sender<()>,
}

impl Syncer {
    pub fn start(app: AppHandle, db_path: PathBuf) -> Self {
        #[cfg(target_os = "android")]
        let widget = crate::android::widget_refresher(db_path.clone());
        let (tx, rx) = mpsc::channel();
        let status = Arc::new(Mutex::new(SyncStatus::default()));
        let shared = Arc::clone(&status);
        std::thread::spawn(move || {
            let mut wait = FIRST_SYNC_DELAY;
            loop {
                let trigger = {
                    let t = match rx.recv_timeout(wait) {
                        Ok(t) => t,
                        Err(RecvTimeoutError::Timeout) => Trigger::Now,
                        Err(RecvTimeoutError::Disconnected) => break,
                    };
                    wait = SYNC_PERIOD;
                    t
                };
                if trigger == Trigger::Soon {
                    while rx.recv_timeout(SYNC_DEBOUNCE).is_ok() {}
                }
                while rx.try_recv().is_ok() {}
                run_sync(&app, &db_path, &shared);
            }
        });
        Self {
            tx,
            status,
            #[cfg(target_os = "android")]
            widget,
        }
    }

    pub fn now(&self) {
        let _ = self.tx.send(Trigger::Now);
    }

    pub fn soon(&self) {
        #[cfg(target_os = "android")]
        let _ = self.widget.send(());
        let _ = self.tx.send(Trigger::Soon);
    }

    pub fn status(&self) -> SyncStatus {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

fn set_status(app: &AppHandle, shared: &Mutex<SyncStatus>, f: impl FnOnce(&mut SyncStatus)) {
    if let Ok(mut s) = shared.lock() {
        f(&mut s);
        let _ = app.emit(SYNC_EVENT, s.clone());
    }
}

fn run_sync(app: &AppHandle, db_path: &Path, shared: &Mutex<SyncStatus>) {
    set_status(app, shared, |s| s.running = true);
    let result = sync_once(db_path);
    set_status(app, shared, |s| {
        s.running = false;
        match result {
            Ok(Some(summary)) => {
                s.summary = Some(summary);
                s.error = None;
            }
            Ok(None) => {}
            Err(e) => s.error = Some(e.message),
        }
    });
}

/// One sync with the other devices and with Google. `Ok(None)` when neither
/// is set up. A failure of one does not stop the other.
fn sync_once(db_path: &Path) -> Result<Option<String>, AppError> {
    let mut store = Store::open(db_path)?;
    #[cfg(target_os = "android")]
    crate::android::take_widget_checked(&mut store);
    let mut parts = Vec::new();
    let mut errors = Vec::new();
    match crate::devsync::run(&mut store, db_path) {
        Ok(Some(s)) => parts.push(format!("端末間：送信 {}件・反映 {}件", s.sent, s.applied)),
        Ok(None) => {}
        Err(e) => errors.push(e.message),
    }
    match google_once(&mut store, db_path) {
        Ok(Some(s)) => parts.push(format!("Google：{s}")),
        Ok(None) => {}
        Err(e) => errors.push(e.message),
    }
    // The widget redraws after every sync, and so soon after local changes too
    // (they trigger one), whether or not any sync is set up.
    #[cfg(target_os = "android")]
    crate::android::refresh_widget(&store);
    if !errors.is_empty() {
        return Err(AppError::new(errors.join(" ／ ")));
    }
    Ok((!parts.is_empty()).then(|| parts.join(" ／ ")))
}

/// One Google sync. `Ok(None)` when not logged in.
fn google_once(store: &mut Store, db_path: &Path) -> Result<Option<String>, AppError> {
    let Some(google) = google_client(store, db_path)? else {
        return Ok(None);
    };
    refresh_calendars(store, &google)?;
    let tz = store.settings()?.tz;
    let report = GoogleSync::new(&google, store, tz, Utc::now()).run()?;
    store.record_google_sync(Utc::now())?;
    let retry = if report.failures.is_empty() {
        String::new()
    } else {
        format!("（{}件は次の同期で再試行）", report.failures.len())
    };
    let summary = format!(
        "送信 {}件・取得 {}件・削除 {}件{retry}",
        report.pushed, report.pulled, report.removed
    );
    Ok(Some(summary))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CalendarRow {
    pub id: String,
    /// `google:<id>`, the value for `default_calendar`.
    pub value: String,
    pub name: String,
    pub color: String,
    pub visible: bool,
    pub writable: bool,
    pub primary: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GoogleView {
    /// The OAuth client (from Google Cloud) is saved.
    pub has_client: bool,
    /// Logged in through Google Play services (Android): no client JSON.
    pub play_services: bool,
    pub logged_in: bool,
    pub secret_store: String,
    pub login_at: Option<String>,
    pub last_sync: Option<String>,
    pub pending: i64,
    pub sync: SyncStatus,
    /// Why the login state could not be read (e.g. no credential store).
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SettingsView {
    pub activity_start: String,
    pub activity_end: String,
    pub buffer_min: u32,
    pub min_gap_min: u32,
    pub ignore_all_day: bool,
    pub tz: String,
    pub default_calendar: String,
    pub calendars: Vec<CalendarRow>,
    pub google: GoogleView,
    /// Sync between devices.
    pub devsync: crate::devsync::DevSyncView,
}

fn local_text(t: Option<DateTime<Utc>>, tz: sukima_core::Tz) -> Option<String> {
    t.map(|t| t.with_timezone(&tz).format("%-m月%-d日 %H:%M").to_string())
}

pub fn view(store: &Store, db_path: &Path, sync: SyncStatus) -> Result<SettingsView, AppError> {
    let s = store.settings()?;
    let info = store.google_login_info()?;
    let (has_client, logged_in, error) = if PLAY_SERVICES {
        (true, info.login_at.is_some(), None)
    } else {
        match auth_for(store, db_path)
            .and_then(|auth| Ok((auth.client()?.is_some(), auth.refresh_token()?.is_some())))
        {
            Ok((c, l)) => (c, l, None),
            Err(e) => (false, false, Some(e.message)),
        }
    };
    let calendars = store
        .google_calendars()?
        .into_iter()
        .map(|c| CalendarRow {
            value: CalendarRef::Google(c.id.clone()).to_string(),
            writable: c.writable(),
            id: c.id,
            name: c.name,
            color: c.color,
            visible: c.visible,
            primary: c.primary,
        })
        .collect();
    Ok(SettingsView {
        activity_start: s.activity_start.format("%H:%M").to_string(),
        activity_end: s.activity_end.format("%H:%M").to_string(),
        buffer_min: s.buffer_min,
        min_gap_min: s.min_gap_min,
        ignore_all_day: s.ignore_all_day,
        tz: s.tz.name().to_owned(),
        default_calendar: setting_value(&s, "default_calendar").unwrap_or_default(),
        calendars,
        google: GoogleView {
            has_client,
            play_services: PLAY_SERVICES,
            logged_in,
            secret_store: store.secret_store_kind()?,
            login_at: local_text(info.login_at, s.tz),
            last_sync: local_text(info.last_sync, s.tz),
            pending: store.pending_google_changes()?,
            sync,
            error,
        },
        devsync: crate::devsync::view(store, s.tz)?,
    })
}

/// Changes one setting. `default_calendar` must be `google` (the main
/// calendar), sukima or a writable Google calendar.
pub fn set(store: &mut Store, key: &str, value: &str) -> Result<(), AppError> {
    if key == "default_calendar" && value != "google" && value != "sukima" {
        let ok = store
            .google_calendars()?
            .iter()
            .any(|c| c.writable() && CalendarRef::Google(c.id.clone()).to_string() == value);
        if !ok {
            return Err(AppError::new("書き込めるカレンダーを選んでください"));
        }
    }
    store.set_setting(key, value).map_err(|e| match e {
        sukima_store::StoreError::InvalidSetting { .. } => {
            AppError::new(format!("設定できない値です：{value}"))
        }
        other => other.into(),
    })?;
    Ok(())
}

/// Saves the OAuth client from the JSON downloaded from Google Cloud.
pub fn save_client(store: &Store, db_path: &Path, json: &str) -> Result<(), AppError> {
    let client = ClientCredentials::from_google_json(json)?;
    auth_for(store, db_path)?.save_client(&client)?;
    Ok(())
}

/// What the blocking part of a login needs (taken before leaving the lock).
#[cfg(not(target_os = "android"))]
#[derive(Debug, Clone)]
pub struct LoginStart {
    auth: Auth,
    client: ClientCredentials,
}

#[cfg(not(target_os = "android"))]
pub fn login_start(store: &Store, db_path: &Path) -> Result<LoginStart, AppError> {
    let auth = auth_for(store, db_path)?;
    let client = auth.client()?.ok_or_else(|| {
        AppError::new("先にGoogle CloudのOAuthクライアントのJSONを読み込んでください")
    })?;
    Ok(LoginStart { auth, client })
}

/// Opens the browser and waits for the login (blocking, up to 5 minutes).
/// Returns when the refresh token expires, if it does.
#[cfg(not(target_os = "android"))]
pub fn login_wait(
    start: &LoginStart,
    now: DateTime<Utc>,
) -> Result<Option<DateTime<Utc>>, AppError> {
    let outcome = start.auth.login_in_browser(
        &start.client,
        |url| {
            let _ = opener::open_browser(url);
        },
        LOGIN_TIMEOUT,
    )?;
    if !outcome.missing_scopes.is_empty() {
        return Err(AppError::new(
            "予定の読み書きに必要な権限が許可されませんでした。もう一度ログインして、すべての項目を許可してください",
        ));
    }
    Ok(outcome
        .refresh_expires_in
        .map(|secs| now + chrono::TimeDelta::seconds(i64::try_from(secs).unwrap_or(i64::MAX / 2))))
}

pub fn logout(store: &mut Store, db_path: &Path) -> Result<(), AppError> {
    #[cfg(target_os = "android")]
    {
        let _ = db_path;
        // Revoking any access token revokes the app's whole grant. Without a
        // token (already revoked, offline) forgetting the login is enough.
        if let Ok(token) = crate::android::google_token(false) {
            let _ = sukima_calendar::oauth::revoke(&sukima_calendar::Endpoints::default(), &token);
        }
    }
    #[cfg(not(target_os = "android"))]
    auth_for(store, db_path)?.logout()?;
    store.record_google_logout()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn calendar(id: &str, role: &str) -> GoogleCalendar {
        GoogleCalendar {
            id: id.into(),
            name: id.into(),
            access_role: role.into(),
            primary: false,
            color: String::new(),
            visible: true,
        }
    }

    #[test]
    fn default_calendar_must_be_writable() {
        let mut store = Store::open_in_memory().unwrap();
        store
            .replace_google_calendars(&[calendar("me", "owner"), calendar("holidays", "reader")])
            .unwrap();
        set(&mut store, "default_calendar", "google:me").unwrap();
        assert!(set(&mut store, "default_calendar", "google:holidays").is_err());
        assert!(set(&mut store, "default_calendar", "google:unknown").is_err());
        set(&mut store, "default_calendar", "sukima").unwrap();
        assert_eq!(
            store.settings().unwrap().default_calendar,
            Some(CalendarRef::Sukima)
        );
        set(&mut store, "default_calendar", "google").unwrap();

        let err = set(&mut store, "buffer_min", "abc").unwrap_err();
        assert!(err.message.contains("abc"), "{err}");
        set(&mut store, "activity_start", "08:30").unwrap();
    }

    #[test]
    fn view_shows_settings_and_login_state() {
        let dir = std::env::temp_dir().join(format!("sukima-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("sukima.db");
        let mut store = Store::open(&db).unwrap();
        // Secrets in a file next to the database, so the test needs no keyring.
        store
            .set_local_value(sukima_store::local_keys::SECRET_STORE, "file")
            .unwrap();
        store
            .replace_google_calendars(&[calendar("me", "owner")])
            .unwrap();
        set(&mut store, "activity_end", "22:00").unwrap();

        let v = view(&store, &db, SyncStatus::default()).unwrap();
        assert_eq!(v.activity_end, "22:00");
        assert_eq!(v.default_calendar, "google");
        assert_eq!(v.calendars[0].value, "google:me");
        assert!(v.calendars[0].writable);
        assert!(!v.google.has_client && !v.google.logged_in);
        assert_eq!(v.google.secret_store, "file");
        assert_eq!(v.google.error, None);

        assert!(save_client(&store, &db, "not json").is_err());
        save_client(
            &store,
            &db,
            r#"{"installed":{"client_id":"id.apps.googleusercontent.com","client_secret":"s"}}"#,
        )
        .unwrap();
        assert!(
            view(&store, &db, SyncStatus::default())
                .unwrap()
                .google
                .has_client
        );
        // Windows cannot delete files that are still open.
        drop(store);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
