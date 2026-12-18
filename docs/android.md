# Android版の準備と使い方

Android版は、ご自身の署名鍵でAPKをビルドして導入します（このリポジトリをフォークして GitHub Actions で自動ビルドするか、ローカルでビルドします）。

> [!IMPORTANT]
> Google Cloud の Android 用 OAuth クライアントは「パッケージ名（`app.sukima`）＋署名鍵の SHA-1」の組み合わせが全プロジェクトで一意である必要があります。Android版で Google カレンダー連携を使うには、必ずご自身で作成した署名鍵を使ってビルドしてください。

## 1. 署名鍵を作る（最初に一度だけ）

Androidは、**前と同じ鍵で署名したAPKでないと上書きインストールできません**。GoogleのOAuthクライアント（下の3章）も鍵に結び付きます。CIが毎回同じ鍵で署名するように、鍵を一つ作ってフォーク先リポジトリのGitHubシークレットに入れます。

```bash
# Nix を使う場合（通常の JDK の keytool でも構いません）
nix develop .#android
keytool -genkeypair -v -keystore sukima-release.jks -alias sukima \
  -keyalg RSA -keysize 2048 -validity 10000
```

- パスワードを聞かれます（鍵のパスワードも同じにしてください。CIは同じものを使います）
- 名前などの質問は空欄のままで構いません
- `sukima-release.jks` は**リポジトリの中に置かない**でください。なくすと、アプリを一度アンインストール（＝端末のデータが消える）しないと更新できなくなります。パスワードと一緒に安全な場所に保管してください

GitHubのリポジトリ →「Settings」→「Secrets and variables」→「Actions」→「New repository secret」で2つ登録します。

| 名前 | 値 |
|---|---|
| `ANDROID_KEYSTORE_BASE64` | `base64 -w0 sukima-release.jks` の出力 |
| `ANDROID_KEYSTORE_PASSWORD` | 鍵のパスワード |

シークレットがない間、CIは毎回違う鍵のデバッグ版を作ります（試すことはできますが、更新のたびにアンインストールが必要です）。

## 2. スマホに入れる

1. GitHubの「Actions」→ 最新のCIの実行 →「Artifacts」の `sukima-android` をダウンロードして展開する（`app-universal-release.apk`）
2. スマホに送り（Googleドライブ、USBなど）、ファイルを開いてインストールする
   - 初回は「提供元不明のアプリ」の許可を求められます。送るのに使ったアプリ（ファイル、ドライブなど）に許可してください
3. ホーム画面を長押し →「ウィジェット」→「sukima」→「sukima 月」や「sukima タスク」を置く

月のウィジェットの日付を押すと、その日のタイムラインが開きます。タスクのウィジェットは、○で完了（アプリを開いた時に反映）、＋で追加、タスクを押すとアプリで開きます。ウィジェットの中身はアプリが書き出すので、入れた直後は一度アプリを開いてください。

## 3. Googleカレンダーにログインする

デスクトップ用のOAuthクライアント（`google-setup.md`）とは別に、**Android用のOAuthクライアント**を同じGoogle Cloudプロジェクトに作ります。JSONの読み込みは不要です。

1. 署名鍵のSHA-1を調べる
   ```bash
   keytool -list -v -keystore sukima-release.jks -alias sukima | grep SHA1
   ```
2. Google Cloudコンソール →「Google Auth Platform」→「クライアント」→「クライアントを作成」
   - アプリケーションの種類：**Android**
   - パッケージ名：`app.sukima`
   - SHA-1 証明書フィンガープリント：1. の値
3. スマホのsukima →「設定」→「Googleにログイン」→ Googleの画面で許可する

同意画面・スコープ・本番への切り替え（`google-setup.md` の1〜4章）はデスクトップと共通です。

Androidでは、Googleの許可はGoogle Play開発者サービスが管理し、sukimaは同期のたびに短時間だけ使えるアクセストークンをもらいます（リフレッシュトークンは端末に保存しません）。

## 4. 端末間の同期

「設定」→「端末間の同期」に、デスクトップと同じサーバーのURL・トークン・パスフレーズを入れます。トークンと鍵は、Android Keystoreの鍵で暗号化してアプリ専用の領域に保存します。

アプリを開いている間は、デスクトップと同じく起動時・変更後・5分ごとに同期します。閉じている間は同期しません（今後対応）。

## 開発者向け

```bash
nix develop .#android          # Android SDK・NDK・JDK・Rustのターゲット入りのシェル
cd apps/app
cargo tauri android build --debug --apk --target x86_64   # エミュレーター用
cargo tauri android build --apk --target aarch64          # 実機用（keystore.propertiesがあれば署名）
cargo clippy -p sukima-app -p tauri-plugin-sukima-android --target x86_64-linux-android -- -D warnings
```

- エミュレーター：`avdmanager create avd -n sukima35 -k "system-images;android-35;google_apis_playstore;x86_64" -d pixel_7` → `emulator -avd sukima35`
- ローカルでリリース版を署名するには、`apps/app/src-tauri/gen/android/keystore.properties`（gitの対象外）に `storeFile` `storePassword` `keyAlias` `keyPassword` を書く
- エミュレーターで `adb shell am force-stop` を使うと、ウィジェットのタップが効かなくなります（停止状態のアプリにはAndroidが何も届けないため）。実際の使い方では起きません
