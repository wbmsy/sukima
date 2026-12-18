//! `sukima cal …`: Google login and calendar listing.

use std::io::{BufRead, Write};
use std::time::Duration;

use anyhow::{Context as _, anyhow};
use chrono::{DateTime, TimeDelta, Utc};
use serde::Serialize;
use sukima_calendar::oauth::{authorization_request, parse_redirect_url};
use sukima_calendar::{
    Auth, CalendarError, ClientCredentials, GoogleClient, GoogleSync, LoginOutcome, SecretStore,
};
use sukima_store::GoogleCalendar;

use crate::CalCommand;
use crate::commands::App;

const LOGIN_TIMEOUT: Duration = Duration::from_secs(5 * 60);

impl App {
    fn auth(&self) -> anyhow::Result<Auth> {
        let kind = self.store.secret_store_kind()?;
        Ok(Auth::new(SecretStore::for_setting(&kind, &self.db_path)))
    }

    pub(crate) fn cal(&mut self, command: CalCommand) -> anyhow::Result<()> {
        match command {
            CalCommand::Login {
                client_json,
                manual,
            } => self.cal_login(client_json.as_deref(), manual),
            CalCommand::Logout => self.cal_logout(),
            CalCommand::Status => self.cal_status(),
            CalCommand::Ls => self.cal_ls(),
            CalCommand::Sync => self.cal_sync(),
            CalCommand::Show { calendar } => self.cal_visibility(&calendar, true),
            CalCommand::Hide { calendar } => self.cal_visibility(&calendar, false),
        }
    }

