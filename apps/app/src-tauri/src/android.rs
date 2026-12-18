//! The Android side of the app, through the sukima-android plugin. Every
//! function is called from Rust (often the background syncer), never from
//! the frontend directly.

use std::sync::{Arc, OnceLock};

use chrono::Utc;
use sukima_calendar::oauth::SCOPES;
use sukima_calendar::{SecretBackend, SecretStore};
use sukima_store::Store;
use tauri::AppHandle;
use tauri_plugin_sukima_android::SukimaAndroidExt;

use crate::AppError;

static APP: OnceLock<AppHandle> = OnceLock::new();

/// Called once in setup, before anything below.
pub fn init(app: &AppHandle) {
    let _ = APP.set(app.clone());
}

fn app() -> Result<&'static AppHandle, AppError> {
    APP.get()
        .ok_or_else(|| AppError::new("アプリの準備ができていません"))
}

/// Secrets kept by the plugin, encrypted with a key in the Android Keystore.
#[derive(Debug)]
struct KeystoreSecrets;

impl SecretBackend for KeystoreSecrets {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        let app = app().map_err(|e| e.message)?;
        app.sukima_android()
            .secret_get(key)
            .map_err(|e| e.to_string())
    }
    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        let app = app().map_err(|e| e.message)?;
        app.sukima_android()
            .secret_set(key, value)
            .map_err(|e| e.to_string())
    }
    fn delete(&self, key: &str) -> Result<(), String> {
        let app = app().map_err(|e| e.message)?;
        app.sukima_android()
            .secret_delete(key)
            .map_err(|e| e.to_string())
    }
}

pub fn secret_store() -> SecretStore {
    SecretStore::Custom(Arc::new(KeystoreSecrets))
}

/// A Google access token from Google Play services. With `interactive`,
/// Google's consent screen is shown if needed (blocks until answered).
pub fn google_token(interactive: bool) -> Result<String, AppError> {
    app()?
        .sukima_android()
        .google_token(SCOPES, interactive)
        .map_err(|e| {
            AppError::new(format!(
                "Googleの認可を得られませんでした（{e}）。設定からもう一度ログインしてください"
            ))
        })
}

/// Applies the tasks checked off on the task widget; returns how many
/// changed. Failures are logged and dropped.
pub fn take_widget_checked(store: &mut Store) -> usize {
    let result = app().and_then(|app| {
        app.sukima_android()
            .widget_take_checked()
            .map_err(|e| AppError::new(e.to_string()))
    });
    match result {
        Ok(items) => {
            let checked: Vec<_> = items
                .iter()
                .filter_map(|c| {
                    Some((
                        sukima_core::Uuid::parse_str(&c.id).ok()?,
                        chrono::DateTime::from_timestamp_millis(c.at)?,
                    ))
                })
                .collect();
            crate::widget::apply_done(store, &checked)
        }
        Err(e) => {
            #[allow(clippy::print_stderr)]
            {
                eprintln!("widget: {}", e.message);
            }
            0
        }
    }
}

/// Local changes come close together (a sheet saves, then reloads): wait
/// this long for more before redrawing the widgets once.
const WIDGET_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(300);

/// A thread that redraws the widgets soon after each message (a local
/// change), with its own database connection.
pub fn widget_refresher(db_path: std::path::PathBuf) -> std::sync::mpsc::Sender<()> {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        while rx.recv().is_ok() {
            while rx.recv_timeout(WIDGET_DEBOUNCE).is_ok() {}
            match Store::open(&db_path) {
                Ok(store) => refresh_widget(&store),
                Err(e) => {
                    #[allow(clippy::print_stderr)]
                    {
                        eprintln!("widget: {e}");
                    }
                }
            }
        }
    });
    tx
}

/// Sets the notifications again from the data (after every change and
/// sync, with the widget). Failures are logged and dropped.
pub fn refresh_notices(store: &Store) {
    let result = crate::notify::upcoming(store, Utc::now())
        .and_then(|n| serde_json::to_string(&n).map_err(|e| AppError::new(e.to_string())))
        .and_then(|json| {
            app()?
                .sukima_android()
                .notices_schedule(&json)
                .map_err(|e| AppError::new(e.to_string()))
        });
    if let Err(e) = result {
        #[allow(clippy::print_stderr)]
        {
            eprintln!("notices: {}", e.message);
        }
    }
}

/// Whether notifications may be shown; with `ask`, asks the user first.
/// Blocks until answered: never call it on the main thread.
pub fn notifications_allowed(ask: bool) -> Result<bool, AppError> {
    let state = app()?
        .sukima_android()
        .notifications_permission(ask)
        .map_err(|e| AppError::new(e.to_string()))?;
    Ok(state == "granted")
}

/// Rewrites the widget's data and redraws it, and sets the notifications
/// again (they follow the same changes). Failures only matter to the
/// widget, so they are logged and dropped.
pub fn refresh_widget(store: &Store) {
    refresh_notices(store);
    let result = crate::widget::data(store, Utc::now())
        .and_then(|d| serde_json::to_string(&d).map_err(|e| AppError::new(e.to_string())))
        .and_then(|json| {
            app()?
                .sukima_android()
                .widget_update(&json)
                .map_err(|e| AppError::new(e.to_string()))
        });
    if let Err(e) = result {
        #[allow(clippy::print_stderr)]
        {
            eprintln!("widget: {}", e.message);
        }
    }
}
