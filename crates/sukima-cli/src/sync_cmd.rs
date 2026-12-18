//! `sukima sync …`: end-to-end encrypted sync between devices.

use std::io::{BufRead, IsTerminal, Write};

use anyhow::{Context as _, anyhow, bail};
use serde::Serialize;
use sukima_calendar::SecretStore;
use sukima_core::Secret;
use sukima_sync::{
    HttpRemote, KdfParams, Key, MIN_PASSPHRASE_CHARS, Remote, SyncError, secret_keys,
};

use crate::SyncCommand;
use crate::commands::App;

impl App {
    fn secrets(&self) -> anyhow::Result<SecretStore> {
        let kind = self.store.secret_store_kind()?;
        Ok(SecretStore::for_setting(&kind, &self.db_path))
    }

    pub(crate) fn sync(&mut self, command: Option<SyncCommand>) -> anyhow::Result<()> {
        match command {
            None => self.sync_now(),
            Some(SyncCommand::Setup { url }) => self.sync_setup(&url),
            Some(SyncCommand::Status) => self.sync_status(),
            Some(SyncCommand::Off) => self.sync_off(),
        }
    }

    fn sync_setup(&mut self, url: &str) -> anyhow::Result<()> {
        let url = sukima_sync::check_url(url).map_err(ja)?;
        let token = Secret::new(read_secret(
            "SUKIMA_SYNC_TOKEN",
            "同期サーバーのトークン（入力は表示されません）：",
        )?);
        let remote = HttpRemote::new(&url, token.clone()).map_err(ja)?;
        let new_server = remote.meta().map_err(ja)?.kdf_salt.is_none();
        let passphrase = if new_server {
            writeln!(
                self.out,
                "この同期サーバーは初めて使われます。パスフレーズを決めてください。\n\
                 パスフレーズを忘れると同期したデータは復元できません。どこかに控えてください。"
            )?;
            self.out.flush()?;
            let first = read_secret("SUKIMA_SYNC_PASSPHRASE", "パスフレーズ：")?;
            if first.chars().count() < MIN_PASSPHRASE_CHARS {
                bail!("パスフレーズは{MIN_PASSPHRASE_CHARS}文字以上にしてください");
            }
            if std::env::var_os("SUKIMA_SYNC_PASSPHRASE").is_none() {
                let again = read_secret("SUKIMA_SYNC_PASSPHRASE", "もう一度：")?;
                if again != first {
                    bail!("パスフレーズが一致しません");
                }
            }
            first
        } else {
            read_secret(
                "SUKIMA_SYNC_PASSPHRASE",
                "パスフレーズ（ほかの端末で決めたもの）：",
            )?
        };
        writeln!(self.out, "鍵を作っています…")?;
        self.out.flush()?;
        let key = sukima_sync::connect(&remote, &passphrase, KdfParams::DEFAULT).map_err(ja)?;

        let secrets = self.secrets()?;
        secrets
            .set(secret_keys::TOKEN, token.expose())
            .map_err(crate::cal::ja)?;
        secrets
            .set(secret_keys::KEY, &key.to_base64())
            .map_err(crate::cal::ja)?;
        self.store.start_sync(&url)?;
        writeln!(self.out, "同期サーバーに接続しました：{url}")?;
        self.sync_now()
    }

    /// The server and key this device syncs with, if it is set up.
    fn sync_client(&self) -> anyhow::Result<(HttpRemote, Key)> {
        let url = self.store.sync_info()?.url.ok_or_else(|| {
            anyhow!("同期の設定がありません。sukima sync setup <URL> で接続してください")
        })?;
        let secrets = self.secrets()?;
        let missing = || {
            anyhow!(
                "同期の秘密情報が見つかりません。sukima sync setup <URL> でもう一度接続してください"
            )
        };
        let token = secrets
            .get(secret_keys::TOKEN)
            .map_err(crate::cal::ja)?
            .ok_or_else(missing)?;
        let key = secrets
            .get(secret_keys::KEY)
            .map_err(crate::cal::ja)?
            .ok_or_else(missing)?;
        Ok((
            HttpRemote::new(&url, Secret::new(token)).map_err(ja)?,
            Key::from_base64(&key).map_err(ja)?,
        ))
    }