    fn cal_login(
        &mut self,
        client_json: Option<&std::path::Path>,
        manual: bool,
    ) -> anyhow::Result<()> {
        let auth = self.auth()?;
        let client = match client_json {
            Some(path) => {
                let json = std::fs::read_to_string(path)
                    .with_context(|| format!("読めません: {}", path.display()))?;
                let client = ClientCredentials::from_google_json(&json).map_err(ja)?;
                auth.save_client(&client).map_err(ja)?;
                client
            }
            None => auth.client().map_err(ja)?.ok_or_else(|| {
                anyhow!(
                    "初回は --client-json でOAuthクライアントのJSONを指定してください（docs/google-setup.md）"
                )
            })?,
        };

        let outcome = browser_login(&auth, &client, manual)?;
        let missing = outcome.missing_scopes;
        let expires_at = outcome
            .refresh_expires_in
            .map(|secs| self.now + TimeDelta::seconds(i64::try_from(secs).unwrap_or(i64::MAX / 2)));
        self.store.record_google_login(self.now, expires_at)?;

        if self.json {
            #[derive(Serialize)]
            struct LoginView<'a> {
                logged_in: bool,
                refresh_token_expires_at: Option<DateTime<Utc>>,
                missing_scopes: Vec<&'a str>,
            }
            return self.json(&LoginView {
                logged_in: true,
                refresh_token_expires_at: expires_at,
                missing_scopes: missing,
            });
        }
        writeln!(self.out, "Googleにログインしました。")?;
        writeln!(self.out, "ログインの有効期限：{}", expiry_text(expires_at))?;
        if !missing.is_empty() {
            writeln!(
                self.out,
                "注意：一部の権限が許可されませんでした。予定の読み書きに必要です：\n  {}",
                missing.join("\n  ")
            )?;
        }
        Ok(())
    }

    fn cal_logout(&mut self) -> anyhow::Result<()> {
        let was_logged_in = self.auth()?.logout().map_err(ja)?;
        self.store.record_google_logout()?;
        if self.json {
            return self.json(&serde_json::json!({ "logged_out": was_logged_in }));
        }
        if was_logged_in {
            writeln!(self.out, "ログアウトしました。")?;
        } else {
            writeln!(self.out, "ログインしていません。")?;
        }
        Ok(())
    }

    fn cal_status(&mut self) -> anyhow::Result<()> {
        let auth = self.auth()?;
        let store_kind = self.store.secret_store_kind()?;
        let logged_in = auth.refresh_token().map_err(ja)?.is_some();
        let info = self.store.google_login_info()?;
        let (login_at, expires_at, last_sync) =
            (info.login_at, info.refresh_expires_at, info.last_sync);
        let pending = self.store.pending_google_changes()?;
        let connection = if logged_in {
            Some(auth.access_token().map(|_| ()).map_err(ja))
        } else {
            None
        };

        if self.json {
            #[derive(Serialize)]
            struct StatusView {
                secret_store: String,
                logged_in: bool,
                login_at: Option<DateTime<Utc>>,
                refresh_token_expires_at: Option<DateTime<Utc>>,
                connected: bool,
                error: Option<String>,
                last_sync: Option<DateTime<Utc>>,
                pending_changes: i64,
            }
            let (connected, error) = match &connection {
                Some(Ok(())) => (true, None),
                Some(Err(e)) => (false, Some(format!("{e:#}"))),
                None => (false, None),
            };
            return self.json(&StatusView {
                secret_store: store_kind,
                logged_in,
                login_at,
                refresh_token_expires_at: expires_at,
                connected,
                error,
                last_sync,
                pending_changes: pending,
            });
        }
        writeln!(self.out, "秘密情報の保存先：{store_kind}")?;
        if !logged_in {
            writeln!(self.out, "Googleにログインしていません（sukima cal login）")?;
            return Ok(());
        }
        if let Some(t) = login_at {
            writeln!(self.out, "ログインした日時：{}", self.local_text(t))?;
        }
        writeln!(self.out, "ログインの有効期限：{}", expiry_text(expires_at))?;
        match connection {
            Some(Ok(())) => writeln!(self.out, "Googleへの接続：OK")?,
            Some(Err(e)) => writeln!(self.out, "Googleへの接続：失敗（{e:#}）")?,
            None => {}
        }
        let last = last_sync.map_or_else(|| "まだありません".to_owned(), |t| self.local_text(t));
        writeln!(self.out, "最後の同期：{last}")?;
        writeln!(self.out, "Googleに未送信の変更：{pending}件")?;
        Ok(())
    }

    /// Fetches the calendar list from Google, caches it, and prints it.
    fn cal_ls(&mut self) -> anyhow::Result<()> {
        let google = self.auth()?.google().map_err(ja)?;
        self.refresh_calendars(&google)?;
        self.print_calendars()
    }

    /// Replaces the cached calendar list with Google's (visibility is kept).
    fn refresh_calendars(&mut self, google: &GoogleClient) -> anyhow::Result<()> {
        let fetched = google.calendar_list().map_err(ja)?;
        let rows: Vec<GoogleCalendar> = fetched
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
        self.store.replace_google_calendars(&rows)?;
        Ok(())
    }

    /// Sends local changes to Google and fetches Google's changes.
    fn cal_sync(&mut self) -> anyhow::Result<()> {
        let google = self.auth()?.google().map_err(ja)?;
        self.refresh_calendars(&google)?;
        let report = GoogleSync::new(&google, &mut self.store, self.settings.tz, self.now)
            .run()
            .map_err(ja)?;
        self.store.record_google_sync(self.now)?;
        if self.json {
            return self.json(&report);
        }
        writeln!(
            self.out,
            "Googleカレンダーと同期しました：送信 {}件、取得 {}件、削除 {}件",
            report.pushed, report.pulled, report.removed
        )?;
        if report.conflicts > 0 {
            writeln!(
                self.out,
                "  両方で変更された予定が {}件あり、後から変更した方を残しました",
                report.conflicts
            )?;
        }
        if !report.failures.is_empty() {
            writeln!(
                self.out,
                "  送れなかった・取れなかったもの（次の同期で再試行します）："
            )?;
            for f in &report.failures {
                writeln!(self.out, "    {}：{}", f.target, f.error)?;
            }
        }
        Ok(())
    }

    fn print_calendars(&mut self) -> anyhow::Result<()> {
        let calendars = self.store.google_calendars()?;
        if self.json {
            return self.json(&calendars);
        }
        for c in &calendars {
            let mark = if c.primary { "★" } else { " " };
            let role = if c.writable() {
                "読み書き"
            } else {
                "読み取り"
            };
            let shown = if c.visible { "表示" } else { "非表示" };
            writeln!(
                self.out,
                "{mark} {}  （{role}・{shown}）\n    google:{}",
                c.name, c.id
            )?;
        }
        Ok(())
    }

    fn cal_visibility(&mut self, query: &str, visible: bool) -> anyhow::Result<()> {
        let calendar = self.find_google_calendar(query)?;
        self.store
            .set_google_calendar_visible(&calendar.id, visible)?;
        self.print_calendars()
    }

    pub(crate) fn local_text(&self, t: DateTime<Utc>) -> String {
        t.with_timezone(&self.settings.tz)
            .format("%Y-%m-%d %H:%M")
            .to_string()
    }
}

