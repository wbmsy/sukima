<script lang="ts">
  import { onMount } from "svelte";
  import { api, errorText, type NotifySettings, type SettingsView, type SyncStatus, type ThemeView } from "./api";
  import { applyTheme } from "./theme";
  import Timetable from "./Timetable.svelte";

  let { sync }: { sync: SyncStatus | null } = $props();

  /** "7:00" or "07:00" */

  let view = $state<SettingsView | null>(null);
  /** The student page (timetable) instead of the settings list. */
  let student = $state(false);
  let error = $state("");
  let loggingIn = $state(false);
  let timeZones = $state<string[]>([]);

  /** The live sync status from events, else what the last load returned. */
  const status = $derived(sync ?? view?.google.sync ?? null);

  async function run(f: () => Promise<SettingsView>) {
    try {
      view = await f();
      error = "";
    } catch (e) {
      error = errorText(e);
    }
  }

  function set(key: string, value: string) {
    run(() => api.setSetting(key, value));
  }

  async function pickClient(e: Event) {
    const file = (e.currentTarget as HTMLInputElement).files?.[0];
    if (file) run(async () => api.googleSetClient(await file.text()));
  }

  // Connecting to a sync server: URL and token first, then the passphrase.
  let dsUrl = $state("");
  let dsToken = $state("");
  let dsPass = $state("");
  let dsPass2 = $state("");
  let dsBusy = $state(false);
  let dsCheck = $state<{ new_server: boolean; min_passphrase: number } | null>(null);

  async function devsyncCheck() {
    dsBusy = true;
    try {
      dsCheck = await api.devsyncCheck(dsUrl, dsToken);
      error = "";
    } catch (e) {
      error = errorText(e);
    }
    dsBusy = false;
  }

  async function devsyncConnect() {
    if (dsCheck?.new_server) {
      if ([...dsPass].length < dsCheck.min_passphrase) {
        error = `パスフレーズは${dsCheck.min_passphrase}文字以上にしてください`;
        return;
      }
      if (dsPass !== dsPass2) {
        error = "パスフレーズが一致しません";
        return;
      }
    }
    dsBusy = true;
    await run(() => api.devsyncConnect(dsUrl, dsToken, dsPass));
    dsBusy = false;
    if (view?.devsync.url) {
      // Do not keep secrets in memory longer than needed.
      dsToken = dsPass = dsPass2 = "";
      dsCheck = null;
    }
  }

  async function login() {
    loggingIn = true;
    await run(api.googleLogin);
    loggingIn = false;
  }

  // Refresh "last sync" and the calendar list when a sync finishes.
  let wasRunning = false;
  $effect(() => {
    const running = sync?.running ?? false;
    if (wasRunning && !running) run(api.settings);
    wasRunning = running;
  });

  let themes = $state<ThemeView | null>(null);
  let notify = $state<NotifySettings | null>(null);

  async function setNotify(gaps: boolean, tasks: boolean) {
    try {
      notify = await api.notifySet(gaps, tasks);
      error = "";
    } catch (e) {
      error = errorText(e);
      notify = await api.notifySettings().catch(() => notify);
    }
  }

  async function chooseTheme(id: string) {
    try {
      themes = await api.setTheme(id);
      applyTheme(themes.current);
    } catch (e) {
      error = errorText(e);
    }
  }

  onMount(() => {
    api.theme().then((t) => (themes = t), () => {});
    api.notifySettings().then((n) => (notify = n), () => {});
    run(api.settings);
    api.timeZones().then((names) => (timeZones = names), () => {});
  });
</script>

