//! `sukima` command-line interface.

mod cal;
mod commands;
mod event;
mod format;
#[cfg(test)]
mod gsync_tests;
mod sync_cmd;
#[cfg(test)]
mod sync_tests;

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Context as _;
use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use clap::{Args, Parser, Subcommand, ValueEnum};
use sukima_core::{Energy, Location, Place, Repeat};

/// 隙間時間のためのスケジュール＆タスク管理
#[derive(Debug, Parser)]
#[command(name = "sukima", version)]
struct Cli {
    /// 結果をJSONで出力する
    #[arg(long, global = true)]
    json: bool,

    /// データベースのパス（既定はOSのデータフォルダ）
    #[arg(long, global = true, env = "SUKIMA_DB", value_name = "PATH")]
    db: Option<PathBuf>,

    /// 現在時刻を上書きする（テスト用、RFC 3339）
    #[arg(long, global = true, hide = true, value_parser = parse_now)]
    now: Option<DateTime<Utc>>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// 今日のタイムライン（予定と隙間）
    Today(DateArg),
    /// 隙間の一覧
    Gaps(DateArg),
    /// 今の隙間（なければ次の隙間）に合うタスクを提案
    Next(NextArgs),
    /// 隙間タスクの管理
    #[command(subcommand)]
    Task(TaskCommand),
    /// タスクを完了にする
    Done {
        /// タスクのID（`task ls` に出る短いIDでよい）
        id: String,
    },
    /// 振り返り：週ごとの隙間の合計と、そのうち使った時間
    Review {
        /// 何週間分を表示するか（今週から遡る）
        #[arg(long, default_value_t = 4, value_parser = clap::value_parser!(u32).range(1..=12))]
        weeks: u32,
    },
    /// 予定の管理（block は別名）
    #[command(subcommand, alias = "block")]
    Event(EventCommand),
    /// Googleカレンダー連携
    #[command(subcommand)]
    Cal(CalCommand),
    /// 端末間の同期（エンドツーエンド暗号化）。引数なしで今すぐ同期する
    Sync {
        #[command(subcommand)]
        action: Option<SyncCommand>,
    },
    /// 設定の表示と変更
    Config {
        #[command(subcommand)]
        action: Option<ConfigCommand>,
    },
}

#[derive(Debug, Args)]
struct DateArg {
    /// 対象の日付（既定は今日）
    #[arg(long, value_name = "YYYY-MM-DD")]
    date: Option<NaiveDate>,
}

#[derive(Debug, Args)]
struct NextArgs {
    /// 今いる場所
    #[arg(long)]
    at: Option<LocationArg>,
    /// 今の体力（既定は時間帯から推定）
    #[arg(long)]
    energy: Option<EnergyArg>,
}

#[derive(Debug, Subcommand)]
enum TaskCommand {
    /// タスクを追加する
    Add(TaskAddArgs),
    /// タスクの一覧（未予定と予定済み）
    Ls {
        /// 完了したタスク（時間が過ぎたものも）も表示する
        #[arg(long)]
        all: bool,
    },
    /// タスクの時間を決める（例：task schedule <id> 13:00。終了を省くと見積もりの分だけ）
    Schedule {
        id: String,
        /// 開始時刻（HH:MM）
        #[arg(value_parser = parse_hm)]
        start: NaiveTime,
        /// 終了時刻（HH:MM）。開始より前なら翌日
        #[arg(value_parser = parse_hm)]
        end: Option<NaiveTime>,
        /// 日付（既定は今日）
        #[arg(long, value_name = "YYYY-MM-DD")]
        date: Option<NaiveDate>,
    },
    /// タスクの時間を外して未予定に戻す
    Unschedule { id: String },
    /// 完了したタスクを戻す（時間が過ぎたタスクは時間を外して未予定に）
    Reopen { id: String },
    /// タスクを削除する
    Rm { id: String },
}

