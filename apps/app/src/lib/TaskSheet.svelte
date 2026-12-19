<script lang="ts">
  import { onMount } from "svelte";
  import { api, duration, errorText, type Energy, type Place, type Task, type TaskFavorite } from "./api";
  import Favorites from "./Favorites.svelte";
  import { offerUndo } from "./undo.svelte";

  let {
    id,
    date,
    start: startAt,
    gap,
    onClose,
    onChanged,
  }: {
    /** A task to show, or `null` to add one on `date`. */
    id: string | null;
    date: string;
    /** When adding: the start to offer ("HH:MM"; from a gap). */
    start?: string;
    /** When adding from a gap: the gap ("HH:MM"), so the task can fill it. */
    gap?: { start: string; end: string };
    onClose: () => void;
    /** After a change; the date to show. */
    onChanged: (date: string) => void;
  } = $props();

  let task = $state<Task | null>(null);
  let error = $state("");
  let busy = $state(false);

  // Adding: a title, how long, and when.
  const minuteChoices = [5, 10, 15, 30, 45, 60];
  let title = $state("");
  let minutes = $state(15);
  // Set by a favorite (the sheet has no fields for them).
  let place = $state<Place>("anywhere");
  let energy = $state<Energy>("mid");
  let priority = $state(2);

  function usePick(f: TaskFavorite) {
    title = f.title;
    pick(f.estimate_min);
    place = f.place;
    energy = f.energy;
    priority = f.priority;
  }
  let day = $state("");
  let start = $state("");
  /** Adding with a time (on the calendar), or only to the task list. */
  let timed = $state(true);
  /** "Fill the gap": the length follows the start up to the gap's end. */
  let fill = $state(false);

  const toMin = (hm: string) => {
    const [h, m] = hm.split(":").map(Number);
    return h * 60 + m;
  };
  const toHm = (min: number) => {
    const m = ((min % 1440) + 1440) % 1440;
    return `${String(Math.floor(m / 60)).padStart(2, "0")}:${String(m % 60).padStart(2, "0")}`;
  };

  /** Minutes from the start to the end of the gap; 0 when the start is
   * outside the gap. */
  const fillMinutes = $derived.by(() => {
    if (!gap || !/^\d\d:\d\d/.test(start)) return 0;
    const length = (toMin(gap.end) - toMin(gap.start) + 1440) % 1440 || 1440;
    const offset = (toMin(start.slice(0, 5)) - toMin(gap.start) + 1440) % 1440;
    return offset < length ? length - offset : 0;
  });

  const overGapMinutes = $derived(
    gap && timed && fillMinutes > 0 ? Math.max(0, Number(minutes) - fillMinutes) : 0,
  );
  const addEndHm = $derived(
    /^\d\d:\d\d/.test(start) ? toHm(toMin(start.slice(0, 5)) + Number(minutes)) : "",
  );

  $effect(() => {
    if (fill && fillMinutes > 0) minutes = fillMinutes;
  });

  function pick(m: number) {
    fill = false;
    minutes = m;
  }

  // Changing the time of a task that is shown.
  let editDay = $state("");
  let editStart = $state("");
  let editEnd = $state("");
  let confirmRemove = $state(false);
  /** The start before the last change, to move the end along with it. */
  let lastStart = "";

  /** How long the edited time is, and whether it ends the next day. */
  const editLength = $derived.by(() => {
    if (!editStart || !editEnd) return "";
    const d = toMin(editEnd) - toMin(editStart);
    return d > 0 ? duration(d) : d < 0 ? `翌日まで・${duration(d + 1440)}` : "";
  });

  /** Moving the start moves the end too, keeping the length. */
  function startChanged() {
    if (lastStart && editStart && editEnd) {
      editEnd = toHm(toMin(editEnd) + toMin(editStart) - toMin(lastStart));
    }
    lastStart = editStart;
  }

  function fillTime(t: Task) {
    editDay = t.scheduled?.date ?? date;
    editStart = t.scheduled?.start ?? "09:00";
    editEnd = t.scheduled ? t.scheduled.end : toHm(toMin(editStart) + t.estimate_min);
    lastStart = editStart;
  }

  onMount(async () => {
    if (id === null) {
      const now = new Date();
      day = date;
      timed = true;
      start = startAt
        ? startAt
        : date === now.toLocaleDateString("sv-SE")
          ? `${String(Math.min(now.getHours() + 1, 23)).padStart(2, "0")}:00`
          : "09:00";
      return;
    }
    try {
      task = (await api.tasks()).find((t) => t.id === id) ?? null;
      if (task) fillTime(task);
      else error = "タスクが見つかりません";
    } catch (e) {
      error = errorText(e);
    }
  });

  /** Asks once, then deletes; App offers 元に戻す for a few seconds. */
  function remove() {
    if (!task) return;
    if (!confirmRemove) {
      confirmRemove = true;
      return;
    }
    const { id: taskId, title: name } = task;
    act(async () => {
      await api.taskRemove(taskId);
      offerUndo(`「${name}」を削除しました`, async () => {
        await api.taskRestore(taskId);
        onChanged(shownDate);
      });
    }, shownDate);
  }

  async function act(f: () => Promise<unknown>, shown: string) {
    busy = true;
    try {
      await f();
      onChanged(shown);
      onClose();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  function add(e: SubmitEvent) {
    e.preventDefault();
    act(
      () =>
        api.taskAdd({
          title,
          estimate_min: Number(minutes),
          place,
          energy,
          priority,
          repeat: "never",
          notes: "",
          date: timed ? day : null,
          start: timed ? start : null,
        }),
      day,
    );
  }

  const shownDate = $derived(task?.scheduled?.date ?? date);

  function move(e: SubmitEvent) {
    e.preventDefault();
    if (task) act(() => api.taskSchedule(task!.id, editDay, editStart, editEnd), editDay);
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === "Escape") onClose();
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="backdrop" role="presentation" onclick={onClose}></div>
<div class="sheet" role="dialog" aria-modal="true" aria-labelledby="task-sheet-title" tabindex="-1">
  <div class="handle"></div>
  <h2 id="task-sheet-title">{id === null ? "タスクを追加" : (task?.title ?? "タスク")}</h2>

  {#if error}
    <p class="error" role="alert">{error}</p>
  {/if}

  {#if id === null}
    <form onsubmit={add}>
      <fieldset disabled={busy}>
        <input class="title" bind:value={title} placeholder="タイトル" required />
        <Favorites
          current={() => ({ title, estimate_min: Number(minutes), place, energy, priority })}
          onPick={usePick}
          onError={(m) => (error = m)}
        />
        <div class="chips">
          {#if gap && timed && fillMinutes > 0}
            <button
              type="button"
              class="fill"
              class:on={fill}
              onclick={() => {
                fill = true;
                minutes = fillMinutes;
              }}>隙間いっぱい（{duration(fillMinutes)}）</button
            >
          {/if}
          {#each minuteChoices as m (m)}
            <button type="button" class:on={!fill && Number(minutes) === m} onclick={() => pick(m)}>{m}分</button>
          {/each}
          <input
            class="num tabular"
            type="number"
            min="1"
            max="1440"
            bind:value={minutes}
            oninput={() => (fill = false)}
            aria-label="所要時間（分）"
          />
        </div>
        <label class="check">
          <input type="checkbox" bind:checked={timed} />
          時間を決めてカレンダーに入れる
        </label>
        {#if timed}
          <div class="row">
            <input type="date" bind:value={day} required aria-label="日付" />
            <input class="tabular" type="time" bind:value={start} required aria-label="開始" />
            <span class="note">から{minutes}分{fill && gap ? `（〜${gap.end}）` : ""}</span>
          </div>
          {#if overGapMinutes > 0}
            <p class="warn tabular" role="note">
              ⚠ 隙間（〜{gap?.end}）を{duration(overGapMinutes)}過ぎます（終了予定 {addEndHm}）
            </p>
          {/if}
        {/if}
      </fieldset>
      <div class="actions">
        <button class="primary" type="submit" disabled={busy}>追加</button>
        <button type="button" onclick={onClose}>やめる</button>
      </div>
      <p class="note">場所や体力などは「タスク」画面で変えられます</p>
    </form>
  {:else if task}
    <p class="when tabular">
      {task.scheduled?.label ?? "時間は決まっていません"}
    </p>
    <p class="status">
      {#if task.status === "scheduled"}予定済み
      {:else if task.status === "done"}完了
      {:else if task.status === "passed"}時間が過ぎたので完了にしています
      {:else}未予定{/if}
    </p>
    {#if task.notes}
      <div class="notes-wrap">
        <span class="notes-label">メモ</span>
        <p class="notes">{task.notes}</p>
      </div>
    {/if}

    <form class="move" onsubmit={move}>
      <fieldset disabled={busy}>
        <div class="row">
          <input type="date" bind:value={editDay} required aria-label="日付" />
          <input
            class="tabular"
            type="time"
            bind:value={editStart}
            onchange={startChanged}
            required
            aria-label="開始"
          />
          <span>〜</span>
          <input class="tabular" type="time" bind:value={editEnd} required aria-label="終了" />
          {#if editLength}<span class="note tabular">{editLength}</span>{/if}
        </div>
        <button class="change" type="submit">{task.scheduled ? "時間を変更" : "この時間に入れる"}</button>
      </fieldset>
    </form>

    <div class="actions">
      {#if task.status === "scheduled" || task.status === "passed"}
        <button class="primary" disabled={busy} onclick={() => task && act(() => api.taskDone(task!.id, true), shownDate)}>
          完了にする
        </button>
      {/if}
      {#if task.status === "passed"}
        <button disabled={busy} onclick={() => task && act(() => api.taskDone(task!.id, false), shownDate)}>
          もとに戻す
        </button>
      {:else if task.status === "done"}
        <button disabled={busy} onclick={() => task && act(() => api.taskDone(task!.id, false), shownDate)}>
          未完了に戻す
        </button>
      {/if}
      {#if task.scheduled}
        <button disabled={busy} onclick={() => task && act(() => api.taskUnschedule(task!.id), shownDate)}>
          時間を外す
        </button>
      {/if}
      {#if confirmRemove}
        <button class="danger" disabled={busy} onclick={remove}>本当に削除</button>
      {:else}
        <button disabled={busy} onclick={remove}>削除</button>
      {/if}
      <button onclick={onClose}>閉じる</button>
    </div>
    {#if task.status === "passed"}
      <p class="note">「もとに戻す」と時間を外して未予定に戻ります</p>
    {:else if task.status === "done"}
      <p class="note">完了にしても時間はカレンダーに残ります</p>
    {/if}
  {/if}
</div>

<style>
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
  h2 {
    margin: 0 0 10px;
    font-size: 1.1rem;
    overflow-wrap: anywhere;
  }
  fieldset {
    display: grid;
    gap: 10px;
    margin: 0;
    padding: 0;
    border: 0;
  }
  input {
    padding: 8px 10px;
    border: 1px solid var(--line);
    border-radius: var(--radius);
    background: var(--surface);
    color: var(--text);
    font: inherit;
  }
  .title {
    font-size: 1.05rem;
  }
  .row,
  .chips {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .chips button {
    padding: 3px 10px;
    border-radius: 999px;
    border: 1px solid var(--line);
    font-size: 0.85rem;
  }
  .chips button.on {
    background: var(--primary);
    border-color: var(--gap);
    color: var(--on-primary);
  }
  .num {
    width: 4.5em;
    padding: 3px 6px;
  }
  .when {
    margin: 0;
    font-weight: 500;
  }
  .status,
  .note {
    margin: 4px 0 0;
    color: var(--muted);
    font-size: 0.85rem;
  }
  .notes-wrap {
    margin-top: 10px;
  }
  .notes-label {
    display: block;
    margin-bottom: 4px;
    color: var(--muted);
    font-size: 0.78rem;
  }
  .notes {
    margin: 0;
    padding: 10px 12px;
    border-radius: var(--radius);
    background: var(--surface);
    border: 1px solid var(--line);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    font-size: 0.9rem;
    line-height: 1.65;
    max-height: 32vh;
    overflow-y: auto;
    user-select: text;
  }
  .error {
    padding: 8px 10px;
    border-radius: var(--radius);
    background: var(--error-bg);
    color: var(--error);
  }
  .warn {
    margin: 0;
    padding: 6px 10px;
    border-radius: var(--radius);
    background: var(--error-bg);
    color: var(--error);
    font-size: 0.82rem;
    line-height: 1.4;
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 14px;
  }
  .actions button {
    padding: 7px 16px;
    border-radius: var(--radius);
    border: 1px solid var(--line);
  }
  .actions .primary {
    background: var(--primary);
    border-color: var(--gap);
    color: var(--on-primary);
    font-weight: 500;
  }
  .check {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 0.9rem;
  }
  .check input {
    width: 18px;
    height: 18px;
    padding: 0;
    accent-color: var(--gap);
  }
  .move {
    margin-top: 12px;
  }
  .move fieldset {
    gap: 8px;
  }
  .move input[type="time"] {
    width: 6.5em;
  }
  .change {
    justify-self: start;
    padding: 6px 14px;
    border-radius: var(--radius);
    border: 1px solid var(--accent);
    color: var(--accent);
    font-weight: 500;
  }
  .actions .danger {
    border-color: var(--danger);
    color: var(--danger);
    font-weight: 500;
  }
  .actions button:disabled {
    opacity: 0.5;
  }
</style>
