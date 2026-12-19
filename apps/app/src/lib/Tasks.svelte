<script lang="ts">
  import { onMount } from "svelte";
  import {
    api,
    energyLabel,
    errorText,
    placeLabel,
    repeatLabel,
    type Energy,
    type Place,
    type Repeat,
    type Task,
    type TaskFavorite,
    type TaskInput,
  } from "./api";
  import Favorites from "./Favorites.svelte";
  import { offerUndo } from "./undo.svelte";


  let tasks = $state<Task[]>([]);
  let error = $state("");
  let formError = $state("");
  let formOpen = $state(false);
  let editing = $state<string | null>(null);
  let showDone = $state(false);

  const blank = (): TaskInput => ({
    title: "",
    estimate_min: 15,
    place: "anywhere",
    energy: "mid",
    priority: 2,
    repeat: "never",
    notes: "",
    date: null,
    start: null,
  });
  let form = $state<TaskInput>(blank());
  let titleInput = $state<HTMLInputElement | null>(null);

  const open = $derived(tasks.filter((t) => t.status === "open"));
  const scheduled = $derived(tasks.filter((t) => t.status === "scheduled"));
  const done = $derived(tasks.filter((t) => t.status === "done" || t.status === "passed"));
  const timed = $derived(form.start !== null && form.start !== undefined);

  /** Turns the time on (today, the next full hour) or off. */
  function toggleTime(on: boolean) {
    if (!on) {
      form.date = null;
      form.start = null;
      return;
    }
    const now = new Date();
    form.date ??= now.toLocaleDateString("sv-SE");
    form.start ??= `${String(Math.min(now.getHours() + 1, 23)).padStart(2, "0")}:00`;
  }
  const minuteChoices = [5, 10, 15, 30, 45, 60];

  /** Words to find in titles and notes; empty shows every task. */
  let query = $state("");
  let searchTimer: ReturnType<typeof setTimeout> | undefined;
  const searching = $derived(query.trim() !== "");

  function searchChanged() {
    clearTimeout(searchTimer);
    searchTimer = setTimeout(load, 150);
  }

  async function load() {
    try {
      tasks = query.trim() ? await api.taskSearch(query) : await api.tasks();
    } catch (e) {
      error = errorText(e);
    }
  }

  async function run(f: () => Promise<unknown>) {
    try {
      await f();
      error = "";
      await load();
    } catch (e) {
      error = errorText(e);
    }
  }

  async function runForm(f: () => Promise<unknown>): Promise<boolean> {
    try {
      await f();
      formError = "";
      error = "";
      await load();
      return true;
    } catch (e) {
      formError = errorText(e);
      return false;
    }
  }

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    const input = { ...form, estimate_min: Number(form.estimate_min) };
    const ok = await runForm(() => (editing ? api.taskUpdate(editing, input) : api.taskAdd(input)));
    if (ok) {
      // Leave the focus alone: on a phone it would bring the keyboard back.
      titleInput?.blur();
      closeForm();
    }
  }

  function openAdd() {
    editing = null;
    form = blank();
    formError = "";
    formOpen = true;
  }

  function edit(t: Task) {
    editing = t.id;
    form = {
      title: t.title,
      estimate_min: t.estimate_min,
      place: t.place,
      energy: t.energy,
      priority: t.priority,
      repeat: t.repeat,
      notes: t.notes,
      date: t.scheduled?.date ?? null,
      start: t.scheduled?.start ?? null,
    };
    formError = "";
    formOpen = true;
  }

  /** A favorite fills the form (the notes, repeat and time stay). */
  function usePick(f: TaskFavorite) {
    form.title = f.title;
    form.estimate_min = f.estimate_min;
    form.place = f.place;
    form.energy = f.energy;
    form.priority = f.priority;
  }

  /** Adds a new task with the form's contents (without the time), and
   * leaves the one being edited as it was. */
  async function duplicate() {
    const input = { ...form, estimate_min: Number(form.estimate_min), date: null, start: null };
    if (await runForm(() => api.taskAdd(input))) closeForm();
  }

  /** Deletes at once; App offers 元に戻す for a few seconds. */
  async function remove(t: Task) {
    await run(() => api.taskRemove(t.id));
    if (editing === t.id) closeForm();
    offerUndo(`「${t.title}」を削除しました`, async () => {
      await api.taskRestore(t.id);
      await load();
    });
  }

  /** Closes the add/edit popup (returns true if it was open). */
  export function closeForm(): boolean {
    if (!formOpen) return false;
    formOpen = false;
    editing = null;
    form = blank();
    formError = "";
    return true;
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === "Escape" && formOpen) closeForm();
  }

  /** Grows the notes textarea to fit its text (up to its CSS max-height). */
  function autogrow(node: HTMLTextAreaElement, _value: string) {
    const resize = () => {
      node.style.height = "auto";
      node.style.height = `${node.scrollHeight}px`;
    };
    resize();
    return {
      update() {
        resize();
      },
    };
  }

  onMount(() => {
    load();
  });
