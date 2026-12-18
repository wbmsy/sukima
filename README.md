# sukima

[English](README.en.md)

![sukima イメージ](docs/images/preview.jpg)

予定と予定のあいだに生まれる「隙間時間」を自動で見つけ、長さ・場所・体力に合うタスクをすぐ提案する、ローカルファーストなスケジュール＆タスク管理システムです。

Rust（Cargo ワークスペース）＋ Tauri 2（Linux / Windows / Android）＋ CLI ＋ Cloudflare Worker（E2E 暗号化同期）で構成されています。

> [!NOTE]
> **セルフホスト前提の設計です。**
> 公式のホスト済み同期サーバーや共有の Google OAuth クライアントは提供していません。端末単体なら外部サービスなしでそのまま使え、複数端末の同期や Google カレンダー連携を使う場合は利用者自身で Cloudflare Worker や Google Cloud の OAuth クライアントを用意します（いずれも無料枠の範囲で運用できます）。

---

## 主な機能

- **隙間検出とタイムライン（日・週・月）**
  - 活動時間帯・予定前後のバッファ・最小の隙間時間から、1 日の隙間を自動で計算
  - 複数日にまたがる予定・終日予定・重なり合う予定の表示、左右スワイプでの日付／月／週の移動に対応
- **ルールベースのタスク提案**
  - 隙間の長さに加え、場所（どこでも／家／外）・体力（低／中／高）・優先度・放置日数から上位 3 件を理由つきで提案
  - 隙間シートからそのまま開始・完了・時間指定・新規タスク追加が可能
- **ローカルファースト & 高速動作**
  - すべての画面は端末内の SQLite（WAL）から即座に描画。ネットワーク処理を画面表示の経路に入れません
  - 隙間検出・提案・同期ロジックはすべて Rust に集約
- **Google カレンダー双方向連携（任意）**
  - Google Calendar API（OAuth）で各端末から直接同期
  - 予定ごとに「Google カレンダー」か「sukima 専用（Google に送らない）」を選択・移動可能
- **エンドツーエンド暗号化（E2E）による端末間同期（任意）**
  - パスフレーズから Argon2id で鍵を導出し、XChaCha20-Poly1305 で暗号化してから自前の Cloudflare Worker ＋ D1 に保存
  - サーバー側には復号鍵を置かず、タイトルやメモは読めません
- **Android アプリ・ウィジェット・通知**
  - Jetpack Glance 製の「月表示ウィジェット」「タスクウィジェット」
  - 隙間開始時・タスク時刻のローカル通知
- **その他**
  - 週ごとの隙間活用率の振り返り、時間割の一括登録、タスク検索、「よく使う」プリセット、削除の元に戻す、明暗対応のカラーテーマ、すべての CLI コマンドの `--json` 出力

---

## クイックスタート

### 必要なツール

- **Rust**（1.89 以降、Edition 2024）
- **Node.js 22** / **pnpm**（GUI・同期サーバーを扱う場合）
- Linux でデスクトップ GUI をビルドする場合は Tauri 2 向けのシステムライブラリ（WebKitGTK 4.1 / GTK 3 / libsoup 3 等）

Nix を使っている場合は、以下で必要なツール一式（Rust / Node.js / pnpm / cargo-tauri / wrangler / Linux 向けライブラリ）が揃います。

```bash
nix develop
```

### CLI を試す

```bash
cargo run -p sukima-cli -- today
cargo run -p sukima-cli -- task add "英単語を20個" -m 15 --place anywhere --energy low
cargo run -p sukima-cli -- event add "打ち合わせ" 13:00 14:00
cargo run -p sukima-cli -- gaps
cargo run -p sukima-cli -- next
```

全コマンドに `--json` を付けられます。コマンド一覧は `cargo run -p sukima-cli -- --help` または [docs/DESIGN.md](docs/DESIGN.md) を参照してください。

### デスクトップ GUI を起動・ビルドする

