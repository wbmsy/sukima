# sukima 同期サーバー（Cloudflare Worker ＋ D1）

端末間の同期に使う、セルフホスト用のサーバーです。データは端末側でパスフレーズから作った鍵で暗号化してから送るので、このサーバー（とCloudflare）には中身が読めません。見えるのは、レコードのID・種類（task / event / gap_log）・更新時刻・削除済みかどうか・端末ID・サイズだけです。

無料プランの範囲で動きます（見積もりは `docs/DESIGN.md` 9章）。

## 必要なもの

- Cloudflareのアカウント（無料プランでよい）
- Node.js 22 と pnpm（Nix を使う場合はリポジトリルートで `nix develop` を実行すると揃います）

## デプロイ手順

すべて `server/` で実行します。

```bash
cd server
pnpm install

# 1. Cloudflareにログイン（ブラウザが開きます）
pnpm wrangler login

# 2. D1データベースを作る
pnpm wrangler d1 create sukima
```

表示された `database_id` を `wrangler.jsonc` の `"database_id"` に書き写します（`00000000-…` の部分）。このIDは秘密情報ではありませんが、公開リポジトリにフォークしている場合はコミットしないよう注意してください。

```bash
# 3. テーブルを作る
pnpm wrangler d1 migrations apply sukima --remote

# 4. トークンを作ってWorkerのシークレットに保存する
openssl rand -base64 32          # 表示された文字列がトークン。パスワードマネージャーなどに控える
pnpm wrangler secret put SYNC_TOKEN   # 聞かれたら、上のトークンを貼り付ける

# 5. デプロイ
pnpm wrangler deploy
```

最後に表示される `https://sukima-sync.<あなたのサブドメイン>.workers.dev` が同期サーバーのURLです。

トークンは32文字以上にしてください。設定されていない・短すぎる時は、サーバーはすべてのリクエストを断ります。トークンはリポジトリやファイルに書かず、`wrangler secret put` でだけ渡します。

## 端末をつなぐ

最初の1台でパスフレーズを決めます。2台目以降は同じパスフレーズを入力します。

- **パスフレーズを忘れると、同期したデータは復元できません。** サーバーにも誰にも分かりません。パスワードマネージャーなどに控えてください
- パスフレーズは10文字以上。違うパスフレーズを入れた端末は接続できません（サーバーに置いた確認用の暗号文で判定します）

CLI：

```bash
sukima sync setup https://sukima-sync.<サブドメイン>.workers.dev
# トークンとパスフレーズを聞かれます（入力は表示されません）
sukima sync          # 今すぐ同期
sukima sync status   # 状態
sukima sync off      # この端末の同期をやめる（データは端末に残る）
```

デスクトップアプリ：設定 → 端末間の同期 で、URLとトークン、パスフレーズを入力します。接続後は、起動時・5分ごと・変更の2秒後に自動で同期します。

トークンとパスフレーズから作った鍵は、OSの資格情報ストアに保存されます（WSLなど資格情報ストアがない環境では `sukima config set secret_store file` で、データベースの隣の `secrets.json`（本人だけが読める権限）に保存）。パスフレーズ自体はどこにも保存しません。

## 中身が読めないことを確かめる

```bash
pnpm wrangler d1 execute sukima --remote --command "SELECT id, kind, updated_at, deleted, substr(ciphertext, 1, 40) FROM records LIMIT 5"
```

`ciphertext` はランダムな文字列に見え、タスク名などは出てきません。

## 何が同期されるか

- タスク、sukimaの予定、隙間の利用記録
- Googleカレンダーの予定は同期しません（各端末がGoogleと直接同期します）。sukimaの予定をGoogleカレンダーへ移した時は、ほかの端末のコピーを消すための「削除済み」の印だけを送ります

## ローカルで動かす（開発用）

```bash
cd server
echo "SYNC_TOKEN=$(openssl rand -base64 32)" > .dev.vars   # .gitignore 済み
pnpm wrangler d1 migrations apply sukima --local
pnpm wrangler dev        # http://localhost:8787
```

`http://` が使えるのは `localhost` と `127.0.0.1` だけです（トークンを平文で流さないため）。

テスト：

```bash
pnpm check   # 型チェック
pnpm test    # Workersランタイム上でのテスト（Vitest）
```

NixOS では npm が入れる workerd が動かないため、`nix develop` が nixpkgs の workerd を `MINIFLARE_WORKERD_PATH` で指定します。

## API

すべて `Authorization: Bearer <トークン>` が必要です。

| メソッド | パス | 内容 |
|---|---|---|
| `GET` | `/v1/meta` | 鍵導出のソルト・パラメータ、パスフレーズ確認用の暗号文 |
| `POST` | `/v1/meta` | 上の3つを設定する（まだ設定されていない時だけ。最初の端末が使う） |
| `POST` | `/v1/push` | レコードを送る（1回200件まで）。`(updated_at, device_id)` が保存済みより新しいものだけ採用 |
| `GET` | `/v1/pull?since={seq}&limit={n}` | `seq` より後に採用されたレコード（1回500件まで） |