</script>

<svelte:window onkeydown={onKey} />

<header>
  <div>
    <h1>タスク</h1>
    <p class="sub">隙間時間にやりたいこと</p>
  </div>
  <button type="button" class="add-btn" onclick={openAdd}>＋ 追加</button>
</header>

{#if error}
  <p class="error" role="alert">{error}</p>
{/if}

<div class="search">
  <input
    type="search"
    bind:value={query}
    oninput={searchChanged}
    placeholder="タスクを探す（タイトル・メモ）"
    aria-label="タスクを探す"
  />
  {#if searching}
    <button type="button" class="clear" onclick={() => ((query = ""), load())}>やめる</button>
  {/if}
</div>
{#if searching && tasks.length === 0}
  <p class="empty-search">「{query.trim()}」に合うタスクはありません</p>
{/if}

<h2 class="section">未予定</h2>
<ul class="list">
  {#each open as t (t.id)}
    {@render taskRow(t)}
  {:else}
    <li class="empty">未予定のタスクはありません</li>
  {/each}
</ul>

{#if scheduled.length > 0}
  <h2 class="section">予定済み</h2>
  <ul class="list">
    {#each scheduled as t (t.id)}
      {@render taskRow(t)}
    {/each}
  </ul>
{/if}

{#if done.length > 0}
  <button class="toggle" onclick={() => (showDone = !showDone)}>
    完了 {done.length}件 {showDone ? "▲" : "▼"}
  </button>
  {#if showDone || searching}
    <ul class="list">
      {#each done as t (t.id)}
        {@render taskRow(t)}
      {/each}
    </ul>
  {/if}
{/if}

{#if formOpen}
  <div class="backdrop" role="presentation" onclick={closeForm}></div>
  <div class="sheet" role="dialog" aria-modal="true" aria-labelledby="task-form-title" tabindex="-1">
    <div class="handle"></div>
    <div class="sheet-head">
      <h2 id="task-form-title">{editing ? "タスクを編集" : "タスクを追加"}</h2>
      <button type="button" class="close-btn" aria-label="閉じる" onclick={closeForm}>×</button>
    </div>
    {#if formError}
      <p class="error form-error" role="alert">{formError}</p>
    {/if}
    <form class="form" onsubmit={submit}>
      <input
        bind:this={titleInput}
        bind:value={form.title}
        placeholder="例：メールを返す"
        aria-label="タイトル"
        required
      />
      <Favorites
        current={() => ({
          title: form.title,
          estimate_min: Number(form.estimate_min),
          place: form.place,
          energy: form.energy,
          priority: form.priority,
        })}
        onPick={usePick}
        onError={(m) => (formError = m)}
      />
      <textarea
        class="notes-input"
        use:autogrow={form.notes}
        bind:value={form.notes}
        rows="4"
        placeholder="メモ（任意）"
        aria-label="メモ"
      ></textarea>
      <div class="row">
        <span class="label">所要</span>
        <div class="chips">
          {#each minuteChoices as m (m)}
            <button
              type="button"
              class:on={form.estimate_min === m}
              onclick={() => (form.estimate_min = m)}>{m}分</button
            >
          {/each}
          <input
            class="num tabular"
            type="number"
            min="1"
            max="1440"
            bind:value={form.estimate_min}
            aria-label="所要時間（分）"
          />
        </div>
      </div>
      <div class="row">
        <span class="label">場所</span>
        <div class="chips">
          {#each Object.entries(placeLabel) as [value, label] (value)}
            <button
              type="button"
              class:on={form.place === value}
              onclick={() => (form.place = value as Place)}>{label}</button
            >
          {/each}
        </div>
      </div>
      <div class="row">
        <span class="label">体力</span>
        <div class="chips">
          {#each Object.entries(energyLabel) as [value, label] (value)}
            <button
              type="button"
              class:on={form.energy === value}
              onclick={() => (form.energy = value as Energy)}>{label}</button
            >
          {/each}
        </div>
      </div>
      <div class="row">
        <span class="label">優先度</span>
        <div class="chips">
          {#each [1, 2, 3] as p (p)}
            <button type="button" class:on={form.priority === p} onclick={() => (form.priority = p)}
              >{p === 1 ? "高" : p === 2 ? "中" : "低"}</button
            >
          {/each}
        </div>
      </div>
      <div class="row">
        <span class="label">繰り返し</span>
        <div class="chips">
          {#each Object.entries(repeatLabel) as [value, label] (value)}
            <button
              type="button"
              class:on={form.repeat === value}
              onclick={() => (form.repeat = value as Repeat)}>{label}</button
            >
          {/each}
        </div>
      </div>
      <div class="row">
        <span class="label">時間</span>
        <div class="chips time">
          <label class="check">
            <input type="checkbox" checked={timed} onchange={(e) => toggleTime(e.currentTarget.checked)} />
            決める
          </label>
          {#if timed}
            <input class="date" type="date" bind:value={form.date} aria-label="日付" />
            <input class="clock tabular" type="time" bind:value={form.start} aria-label="開始" />
            <span class="hint">から{form.estimate_min}分</span>
          {/if}
        </div>
      </div>
      <div class="submit">
        <button type="button" class="ghost" onclick={closeForm}>やめる</button>
        {#if editing}
          <button type="button" class="ghost" onclick={duplicate}>複製して追加</button>
        {/if}
        <button type="submit" class="primary">{editing ? "保存" : "追加"}</button>
      </div>
    </form>
  </div>
{/if}

{#snippet taskRow(t: Task)}
  <li class="task" class:done={t.status === "done" || t.status === "passed"} class:editing={editing === t.id}>
    <input
      type="checkbox"
      checked={t.status === "done"}
      aria-label="完了"
      onchange={(e) => run(() => api.taskDone(t.id, e.currentTarget.checked))}
    />
    <button class="body" onclick={() => edit(t)}>
      <span class="name">{t.title}</span>
      <span class="tags tabular">
        {t.estimate_min}分・{placeLabel[t.place]}・体力{energyLabel[t.energy]}
        {#if t.priority === 1}・<b class="prio">優先</b>{/if}
        {#if t.repeat !== "never"}・{repeatLabel[t.repeat]}{/if}
      </span>
      {#if t.scheduled}
        <span class="when tabular">
          {t.scheduled.label}{#if t.status === "passed"}・時間が過ぎました{/if}
        </span>
      {/if}
      {#if t.notes}
        <span class="notes">{t.notes}</span>
      {/if}
    </button>
    {#if t.status === "passed"}
      <button class="undo" onclick={() => run(() => api.taskDone(t.id, false))}>もとに戻す</button>
    {/if}
    <button class="remove" aria-label="削除" onclick={() => remove(t)}>×</button>
  </li>
{/snippet}

<style>
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 14px 16px 6px;
  }
  .add-btn {
    flex: none;
    padding: 6px 14px;
    border-radius: 999px;
    background: var(--primary);
    color: var(--on-primary);
    font-size: 0.85rem;
    font-weight: 500;
  }
  h1 {
    margin: 0;
    font-size: 1.25rem;
  }
  .sub {
    margin: 2px 0 0;
    color: var(--muted);
    font-size: 0.85rem;
  }
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 10;
    background: rgb(0 0 0 / 0.35);
  }
  .sheet {
    position: fixed;
    z-index: 11;
    left: 50%;
    bottom: 0;
    transform: translateX(-50%);
    width: min(560px, 100%);
    max-height: 85vh;
    overflow-y: auto;
    padding: 8px 16px 20px;
    border-radius: 16px 16px 0 0;
    background: var(--bg);
    box-shadow: 0 -8px 24px rgb(0 0 0 / 0.18);
  }
  .handle {
    width: 40px;
    height: 4px;
    margin: 0 auto 10px;
    border-radius: 2px;
    background: var(--line);
  }
  .sheet-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-bottom: 10px;
  }
  .sheet-head h2 {
    margin: 0;
    font-size: 1.1rem;
  }
  .close-btn {
    width: 28px;
    height: 28px;
    border-radius: 50%;
    color: var(--muted);
    font-size: 1.2rem;
    line-height: 1;
  }
  .close-btn:hover {
    background: var(--surface);
    color: var(--text);
  }
  .form {
    display: grid;
    gap: 10px;
  }
  .form-error {
    margin: 0 0 10px;
  }
  .form > input,
  .form > textarea {
    font: inherit;
    padding: 8px 10px;
    border-radius: var(--radius);
    border: 1px solid var(--line);
    background: var(--surface);
    color: var(--text);
  }
  .form > .notes-input {
    min-height: 6em;
    max-height: 36vh;
    padding: 10px 12px;
    line-height: 1.65;
    resize: vertical;
    overflow-y: auto;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .label {
    width: 4.5em;
    flex-shrink: 0;
    color: var(--muted);
    font-size: 0.82rem;
  }
  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }
  .chips button {
    padding: 3px 10px;
    border-radius: 999px;
    border: 1px solid var(--line);
    font-size: 0.82rem;
  }
  .chips button.on {
    background: var(--primary);
    border-color: var(--gap);
    color: var(--on-primary);
  }
  .num {
    width: 4.5em;
    font: inherit;
    font-size: 0.82rem;
    padding: 2px 6px;
    border-radius: var(--radius);
    border: 1px solid var(--line);
    background: var(--surface);
    color: var(--text);
  }
  .submit {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
  .primary,
  .ghost {
    padding: 6px 18px;
    border-radius: var(--radius);
    font-weight: 500;
  }
  .primary {
    background: var(--primary);
    color: var(--on-primary);
  }
  .ghost {
    border: 1px solid var(--line);
  }
  .error {
    margin: 8px 12px;
    padding: 8px 10px;
    border-radius: var(--radius);
    background: var(--error-bg);
    color: var(--error);
  }
  .list {
    list-style: none;
    margin: 0;
    padding: 4px 12px;
  }
  .empty {
    padding: 16px;
    text-align: center;
    color: var(--muted);
  }
  .task {
    display: flex;
    align-items: center;
    gap: 10px;
    max-width: 100%;
    padding: 8px 4px;
    border-bottom: 1px solid var(--line);
  }
  .task.editing {
    background: var(--gap-bg);
  }
  .task input {
    flex: none;
    width: 18px;
    height: 18px;
    accent-color: var(--gap);
  }
  .body {
    flex: 1;
    min-width: 0;
    max-width: 100%;
    overflow: hidden;
    display: flex;
    flex-direction: column;
    align-items: stretch;
    text-align: left;
  }
  .name {
    overflow-wrap: anywhere;
  }
  .done .name {
    color: var(--muted);
    text-decoration: line-through;
  }
  .tags {
    color: var(--muted);
    font-size: 0.78rem;
    overflow-wrap: anywhere;
  }
  .notes {
    margin-top: 4px;
    padding: 4px 8px;
    max-width: 100%;
    border-left: 2px solid var(--line);
    border-radius: 0 4px 4px 0;
    background: color-mix(in srgb, var(--surface) 60%, var(--bg));
    color: var(--text);
    opacity: 0.82;
    font-size: 0.82rem;
    line-height: 1.55;
    white-space: pre-wrap;
    word-break: break-word;
    overflow-wrap: anywhere;
    display: -webkit-box;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .done .notes {
    color: var(--muted);
    opacity: 0.75;
  }
  .section {
    margin: 14px 16px 0;
    color: var(--muted);
    font-size: 0.8rem;
    font-weight: 500;
  }
  .time {
    align-items: center;
  }
  .check {
    display: flex;
    align-items: center;
    gap: 4px;
    font-size: 0.82rem;
  }
  .date,
  .clock {
    font: inherit;
    font-size: 0.82rem;
    padding: 2px 6px;
    border-radius: var(--radius);
    border: 1px solid var(--line);
    background: var(--surface);
    color: var(--text);
  }
  .hint {
    color: var(--muted);
    font-size: 0.78rem;
  }
  .when {
    color: var(--accent);
    font-size: 0.78rem;
  }
  .done .when {
    color: var(--muted);
  }
  .undo {
    flex: none;
    padding: 3px 10px;
    border-radius: 999px;
    border: 1px solid var(--line);
    font-size: 0.78rem;
    white-space: nowrap;
  }
  .prio {
    color: var(--now);
    font-weight: 500;
  }
  .remove {
    flex: none;
    width: 28px;
    height: 28px;
    border-radius: 50%;
    color: var(--muted);
    font-size: 1.1rem;
  }
  .remove:hover {
    background: var(--bg);
    color: var(--text);
  }
  .toggle {
    margin: 8px 16px;
    color: var(--muted);
    font-size: 0.85rem;
  }
  .search {
    display: flex;
    gap: 8px;
    margin: 12px 12px 0;
  }
  .search input {
    flex: 1;
    min-width: 0;
    padding: 8px 12px;
    border: 1px solid var(--line);
    border-radius: 999px;
    background: var(--surface);
    color: var(--text);
    font: inherit;
  }
  .search .clear {
    color: var(--accent);
    font-size: 0.85rem;
  }
  .empty-search {
    margin: 8px 16px 0;
    color: var(--muted);
    font-size: 0.85rem;
  }
</style>