{#if student}
  <Timetable onBack={() => (student = false)} />
{:else}
<header>
  <h1>設定</h1>
</header>

{#if error}
  <p class="error" role="alert">{error}</p>
{/if}

{#if themes}
  <section>
    <h2>見た目</h2>
    <div class="themes" role="radiogroup" aria-label="テーマ">
      {#each themes.themes as t (t.id)}
        <button
          type="button"
          role="radio"
          class="theme"
          class:on={themes.current === t.id}
          aria-checked={themes.current === t.id}
          data-theme={t.id}
          onclick={() => chooseTheme(t.id)}
        >
          <span class="preview" aria-hidden="true">
            <span class="p-card">
              <span class="p-line"></span>
              <span class="p-gap">隙間</span>
            </span>
            <span class="p-row">
              <span class="p-dot"></span>
              <span class="p-button">追加</span>
            </span>
          </span>
          <span class="t-name">{t.name}</span>
          <span class="t-note">{t.note}</span>
        </button>
      {/each}
    </div>
    <p class="note">この端末だけの設定です。明るい・暗いは端末の設定に合わせます</p>
  </section>
{/if}

{#if notify?.available}
  <section>
    <h2>通知</h2>
    <label class="field check">
      <span>隙間が始まるとき（15分以上の隙間。おすすめのタスクも）</span>
      <input
        type="checkbox"
        checked={notify.gaps}
        onchange={(e) => notify && setNotify(e.currentTarget.checked, notify.tasks)}
      />
    </label>
    <label class="field check">
      <span>タスクの時間になったとき</span>
      <input
        type="checkbox"
        checked={notify.tasks}
        onchange={(e) => notify && setNotify(notify.gaps, e.currentTarget.checked)}
      />
    </label>
    <p class="note">この端末だけの設定です。今日と明日の分を、予定やタスクが変わるたびに入れ直します</p>
  </section>
{/if}

{#if view}
  <section>
    <h2>隙間の見つけ方</h2>
    <label class="field">
      <span>一日の始まり</span>
      <input
        class="hm tabular"
        autocomplete="off"
        placeholder="07:00"
        value={view.activity_start}
        onchange={(e) => set("activity_start", e.currentTarget.value)}
      />
    </label>
    <label class="field">
      <span>一日の終わり</span>
      <input
        class="hm tabular"
        autocomplete="off"
        placeholder="23:30"
        value={view.activity_end}
        onchange={(e) => set("activity_end", e.currentTarget.value)}
      />
    </label>
    <label class="field">
      <span>予定の前後の余裕</span>
      <span class="unit">
        <input
          type="number"
          min="0"
          max="120"
          value={view.buffer_min}
          onchange={(e) => set("buffer_min", e.currentTarget.value)}
        />分
      </span>
    </label>
    <label class="field">
      <span>これより短い隙間は無視</span>
      <span class="unit">
        <input
          type="number"
          min="0"
          max="240"
          value={view.min_gap_min}
          onchange={(e) => set("min_gap_min", e.currentTarget.value)}
        />分
      </span>
    </label>
    <label class="field">
      <span>タイムゾーン</span>
      <select class="tz" value={view.tz} onchange={(e) => set("tz", e.currentTarget.value)}>
        {#if !timeZones.includes(view.tz)}
          <option value={view.tz}>{view.tz}</option>
        {/if}
        {#each timeZones as name (name)}
          <option value={name}>{name}</option>
        {/each}
      </select>
    </label>
    <label class="field check">
      <span>終日の予定は隙間の計算に使わない</span>
      <input
        type="checkbox"
        checked={view.ignore_all_day}
        onchange={(e) => set("ignore_all_day", String(e.currentTarget.checked))}
      />
    </label>
  </section>

  <section>
    <h2>Googleカレンダー</h2>
    {#if view.google.error}
      <p class="warn">{view.google.error}</p>
    {:else if !view.google.has_client}
      <p class="note">
        最初に、Google Cloud で作ったOAuthクライアント（デスクトップアプリ）のJSONを読み込みます。作り方は
        docs/google-setup.md にあります。
      </p>
      <label class="button">
        JSONファイルを選ぶ
        <input type="file" accept=".json,application/json" onchange={pickClient} hidden />
      </label>
    {:else if !view.google.logged_in}
      <button class="primary" disabled={loggingIn} onclick={login}>
        {loggingIn
          ? view.google.play_services
            ? "Googleの確認画面で許可してください…"
            : "ブラウザでログインしてください…"
          : "Googleにログイン"}
      </button>
    {:else}
      <dl class="status">
        <dt>ログイン</dt>
        <dd>{view.google.login_at ?? "済み"}</dd>
        <dt>最後の同期</dt>
        <dd>{view.google.last_sync ?? "まだありません"}</dd>
        <dt>未送信の変更</dt>
        <dd>{view.google.pending}件</dd>
        <dt>状態</dt>
        <dd>
          {#if status?.running}
            同期中…
          {:else if status?.error}
            <span class="bad">{status.error}</span>
          {:else if status?.summary}
            {status.summary}
          {:else}
            —
          {/if}
        </dd>
      </dl>
      <div class="buttons">
        <button class="primary" disabled={status?.running} onclick={() => api.syncNow()}
          >今すぐ同期</button
        >
        <button class="ghost" onclick={() => run(api.googleLogout)}>ログアウト</button>
      </div>
      <p class="note">同期は起動時と5分ごとに自動で行います。</p>
    {/if}
  </section>

  {#if view.calendars.length > 0}
    <section>
      <h2>表示するカレンダー</h2>
      <ul class="cals">
        {#each view.calendars as c (c.id)}
          <li>
            <label>
              <input
                type="checkbox"
                checked={c.visible}
                onchange={(e) => run(() => api.setCalendarVisible(c.id, e.currentTarget.checked))}
              />
              <span class="dot" style:--c={c.color || "var(--muted)"}></span>
              <span class="name">{c.name}</span>
              {#if c.primary}<span class="tag">メイン</span>{/if}
              {#if !c.writable}<span class="tag">読み取り専用</span>{/if}
            </label>
          </li>
        {/each}
      </ul>
      <p class="note">隠したカレンダーの予定は、隙間の計算にも使いません。</p>
    </section>
  {/if}

  <section>
    <h2>新しい予定の追加先</h2>
    <select
      value={view.default_calendar}
      onchange={(e) => set("default_calendar", e.currentTarget.value)}
    >
      <option value="google">メインのGoogleカレンダー</option>
      <option value="sukima">sukima（Googleには送らない）</option>
      {#each view.calendars.filter((c) => c.writable) as c (c.id)}
        <option value={c.value}>Google：{c.name}</option>
      {/each}
    </select>
    <p class="note">Googleにログインしていない間は、sukima に入ります。</p>
  </section>

  <section>
    <h2>学生向け</h2>
    <button class="ghost" onclick={() => (student = true)}>時間割を一括登録 ›</button>
    <p class="note">1〜6限の授業名と時間を入れて、期間中の毎週の授業を sukima カレンダーにまとめて追加します。</p>
  </section>

  <section>
    <h2>端末間の同期</h2>
    {#if view.devsync.url}
      <dl class="status">
        <dt>サーバー</dt>
        <dd class="url">{view.devsync.url}</dd>
        <dt>最後の同期</dt>
        <dd>{view.devsync.last_sync ?? "まだありません"}</dd>
        <dt>未送信の変更</dt>
        <dd>{view.devsync.pending}件</dd>
        <dt>状態</dt>
        <dd>
          {#if status?.running}
            同期中…
          {:else if status?.error}
            <span class="bad">{status.error}</span>
          {:else if status?.summary}
            {status.summary}
          {:else}
            —
          {/if}
        </dd>
      </dl>
      <div class="buttons">
        <button class="primary" disabled={status?.running} onclick={() => api.syncNow()}
          >今すぐ同期</button
        >
        <button class="ghost" onclick={() => run(api.devsyncOff)}>この端末の同期をやめる</button>
      </div>
      <p class="note">
        タスク・sukimaの予定・振り返りの記録を、パスフレーズで暗号化してから送ります。サーバーには中身が読めない形でしか残りません。
      </p>
    {:else}
      <p class="note">
        自分で用意した同期サーバー（server/README.md）のURLとトークンを入力します。
      </p>
      <label class="field stack">
        <span>サーバーのURL</span>
        <input
          class="text"
          type="url"
          placeholder="https://sukima-sync.○○.workers.dev"
          bind:value={dsUrl}
          disabled={dsBusy}
        />
      </label>
      <label class="field stack">
        <span>トークン</span>
        <input class="text" type="password" bind:value={dsToken} disabled={dsBusy} />
      </label>
      {#if dsCheck}
        {#if dsCheck.new_server}
          <p class="warn">
            このサーバーは初めて使われます。パスフレーズを決めてください（{dsCheck.min_passphrase}文字以上）。<b
              >忘れると同期したデータは復元できません。</b
            >どこかに控えてください。
          </p>
        {/if}
        <label class="field stack">
          <span>{dsCheck.new_server ? "パスフレーズ" : "パスフレーズ（ほかの端末で決めたもの）"}</span>
          <input class="text" type="password" bind:value={dsPass} disabled={dsBusy} />
        </label>
        {#if dsCheck.new_server}
          <label class="field stack">
            <span>もう一度</span>
            <input class="text" type="password" bind:value={dsPass2} disabled={dsBusy} />
          </label>
        {/if}
        <div class="buttons">
          <button class="primary" disabled={dsBusy || !dsPass} onclick={devsyncConnect}>
            {dsBusy ? "鍵を作っています…" : "接続する"}
          </button>
          <button class="ghost" disabled={dsBusy} onclick={() => (dsCheck = null)}>戻る</button>
        </div>
      {:else}
        <div class="buttons">
          <button class="primary" disabled={dsBusy || !dsUrl || !dsToken} onclick={devsyncCheck}>
            {dsBusy ? "確認しています…" : "次へ"}
          </button>
        </div>
      {/if}
    {/if}
  </section>
{/if}
{/if}

<style>
  header {
    padding: 14px 16px 6px;
  }
  h1 {
    margin: 0;
    font-size: 1.25rem;
  }
  section {
    margin: 10px 12px;
    padding: 12px 14px;
    border-radius: var(--radius);
    background: var(--surface);
    border: 1px solid var(--line);
  }
  h2 {
    margin: 0 0 8px;
    font-size: 0.95rem;
  }
  .field {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 6px 0;
    border-bottom: 1px solid var(--line);
    font-size: 0.9rem;
  }
  .field:last-child {
    border-bottom: none;
  }
  .hm,
  input[type="number"],
  select {
    font: inherit;
    font-size: 0.9rem;
    padding: 3px 6px;
    border-radius: 6px;
    border: 1px solid var(--line);
    background: var(--bg);
    color: var(--text);
  }
  .tz {
    min-width: 0;
    max-width: 12em;
  }
  .hm {
    width: 4.5em;
    text-align: center;
  }
  .stack {
    flex-direction: column;
    align-items: stretch;
    gap: 4px;
    border-bottom: none;
  }
  .text {
    font: inherit;
    font-size: 0.9rem;
    padding: 5px 8px;
    border-radius: 6px;
    border: 1px solid var(--line);
    background: var(--bg);
    color: var(--text);
  }
  .url {
    overflow-wrap: anywhere;
  }
  input[type="number"] {
    width: 4.5em;
    margin-right: 4px;
  }
  input[type="checkbox"] {
    width: 18px;
    height: 18px;
    accent-color: var(--gap);
  }
  select {
    width: 100%;
  }
  .note {
    margin: 6px 0 0;
    font-size: 0.8rem;
    color: var(--muted);
  }
  .warn,
  .error {
    padding: 8px 10px;
    border-radius: var(--radius);
    background: var(--error-bg);
    color: var(--error);
    font-size: 0.85rem;
  }
  .error {
    margin: 8px 12px;
  }
  .bad {
    color: var(--danger);
  }
  .primary,
  .ghost,
  .button {
    display: inline-block;
    padding: 6px 16px;
    border-radius: var(--radius);
    font-weight: 500;
    font-size: 0.9rem;
    cursor: pointer;
  }
  .primary,
  .button {
    background: var(--primary);
    color: var(--on-primary);
  }
  .primary:disabled {
    opacity: 0.6;
  }
  .ghost {
    border: 1px solid var(--line);
  }
  .buttons {
    display: flex;
    gap: 8px;
    margin-top: 10px;
  }
  .status {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 4px 12px;
    margin: 0;
    font-size: 0.88rem;
  }
  .status dt {
    color: var(--muted);
  }
  .status dd {
    margin: 0;
  }
  .cals {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .cals label {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 5px 0;
    font-size: 0.9rem;
    cursor: pointer;
  }
  .dot {
    width: 10px;
    height: 10px;
    border-radius: 50%;
    background: var(--c);
    flex-shrink: 0;
  }
  .name {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .tag {
    font-size: 0.7rem;
    padding: 0 6px;
    border-radius: 999px;
    border: 1px solid var(--line);
    color: var(--muted);
  }
  .themes {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(140px, 1fr));
    gap: 10px;
  }
  /* Each card shows its own theme (data-theme gives it the colors). */
  .theme {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 8px;
    border: 1px solid var(--line);
    border-radius: var(--radius);
    background: var(--bg);
    color: var(--text);
    text-align: left;
  }
  .theme.on {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
  .preview {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 8px;
    border-radius: var(--radius);
    background: var(--bg);
  }
  .p-card {
    display: flex;
    flex-direction: column;
    gap: 5px;
    padding: 6px;
    border-radius: calc(var(--radius) - 2px);
    background: var(--surface);
    border: 1px solid var(--line);
  }
  .p-line {
    height: 6px;
    width: 70%;
    border-radius: 3px;
    background: var(--muted);
    opacity: 0.5;
  }
  .p-gap {
    padding: 2px 6px;
    border: 1px dashed var(--gap-line);
    border-radius: 4px;
    background: var(--gap-bg);
    color: var(--gap);
    font-size: 0.7rem;
    font-weight: 600;
  }
  .p-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  .p-dot {
    width: 14px;
    height: 14px;
    border-radius: 50%;
    background: var(--accent);
  }
  .p-button {
    padding: 2px 10px;
    border-radius: 999px;
    background: var(--primary);
    color: var(--on-primary);
    font-size: 0.7rem;
  }
  .t-name {
    font-family: var(--font-heading);
    font-weight: 600;
  }
  .t-note {
    font-size: 0.72rem;
    color: var(--muted);
  }
</style>
