<script lang="ts">
  import { onMount } from "svelte";
  import { api, errorText, type EventForm } from "./api";
  import { offerUndo } from "./undo.svelte";

  let {
    id,
    date,
    onClose,
    onSaved,
  }: {
    /** `null` adds a new event on `date`. */
    id: string | null;
    date: string;
    onClose: () => void;
    /** After saving or deleting; the date to show. */
    onSaved: (date: string) => void;
  } = $props();

  let form = $state<EventForm | null>(null);
  let error = $state("");
  let busy = $state(false);
  let confirmDelete = $state(false);
  /** Colors offered besides the calendar's own ("" in the form). */
  const PALETTE = ["#d93f3f", "#e8833a", "#e6b422", "#3a9c5b", "#2b8a9e", "#4a5fd9", "#8e5bd0", "#7a7a7a"];

  const calendarColor = $derived(
    form?.calendars.find((c) => c.value === form?.calendar)?.color ?? "#4a90d9",
  );
  /** The palette, plus a color set elsewhere (the CLI) that is not in it. */
  const swatches = $derived(
    form?.color && !PALETTE.includes(form.color) ? [...PALETTE, form.color] : PALETTE,
  );

  /** `iso` ("YYYY-MM-DD") moved by `n` days. */
  function addDays(iso: string, n: number): string {
    const d = new Date(`${iso}T00:00:00Z`);
    d.setUTCDate(d.getUTCDate() + n);
    return d.toISOString().slice(0, 10);
  }
  const daysBetween = (a: string, b: string) =>
    Math.round((Date.parse(`${b}T00:00:00Z`) - Date.parse(`${a}T00:00:00Z`)) / 86_400_000);

  /** The start day before the last change, to move the end day along. */
  let lastDate = "";

  /** Moving the start day moves the end day too (same number of days). */
  function dateChanged() {
    if (!form || !form.date) return;
    if (lastDate) form.end_date = addDays(form.end_date, daysBetween(lastDate, form.date));
    lastDate = form.date;
    timesChanged();
  }

  /** An end before the start on the same day is the next day (23:00〜01:00);
   * an end day before the start day becomes the start day. */
  function timesChanged() {
    if (!form || !form.date || !form.end_date) return;
    if (form.end_date < form.date) form.end_date = form.date;
    if (!form.all_day && form.end_date === form.date && form.start && form.end && form.end <= form.start) {
      form.end_date = addDays(form.date, 1);
    }
  }

  function allDayChanged() {
    if (!form) return;
    // A timed event shorter than a day becomes one day, and back.
    if (form.all_day && form.end_date === addDays(form.date, 1) && form.end <= form.start) {
      form.end_date = form.date;
    }
    timesChanged();
  }

  /** "（3日間）" for an event over several days. */
  const days = $derived(form && form.date && form.end_date ? daysBetween(form.date, form.end_date) + 1 : 1);

  onMount(async () => {
    try {
      form = await api.eventForm(id, date);
      lastDate = form.date;
    } catch (e) {
      error = errorText(e);
    }
  });

  async function save(e: SubmitEvent) {
    e.preventDefault();
    if (!form) return;
    busy = true;
    try {
      const { editable: _e, read_only: _r, calendars: _c, ...input } = form;
      onSaved(await api.eventSave(input));
      onClose();
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }

  /** Made from another event: saving adds a new one. */
  let copied = $state(false);

  /** Turns the form into a new event with the same contents (also from a
   * read-only one, into a calendar that can be written). */
  function duplicate() {
    if (!form) return;
    const writable = form.calendars.some((c) => c.value === form!.calendar);
    form = {
      ...form,
      id: null,
      editable: true,
      read_only: "",
      calendar: writable ? form.calendar : (form.calendars[0]?.value ?? "sukima"),
    };
    copied = true;
    confirmDelete = false;
    error = "";
  }

  /** Asks once, then deletes; App offers 元に戻す for a few seconds. */
  async function remove() {
    if (!form?.id) return;
    if (!confirmDelete) {
      confirmDelete = true;
      return;
    }
    const { id: eventId, title, date: shown } = form;
    busy = true;
    try {
      await api.eventRemove(eventId);
      offerUndo(`「${title}」を削除しました`, async () => {
        await api.eventRestore(eventId);
        onSaved(shown);
      });
      onSaved(shown);
      onClose();
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === "Escape") onClose();
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="backdrop" role="presentation" onclick={onClose}></div>
<div class="sheet" role="dialog" aria-modal="true" aria-labelledby="event-title" tabindex="-1">
  <div class="handle"></div>
  <h2 id="event-title">
    {copied ? "予定を複製" : form?.id ? (form.editable === false ? "予定" : "予定を変更") : "予定を追加"}
  </h2>
  {#if copied}
    <p class="note copied">複製を作っています。日付などを変えて「保存」すると、新しい予定として追加します</p>
  {/if}

  {#if error}
    <p class="error" role="alert">{error}</p>
  {/if}

  {#if form}
    <form onsubmit={save}>
      <fieldset disabled={!form.editable || busy}>
        <input class="title" bind:value={form.title} placeholder="タイトル" required />
        <div class="row">
          <span class="when-label">開始</span>
          <input type="date" bind:value={form.date} onchange={dateChanged} required aria-label="開始日" />
          {#if !form.all_day}
            <input
              class="time tabular"
              type="time"
              bind:value={form.start}
              onchange={timesChanged}
              required
              aria-label="開始時刻"
            />
          {/if}
        </div>
        <div class="row">
          <span class="when-label">終了</span>
          <input
            type="date"
            bind:value={form.end_date}
            min={form.date}
            onchange={timesChanged}
            required
            aria-label="終了日"
          />
          {#if !form.all_day}
            <input
              class="time tabular"
              type="time"
              bind:value={form.end}
              onchange={timesChanged}
              required
              aria-label="終了時刻"
            />
          {/if}
        </div>
        <div class="row">
          <label class="check"
            ><input type="checkbox" bind:checked={form.all_day} onchange={allDayChanged} />終日</label
          >
          {#if days > 1}<span class="days">{days}日間</span>{/if}
        </div>
        {#if form.editable}
          <select bind:value={form.calendar} aria-label="カレンダー">
            {#each form.calendars as c (c.value)}
              <option value={c.value}>{c.name}</option>
            {/each}
          </select>
        {:else}
          <p class="note">{form.read_only}</p>
        {/if}
        <div class="colors" role="radiogroup" aria-label="色">
          <button
            type="button"
            role="radio"
            class="swatch"
            class:on={form.color === ""}
            aria-checked={form.color === ""}
            style:--c={calendarColor}
            title="カレンダーの色"
            onclick={() => form && (form.color = "")}
          >
            <span class="auto">自動</span>
          </button>
          {#each swatches as c (c)}
            <button
              type="button"
              role="radio"
              class="swatch"
              class:on={form.color === c}
              aria-checked={form.color === c}
              aria-label={c}
              style:--c={c}
              onclick={() => form && (form.color = c)}
            ></button>
          {/each}
        </div>
        <textarea bind:value={form.notes} rows="3" placeholder="メモ"></textarea>
      </fieldset>
      {#if form.editable}
        <div class="actions">
          <button class="primary" type="submit" disabled={busy}>保存</button>
          <button type="button" onclick={onClose}>やめる</button>
          {#if form.id}
            <button type="button" disabled={busy} onclick={duplicate}>複製</button>
            <button type="button" class="danger" disabled={busy} onclick={remove}>
              {confirmDelete ? "本当に削除" : "削除"}
            </button>
          {/if}
        </div>
        {#if form.calendar.startsWith("google:")}
          <p class="note">Googleカレンダーには次の同期で反映されます</p>
        {/if}
      {:else}
        <div class="actions">
          <button type="button" onclick={onClose}>閉じる</button>
          <button type="button" onclick={duplicate}>複製して自分の予定に</button>
        </div>
      {/if}
    </form>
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
  }
  fieldset {
    display: grid;
    gap: 10px;
    margin: 0;
    padding: 0;
    border: 0;
  }
  input,
  select,
  textarea {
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
  .row {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .time {
    flex: 1;
  }
  .row input[type="date"] {
    flex: 1.4;
    min-width: 0;
  }
  .when-label {
    flex: none;
    width: 2.5em;
    color: var(--muted);
    font-size: 0.85rem;
  }
  .days {
    color: var(--muted);
    font-size: 0.85rem;
  }
  .check {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .colors {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .swatch {
    width: 28px;
    height: 28px;
    border-radius: 50%;
    background: var(--c);
    box-shadow: inset 0 0 0 1px rgb(0 0 0 / 0.12);
  }
  .swatch:has(.auto) {
    width: auto;
    padding: 0 10px;
    border-radius: 14px;
    color: white;
    font-size: 0.78rem;
    font-weight: 500;
  }
  .swatch.on {
    outline: 2px solid var(--text);
    outline-offset: 2px;
  }
  .note {
    margin: 0;
    color: var(--muted);
    font-size: 0.85rem;
  }
  .error {
    padding: 8px 10px;
    border-radius: var(--radius);
    background: var(--error-bg);
    color: var(--error);
  }
  .actions {
    display: flex;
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
  .actions .danger {
    margin-left: auto;
    color: var(--danger);
  }
  .actions button:disabled {
    opacity: 0.5;
  }
</style>