#[derive(Debug, Args)]
struct TaskAddArgs {
    title: String,
    /// 所要時間の見積もり（分）
    #[arg(short, long, value_name = "MIN")]
    minutes: u32,
    /// できる場所
    #[arg(long, default_value = "anywhere")]
    place: PlaceArg,
    /// 必要な体力
    #[arg(long, default_value = "mid")]
    energy: EnergyArg,
    /// 優先度（1が最高）
    #[arg(short, long, default_value_t = 2, value_parser = clap::value_parser!(u8).range(1..=3))]
    priority: u8,
    /// 繰り返し
    #[arg(long, default_value = "never")]
    repeat: RepeatArg,
    /// メモ
    #[arg(long, default_value = "")]
    notes: String,
    /// 時間を決める：開始時刻（HH:MM）。終了は見積もりの分だけ後
    #[arg(long, value_parser = parse_hm, value_name = "HH:MM")]
    at: Option<NaiveTime>,
    /// --at の日付（既定は今日）
    #[arg(long, value_name = "YYYY-MM-DD", requires = "at")]
    date: Option<NaiveDate>,
}

#[derive(Debug, Subcommand)]
enum EventCommand {
    /// 予定を追加する（例：event add "作業" 13:00 14:30。時刻を省くと終日）
    Add(EventAddArgs),
    /// 予定の一覧
    Ls(DateArg),
    /// 予定を変更する（指定した項目だけ変わる）
    Edit(EventEditArgs),
    /// 予定のカレンダーを変える（例：event mv <id> --cal google）
    Mv {
        id: String,
        /// 移動先のカレンダー（sukima / google / google:<id> / カレンダー名）
        #[arg(long, value_name = "CALENDAR")]
        cal: String,
    },
    /// 予定を削除する
    Rm { id: String },
}

#[derive(Debug, Args)]
struct EventAddArgs {
    title: String,
    /// 開始時刻（HH:MM）。省略すると終日の予定
    #[arg(value_parser = parse_hm, requires = "end")]
    start: Option<NaiveTime>,
    /// 終了時刻（HH:MM）。開始より前なら翌日
    #[arg(value_parser = parse_hm)]
    end: Option<NaiveTime>,
    /// 日付（既定は今日）
    #[arg(long, value_name = "YYYY-MM-DD")]
    date: Option<NaiveDate>,
    /// 終わる日（何日かにまたがる予定。終日なら最終日）
    #[arg(long, value_name = "YYYY-MM-DD")]
    until: Option<NaiveDate>,
    /// カレンダー（sukima / google / google:<id> / カレンダー名。既定は設定で決めたカレンダー）
    #[arg(long, value_name = "CALENDAR")]
    cal: Option<String>,
    /// 表示色（#rrggbb。既定はカレンダーの色）
    #[arg(long, default_value = "")]
    color: String,
    /// メモ
    #[arg(long, default_value = "")]
    notes: String,
}

#[derive(Debug, Args)]
struct EventEditArgs {
    id: String,
    #[arg(long)]
    title: Option<String>,
    /// 開始時刻（HH:MM）
    #[arg(long, value_parser = parse_hm)]
    start: Option<NaiveTime>,
    /// 終了時刻（HH:MM）。開始より前なら翌日
    #[arg(long, value_parser = parse_hm)]
    end: Option<NaiveTime>,
    /// 日付（時刻はそのままで日を移す）
    #[arg(long, value_name = "YYYY-MM-DD")]
    date: Option<NaiveDate>,
    /// 終わる日（何日かにまたがる予定。終日なら最終日）
    #[arg(long, value_name = "YYYY-MM-DD")]
    until: Option<NaiveDate>,
    /// 終日の予定にする
    #[arg(long, conflicts_with_all = ["start", "end"])]
    all_day: bool,
    #[arg(long)]
    color: Option<String>,
    #[arg(long)]
    notes: Option<String>,
}