fn expiry_text(expires_at: Option<DateTime<Utc>>) -> String {
    match expires_at {
        None => "なし（無期限）".to_owned(),
        Some(t) => format!(
            "{} まで。OAuthアプリが「テスト」状態のため7日で切れます。docs/google-setup.md の「本番に切り替える」を参照してください",
            t.format("%Y-%m-%d %H:%M UTC")
        ),
    }
}

/// Japanese messages for the errors users can act on.
pub(crate) fn ja(e: CalendarError) -> anyhow::Error {
    match e {
        CalendarError::NoKeyring(detail) => anyhow!(
            "OSの資格情報ストアが使えません（{detail}）。WSLなどでは `sukima config set secret_store file` でファイル保存に切り替えられます"
        ),
        CalendarError::NotLoggedIn => {
            anyhow!("Googleにログインしていません。sukima cal login を実行してください")
        }
        CalendarError::InvalidGrant => anyhow!(
            "Googleのログインが切れているか、取り消されています。sukima cal login で再ログインしてください（7日ごとに切れる場合は docs/google-setup.md の「本番に切り替える」を参照）"
        ),
        CalendarError::Timeout => anyhow!(
            "ブラウザからの応答が5分間ありませんでした。sukima cal login --manual でも試せます"
        ),
        CalendarError::Denied(reason) => anyhow!("Googleで許可されませんでした（{reason}）"),
        CalendarError::StateMismatch => {
            anyhow!(
                "ログインの応答が一致しませんでした。もう一度 sukima cal login を実行してください"
            )
        }
        CalendarError::NoRefreshToken => {
            anyhow!("Googleがリフレッシュトークンを返しませんでした。もう一度ログインしてください")
        }
        CalendarError::MissingCode => {
            anyhow!("認可コードが見つかりませんでした。URLを丸ごと貼り付けてください")
        }
        CalendarError::ClientFile(detail) => anyhow!(
            "OAuthクライアントのJSONを読めません（{detail}）。種類が「デスクトップアプリ」のクライアントのJSONを指定してください"
        ),
        CalendarError::Http(detail) => anyhow!(
            "Googleに接続できませんでした（{detail}）。ネットワークを確認してください。変更は端末に残っていて、次の同期で送ります"
        ),
        CalendarError::Api { status: 429, .. } => anyhow!(
            "Googleの利用上限に達しました。しばらく待ってから sukima cal sync を実行してください"
        ),
        other => other.into(),
    }
}

/// Sends the user to Google and returns the redirect parameters.
///
/// Prompts go to stderr so `--json` output on stdout stays clean.
fn browser_login(
    auth: &Auth,
    client: &ClientCredentials,
    manual: bool,
) -> anyhow::Result<LoginOutcome> {
    let mut err = std::io::stderr().lock();
    if manual {
        // A loopback port nobody listens on: the browser shows an error page
        // whose address bar holds the code.
        let port = std::net::TcpListener::bind("127.0.0.1:0")?
            .local_addr()?
            .port();
        let request =
            authorization_request(&auth.endpoints, client, &format!("http://127.0.0.1:{port}"))
                .map_err(ja)?;
        writeln!(
            err,
            "次のURLをブラウザで開いてGoogleにログインしてください：\n\n{}\n",
            request.url
        )?;
        writeln!(
            err,
            "ログイン後に「接続できません」と表示されたら、そのページのアドレスバーのURL（http://127.0.0.1:{port}/?… ）を貼り付けてEnterを押してください："
        )?;
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        auth.finish_login(client, &parse_redirect_url(&line), &request)
            .map_err(ja)
    } else {
        auth.login_in_browser(
            client,
            |url| {
                let _ = writeln!(
                    err,
                    "ブラウザでGoogleにログインしてください。開かない場合は次のURLを開いてください：\n\n{url}\n"
                );
                let _ = opener::open_browser(url);
                let _ = writeln!(err, "ログインの完了を待っています（5分まで）…");
            },
            LOGIN_TIMEOUT,
        )
        .map_err(ja)
    }
}
