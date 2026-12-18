//! End-to-end encrypted sync between devices: setup, status and one run.
//!
//! The passphrase only passes through here on its way to the key derivation;
//! the derived key and the server token go to the secret store.

use std::path::Path;

use chrono::Utc;
use serde::Serialize;
use sukima_calendar::SecretStore;
use sukima_core::Secret;
use sukima_store::Store;
use sukima_sync::{
    HttpRemote, KdfParams, Key, MIN_PASSPHRASE_CHARS, Remote, Summary, SyncError, secret_keys,
};

use crate::AppError;

impl From<SyncError> for AppError {
    fn from(e: SyncError) -> Self {
        Self::new(match e {
            SyncError::Http(_) => {
                "同期サーバーにつながりません。変更は端末に残っていて、次の同期で送ります"
                    .to_owned()
            }
            SyncError::Unauthorized => {
                "同期サーバーがトークンを受け付けません。トークンを確かめてください".to_owned()
            }
            SyncError::Api { status, message } => {
                format!("同期サーバーのエラー（{status}：{message}）")
            }
            SyncError::WrongPassphrase => {
                "パスフレーズが違います（この同期サーバーを最初に設定した時のものを入力してください）"
                    .to_owned()
            }
            SyncError::Decrypt(_) => {
                "受け取ったデータを復号できません。鍵が違うか、サーバー上のデータが書き換えられています"
                    .to_owned()
            }
            SyncError::BadUrl(url) => {
                format!("同期サーバーのURLは https:// で始めてください（{url}）")
            }
            other => format!("同期でエラーが起きました：{other}"),
        })
    }
}

fn secrets(store: &Store, db_path: &Path) -> Result<SecretStore, AppError> {
    crate::settings::secret_store(store, db_path)
}

/// The device sync part of the settings screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DevSyncView {
    pub url: Option<String>,
    /// Local time, e.g. "12月12日 09:30".
    pub last_sync: Option<String>,
    pub pending: i64,
}

pub fn view(store: &Store, tz: sukima_core::Tz) -> Result<DevSyncView, AppError> {
    let info = store.sync_info()?;
    Ok(DevSyncView {
        url: info.url,
        last_sync: info
            .last_sync
            .map(|t| t.with_timezone(&tz).format("%-m月%-d日 %H:%M").to_string()),
        pending: info.pending,
    })
}

/// Whether a server is new (the passphrase is being chosen, so ask twice).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ServerCheck {
    pub new_server: bool,
    pub min_passphrase: usize,
}

/// Contacts the server with the token (blocking).
pub fn check(url: &str, token: &str) -> Result<ServerCheck, AppError> {
    let remote = HttpRemote::new(url, Secret::new(token.trim()))?;
    Ok(ServerCheck {
        new_server: remote.meta()?.kdf_salt.is_none(),
        min_passphrase: MIN_PASSPHRASE_CHARS,
    })
}

/// Derives and checks the key (blocking: network and about half a second of
/// key derivation). Returns the normalized URL and the key.
pub fn connect(url: &str, token: &str, passphrase: &str) -> Result<(String, Key), AppError> {
    let url = sukima_sync::check_url(url)?;
    let remote = HttpRemote::new(&url, Secret::new(token.trim()))?;
    if remote.meta()?.kdf_salt.is_none() && passphrase.chars().count() < MIN_PASSPHRASE_CHARS {
        return Err(AppError::new(format!(
            "パスフレーズは{MIN_PASSPHRASE_CHARS}文字以上にしてください"
        )));
    }
    let key = sukima_sync::connect(&remote, passphrase, KdfParams::DEFAULT)?;
    Ok((url, key))
}

/// Saves the connection: token and key to the secret store, URL to the
/// database (which also marks everything to be sent).
pub fn save(
    store: &mut Store,
    db_path: &Path,
    url: &str,
    token: &str,
    key: &Key,
) -> Result<(), AppError> {
    let secrets = secrets(store, db_path)?;
    secrets.set(secret_keys::TOKEN, token.trim())?;
    secrets.set(secret_keys::KEY, &key.to_base64())?;
    store.start_sync(url)?;
    Ok(())
}

/// Stops syncing on this device; the data stays.
pub fn off(store: &mut Store, db_path: &Path) -> Result<(), AppError> {
    let secrets = secrets(store, db_path)?;
    secrets.delete(secret_keys::TOKEN)?;
    secrets.delete(secret_keys::KEY)?;
    store.stop_sync()?;
    Ok(())
}

/// One device sync. `Ok(None)` when this device is not set up.
pub fn run(store: &mut Store, db_path: &Path) -> Result<Option<Summary>, AppError> {
    let Some(url) = store.sync_info()?.url else {
        return Ok(None);
    };
    let secrets = secrets(store, db_path)?;
    let missing =
        || AppError::new("同期の秘密情報が見つかりません。設定画面からもう一度接続してください");
    let token = secrets.get(secret_keys::TOKEN)?.ok_or_else(missing)?;
    let key = Key::from_base64(&secrets.get(secret_keys::KEY)?.ok_or_else(missing)?)?;
    let remote = HttpRemote::new(&url, Secret::new(token))?;
    let summary = sukima_sync::sync(&remote, &key, store, Utc::now())?;
    store.record_sync(Utc::now())?;
    Ok(Some(summary))
}