```bash
cd apps/app
pnpm install
cargo tauri dev             # 開発起動
cargo tauri build           # リリースビルド（--no-bundle で単体バイナリのみ）
```

---

## 外部連携のセットアップ（すべて任意）

外部サービスを使わなくても、ローカル専用ツールとして利用できます。

1. **端末間の E2E 暗号化同期（Cloudflare Worker ＋ D1）**
   - 手順：[server/README.md](server/README.md)
   - 利用者自身の Cloudflare アカウント（無料プラン可）にデプロイし、発行した URL・トークン・パスフレーズを各端末で設定します。
2. **Google カレンダー双方向連携**
   - 手順：[docs/google-setup.md](docs/google-setup.md)
   - 利用者自身の Google Cloud プロジェクトで OAuth クライアントを作成してログインします。
3. **Android 版のビルド・署名・ウィジェット・Google 連携**
   - 手順：[docs/android.md](docs/android.md)
   - Android で Google カレンダー連携を使う場合、Google Cloud の Android 用 OAuth クライアントは「パッケージ名＋署名鍵の SHA-1」に紐づくため、ご自身の署名鍵で APK をビルドしてください（このリポジトリをフォークし、GitHub Actions のシークレットに署名鍵を登録すると CI で自動ビルドできます）。

---

## リポジトリ構成

```text
sukima/
├── crates/
│   ├── sukima-core/      # ドメインモデル、隙間検出、ルールベース提案、HLC（I/O なし）
│   ├── sukima-store/     # SQLite（rusqlite bundled）、マイグレーション、リポジトリ
│   ├── sukima-calendar/  # Google Calendar API クライアント、OAuth、双方向同期
│   ├── sukima-sync/      # Argon2id / XChaCha20-Poly1305 暗号化、E2E 同期クライアント
│   ├── sukima-suggest/   # Suggester トレイトの拡張用クレート
│   └── sukima-cli/       # CLI（バイナリ名: sukima）
├── apps/
│   └── app/              # Tauri 2 アプリ（Svelte 5 + TypeScript / デスクトップ＋Android）
├── plugins/
│   └── tauri-plugin-sukima-android/  # Android ネイティブ部（Glance ウィジェット、Keystore、Google 認可、通知）
├── server/               # 同期サーバー（Cloudflare Worker + D1）
└── docs/                 # 設計書・各種セットアップ手順
```

依存の向きは `cli / app → suggest, store, calendar, sync → core` です。`sukima-core` は I/O・ネットワーク・現在時刻取得を持たず、現在時刻を引数で受け取る純粋ロジックとして実装されています。

---

## 開発・テスト用コマンド

```bash
# Rust（リポジトリルート）
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo bench -p sukima-core

# フロントエンド（apps/app）
cd apps/app
pnpm install && pnpm check && pnpm build

# 同期サーバー（server）
cd server
pnpm install && pnpm check && pnpm test

# Android（nix develop .#android 内で apps/app から実行。詳細は docs/android.md）
cargo clippy -p sukima-app -p tauri-plugin-sukima-android --target x86_64-linux-android -- -D warnings
cargo tauri android build --debug --apk --target x86_64
```

---

## ドキュメント

- [docs/DESIGN.md](docs/DESIGN.md) — アーキテクチャ・ドメインモデル・暗号化・同期仕様
- [server/README.md](server/README.md) — Cloudflare Worker ＋ D1 同期サーバーのデプロイ手順
- [docs/google-setup.md](docs/google-setup.md) — Google カレンダー連携（OAuth クライアント）の準備手順
- [docs/android.md](docs/android.md) — Android 版の署名・ビルド・導入手順

---

## ライセンス

以下のいずれかのライセンスの下でデュアルライセンスされています。

- MIT License（[LICENSE-MIT](LICENSE-MIT)）
- Apache License, Version 2.0（[LICENSE-APACHE](LICENSE-APACHE)）