#[derive(Debug, Subcommand)]
enum CalCommand {
    /// Googleにログインする（初回は --client-json が必要）
    Login {
        /// Google Cloudでダウンロードした、デスクトップアプリ用OAuthクライアントのJSON
        #[arg(long, value_name = "PATH")]
        client_json: Option<PathBuf>,
        /// ブラウザが自動で戻ってこない時用：ログイン後のURLを貼り付けて入力する
        #[arg(long)]
        manual: bool,
    },
    /// ログアウトする（Google側の許可も取り消す）
    Logout,
    /// ログイン状態と接続を確認する
    Status,
    /// Googleカレンダーの一覧を取得して表示する
    Ls,
    /// Googleカレンダーと同期する（sukimaでの変更を送り、Googleでの変更を取り込む）
    Sync,
    /// カレンダーの予定を表示する
    Show {
        /// カレンダーのID（google:<id> でも可）か名前
        calendar: String,
    },
    /// カレンダーの予定を隠す（隙間の計算にも使わない）
    Hide {
        /// カレンダーのID（google:<id> でも可）か名前
        calendar: String,
    },
}

#[derive(Debug, Subcommand)]
enum SyncCommand {
    /// 同期サーバーに接続する（トークンとパスフレーズを聞かれる。
    /// 環境変数 `SUKIMA_SYNC_TOKEN` / `SUKIMA_SYNC_PASSPHRASE` でも渡せる）
    Setup {
        /// 同期サーバーのURL（例：https://sukima-sync.<名前>.workers.dev）
        url: String,
    },
    /// 同期の状態を表示する
    Status,
    /// この端末の同期をやめる（データは残る）
    Off,
}

#[derive(Debug, Subcommand)]
enum ConfigCommand {
    /// 設定を変更する（使えるキーは引数なしの config で表示）
    Set { key: String, value: String },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum PlaceArg {
    Anywhere,
    Home,
    Out,
}

impl From<PlaceArg> for Place {
    fn from(p: PlaceArg) -> Self {
        match p {
            PlaceArg::Anywhere => Place::Anywhere,
            PlaceArg::Home => Place::Home,
            PlaceArg::Out => Place::Out,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum LocationArg {
    Home,
    Out,
}

impl From<LocationArg> for Location {
    fn from(l: LocationArg) -> Self {
        match l {
            LocationArg::Home => Location::Home,
            LocationArg::Out => Location::Out,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum EnergyArg {
    Low,
    Mid,
    High,
}

impl From<EnergyArg> for Energy {
    fn from(e: EnergyArg) -> Self {
        match e {
            EnergyArg::Low => Energy::Low,
            EnergyArg::Mid => Energy::Mid,
            EnergyArg::High => Energy::High,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum RepeatArg {
    Never,
    Daily,
    Weekly,
}

impl From<RepeatArg> for Repeat {
    fn from(r: RepeatArg) -> Self {
        match r {
            RepeatArg::Never => Repeat::Never,
            RepeatArg::Daily => Repeat::Daily,
            RepeatArg::Weekly => Repeat::Weekly,
        }
    }
}

fn parse_now(s: &str) -> Result<DateTime<Utc>, String> {
    DateTime::parse_from_rfc3339(s)
        .map(|t| t.to_utc())
        .map_err(|e| e.to_string())
}

fn parse_hm(s: &str) -> Result<NaiveTime, String> {
    sukima_core::parse_hm(s).ok_or_else(|| format!("時刻は HH:MM で指定してください: {s}"))
}

fn default_db_path() -> anyhow::Result<PathBuf> {
    let path = sukima_store::default_db_path()
        .context("データフォルダの場所が分かりません。--db で指定してください")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("フォルダを作れません: {}", dir.display()))?;
    }
    Ok(path)
}

/// Output closed early (e.g. piped into `head`): not an error.
fn is_broken_pipe(e: &anyhow::Error) -> bool {
    e.chain().any(|c| {
        c.downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::BrokenPipe)
            || c.downcast_ref::<serde_json::Error>()
                .and_then(serde_json::Error::io_error_kind)
                == Some(std::io::ErrorKind::BrokenPipe)
    })
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match commands::run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) if is_broken_pipe(&e) => ExitCode::SUCCESS,
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "エラー: {e:#}");
            ExitCode::FAILURE
        }
    }
}
