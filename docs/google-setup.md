# Googleカレンダー連携の準備

sukimaはGoogle Calendar APIで予定を読み書きします。そのために、自分専用の「OAuthクライアント」をGoogle Cloudで作ります。料金はかかりません。

Google Cloudコンソールの画面の名前は変わることがあります。見つからない時は、近い名前の項目を探してください。

## 1. プロジェクトを作る

1. https://console.cloud.google.com/ を開き、カレンダーを使うGoogleアカウントでログインする
2. 画面上部のプロジェクト選択 →「新しいプロジェクト」→ 名前（例：`sukima`）を付けて作成する

## 2. Google Calendar APIを有効にする

1. 「APIとサービス」→「ライブラリ」
2. 「Google Calendar API」を検索して「有効にする」

## 3. OAuth同意画面（Google Auth Platform）を設定する

1. 「Google Auth Platform」（または「APIとサービス」→「OAuth同意画面」）を開き、「開始」
2. アプリ情報：アプリ名 `sukima`、ユーザーサポートメールに自分のアドレス
3. 対象：「外部」
4. 連絡先：自分のアドレス
5. 作成したら「データアクセス」→「スコープを追加または削除」で、次の3つを追加して保存する
   - `https://www.googleapis.com/auth/calendar.calendarlist.readonly`
   - `https://www.googleapis.com/auth/calendar.events.owned`
   - `https://www.googleapis.com/auth/calendar.events.readonly`
   （一覧にない時は、下の「スコープを手動で追加」欄に貼り付ける）

## 4. 本番に切り替える

「テスト」状態のままだと、**ログインが7日で切れます**。自分用でも本番に切り替えてください。

1. 「対象」（Audience）→「アプリを公開」→「確認」
2. 公開ステータスが「本番環境」になったことを確認する

Googleの審査は受けなくて構いません。その代わり、ログイン時に「Googleはこのアプリを確認していません」と表示されます。自分で作ったアプリなので、「詳細」→「sukima（安全ではないページ）に移動」で進めます。

「アプリを公開」が押せない場合（組織アカウントの制限など）や、公開後もログインが7日で切れる場合は、Google Cloud コンソールの「対象」設定とアカウント種別を確認してください。

## 5. OAuthクライアントを作る

1. 「クライアント」→「クライアントを作成」
2. アプリケーションの種類：**デスクトップアプリ**、名前：`sukima`
3. 作成後に表示される「JSONをダウンロード」でファイルを保存する（`client_secret_….json`）

このJSONは秘密情報として扱ってください。**リポジトリの中に置かない**こと。sukimaに読み込ませた後は、OSの資格情報ストア（またはsukimaの秘密情報ファイル）に保存されるので、元のファイルは消して構いません。

## 6. sukimaでログインする

WSLなど、OSの資格情報ストアがない環境では先にこれを実行します（本人しか読めない権限のファイルに保存します）。

```bash
sukima config set secret_store file
```

ログイン：

```bash
sukima cal login --client-json ~/Downloads/client_secret_xxxx.json
```

ブラウザが開くので、Googleアカウントを選び、すべての権限を許可します。ブラウザが開かない時は、表示されたURLを自分で開いてください。

ブラウザに「接続できません」と出て進まない時は、`--manual` を付けて実行し、ログイン後のアドレスバーのURLを貼り付けます。

```bash
sukima cal login --manual
```

## 7. 確認する

```bash
sukima cal status   # 「ログインの有効期限：なし（無期限）」なら本番になっている
sukima cal ls       # 自分のGoogleカレンダーの一覧
```

有効期限が「7日」と出る場合は、4の本番切り替えができていません。切り替えた直後は反映に数時間かかることがあるので、時間をおいて `sukima cal login` をやり直してください。

## ログアウト

```bash
sukima cal logout
```

Google側の許可も取り消します。Googleアカウントの「セキュリティ」→「サードパーティ製のアプリとサービス」からも取り消せます。

## Androidの場合

Android版は、上の1〜4章（プロジェクト、API、同意画面、本番への切り替え）を共通で使い、OAuthクライアントは別に「Android」の種類で作ります。手順は `android.md` の3章にあります。