    fn sync_now(&mut self) -> anyhow::Result<()> {
        let (remote, key) = self.sync_client()?;
        let summary = sukima_sync::sync(&remote, &key, &mut self.store, self.now).map_err(ja)?;
        self.store.record_sync(self.now)?;
        if self.json {
            return self.json(&summary);
        }
        writeln!(
            self.out,
            "同期しました：送信 {}件、受信 {}件（反映 {}件）",
            summary.sent, summary.received, summary.applied
        )?;
        Ok(())
    }

    fn sync_status(&mut self) -> anyhow::Result<()> {
        let info = self.store.sync_info()?;
        if self.json {
            #[derive(Serialize)]
            struct StatusView {
                url: Option<String>,
                last_sync: Option<chrono::DateTime<chrono::Utc>>,
                pending_changes: i64,
            }
            return self.json(&StatusView {
                url: info.url,
                last_sync: info.last_sync,
                pending_changes: info.pending,
            });
        }
        let Some(url) = info.url else {
            writeln!(self.out, "同期していません（sukima sync setup <URL>）")?;
            return Ok(());
        };
        writeln!(self.out, "同期サーバー：{url}")?;
        let last = info
            .last_sync
            .map_or_else(|| "まだありません".to_owned(), |t| self.local_text(t));
        writeln!(self.out, "最後の同期：{last}")?;
        writeln!(self.out, "未送信の変更：{}件", info.pending)?;
        Ok(())
    }

    fn sync_off(&mut self) -> anyhow::Result<()> {
        let secrets = self.secrets()?;
        secrets.delete(secret_keys::TOKEN).map_err(crate::cal::ja)?;
        secrets.delete(secret_keys::KEY).map_err(crate::cal::ja)?;
        let was_on = self.store.sync_info()?.url.is_some();
        self.store.stop_sync()?;
        if was_on {
            writeln!(
                self.out,
                "この端末の同期をやめました（データはこの端末に残っています）。"
            )?;
        } else {
            writeln!(self.out, "同期していません。")?;
        }
        Ok(())
    }
}

/// Reads a secret from the environment variable, or else asks for it without
/// echoing it (or reads a line, when input is not a terminal).
fn read_secret(env: &str, prompt: &str) -> anyhow::Result<String> {
    if let Ok(value) = std::env::var(env) {
        return Ok(value);
    }
    let value = if std::io::stdin().is_terminal() {
        rpassword::prompt_password(prompt).context("入力を読めません")?
    } else {
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        line.trim_end_matches(['\r', '\n']).to_owned()
    };
    if value.is_empty() {
        bail!("入力が空です");
    }
    Ok(value)
}

/// Japanese messages for sync errors.
#[allow(clippy::needless_pass_by_value)] // used as `.map_err(ja)`
pub(crate) fn ja(e: SyncError) -> anyhow::Error {
    let text = match &e {
        SyncError::Http(detail) => format!("同期サーバーにつながりません（{detail}）"),
        SyncError::Unauthorized => "同期サーバーがトークンを受け付けません。トークンを確かめてください".to_owned(),
        SyncError::Api { status, message } => format!("同期サーバーのエラー（{status}：{message}）"),
        SyncError::WrongPassphrase => {
            "パスフレーズが違います（この同期サーバーを最初に設定した時のパスフレーズを入力してください）".to_owned()
        }
        SyncError::Decrypt(_) => {
            "受け取ったデータを復号できません。鍵が違うか、サーバー上のデータが書き換えられています".to_owned()
        }
        SyncError::BadUrl(url) => {
            format!("同期サーバーのURLは https:// で始めてください（{url}）")
        }
        _ => e.to_string(),
    };
    anyhow!(text)
}
