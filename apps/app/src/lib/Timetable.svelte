<script lang="ts">
  import { onMount } from "svelte";
  import { api, errorText, type TimetableInput } from "./api";

  let { onBack }: { onBack: () => void } = $props();

  const WEEKDAYS = ["月", "火", "水", "木", "金", "土"];
  const PERIODS = 6;
  /** Kept on this device only, so the form is ready for the next term. */
  const STORAGE = "sukima.timetable";

  type Saved = {
    periods: { start: string; end: string }[];
    names: string[][];
  };

  function localDate(d: Date): string {
    const p = (n: number) => String(n).padStart(2, "0");
    return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
  }

  // Common university periods (90 minutes).
  const defaults: Saved = {
    periods: [
      { start: "09:00", end: "10:30" },
      { start: "10:40", end: "12:10" },
      { start: "13:00", end: "14:30" },
      { start: "14:40", end: "16:10" },
      { start: "16:20", end: "17:50" },
      { start: "18:00", end: "19:30" },
    ],
    names: WEEKDAYS.map(() => Array(PERIODS).fill("")),
  };

  let from = $state(localDate(new Date()));
  let to = $state("");
  let periods = $state(structuredClone(defaults.periods));
  let names = $state(structuredClone(defaults.names));
  let day = $state(0);
  let error = $state("");
  let pending = $state<number | null>(null);
  let done = $state("");
  let busy = $state(false);

  onMount(() => {
    try {
      const saved = JSON.parse(localStorage.getItem(STORAGE) ?? "null") as Saved | null;
      if (saved?.periods?.length === PERIODS && saved.names?.length === WEEKDAYS.length) {
        periods = saved.periods;
        names = saved.names;
      }
    } catch {
      // A broken copy: start from the defaults.
    }
  });

  function input(): TimetableInput {
    return {
      from,
      to,
      periods,
      classes: names.flatMap((row, weekday) =>
        row.map((title, period) => ({ weekday, period, title })).filter((c) => c.title.trim()),
      ),
    };
  }

  /** A time field left: shown as "HH:MM" when it reads as a time (else
   * kept as typed, and the check says what is wrong). */
  async function tidy(p: { start: string; end: string }, key: "start" | "end") {
    const t = p[key].trim() ? await api.formatHm(p[key]).catch(() => null) : null;
    if (t) p[key] = t;
    changed();
  }

  /** Any change asks for a new count before adding. */
  function changed() {
    pending = null;
    error = "";
    done = "";
    localStorage.setItem(STORAGE, JSON.stringify({ periods, names }));
  }

  async function check() {
    if (!to) {
      error = "終了日を選んでください";
      return;
    }
    busy = true;
    try {
      pending = await api.timetableAdd(input(), true);
      error = "";
    } catch (e) {
      error = errorText(e);
    }
    busy = false;
  }

  async function add() {
    busy = true;
    try {
      const n = await api.timetableAdd(input(), false);
      done = `${n}件の授業を追加しました`;
      pending = null;
      error = "";
    } catch (e) {
      error = errorText(e);
    }
    busy = false;
  }
</script>

<header>
  <button class="back" onclick={onBack} aria-label="設定に戻る">‹</button>
  <h1>時間割の一括登録</h1>
</header>

<p class="lead">
  授業を、期間中の毎週の予定として sukima カレンダーにまとめて追加します（Googleには送りません）。追加した後は、ふつうの予定として1件ずつ直したり消したりできます。
</p>

<section>
  <h2>期間</h2>
  <div class="range">
    <input type="date" bind:value={from} onchange={changed} aria-label="開始日" />
    <span>〜</span>
    <input type="date" bind:value={to} onchange={changed} aria-label="終了日" />
  </div>
</section>

<section>
  <h2>時限の時間</h2>
  {#each periods as p, i (i)}
    <div class="period">
      <span class="no">{i + 1}限</span>
      <input
        class="hm tabular"
        autocomplete="off"
        placeholder="09:00"
        bind:value={p.start}
        onchange={() => tidy(p, "start")}
        aria-label="{i + 1}限の開始"
      />
      <span>〜</span>
      <input
        class="hm tabular"
        autocomplete="off"
        placeholder="10:30"
        bind:value={p.end}
        onchange={() => tidy(p, "end")}
        aria-label="{i + 1}限の終了"
      />
    </div>
  {/each}
</section>

<section>
  <h2>授業名</h2>
  <div class="days" role="tablist">
    {#each WEEKDAYS as w, i (w)}
      <button
        role="tab"
        aria-selected={day === i}
        class:on={day === i}
        class:filled={names[i].some((n) => n.trim())}
        onclick={() => (day = i)}>{w}</button
      >
    {/each}
  </div>
  {#each names[day] as _, i (i)}
    <label class="class">
      <span class="no">{i + 1}限<small class="tabular">{periods[i].start}</small></span>
      <input
        class="text"
        placeholder="授業名（なければ空のまま）"
        bind:value={names[day][i]}
        onchange={changed}
      />
    </label>
  {/each}
</section>

<div class="actions">
  {#if error}
    <!-- Also here: the button is far below the top of the page. -->
    <p class="error" role="alert">{error}</p>
  {/if}
  {#if pending !== null}
    <p class="confirm">{pending}件の授業を追加します。</p>
    <div class="buttons">
      <button class="primary" disabled={busy} onclick={add}>追加する</button>
      <button class="ghost" disabled={busy} onclick={() => (pending = null)}>やめる</button>
    </div>
  {:else}
    <button class="primary" disabled={busy} onclick={check}>追加する件数を確かめる</button>
  {/if}
  {#if done}<p class="done">{done}</p>{/if}
</div>

<style>
  header {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 12px 10px 4px;
  }
  h1 {
    margin: 0;
    font-size: 1.15rem;
    font-weight: 400;
  }
  .back {
    width: 36px;
    height: 36px;
    border-radius: 50%;
    font-size: 1.5rem;
    color: var(--muted);
  }
  .lead {
    margin: 4px 16px 8px;
    font-size: 0.8rem;
    color: var(--muted);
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
    font-weight: 500;
  }
  input {
    font: inherit;
    font-size: 0.9rem;
    padding: 4px 6px;
    border-radius: 6px;
    border: 1px solid var(--line);
    background: var(--bg);
    color: var(--text);
  }
  .range,
  .period {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .range input {
    flex: 1;
    min-width: 0;
  }
  .period {
    padding: 4px 0;
  }
  .no {
    width: 3.2em;
    font-size: 0.85rem;
    display: flex;
    flex-direction: column;
  }
  .no small {
    font-size: 0.68rem;
    color: var(--muted);
  }
  .hm {
    width: 4.5em;
    text-align: center;
  }
  .days {
    display: flex;
    gap: 4px;
    margin-bottom: 8px;
  }
  .days button {
    flex: 1;
    padding: 5px 0;
    border-radius: 999px;
    border: 1px solid var(--line);
    font-size: 0.85rem;
  }
  .days button.filled {
    border-color: color-mix(in srgb, var(--accent) 50%, var(--line));
  }
  .days button.on {
    background: color-mix(in srgb, var(--accent) 16%, transparent);
    border-color: var(--accent);
    color: var(--accent);
    font-weight: 500;
  }
  .class {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 0;
  }
  .text {
    flex: 1;
    min-width: 0;
  }
  .actions {
    margin: 12px 12px 24px;
  }
  .buttons {
    display: flex;
    gap: 8px;
  }
  .primary,
  .ghost {
    padding: 7px 16px;
    border-radius: var(--radius);
    font-weight: 500;
    font-size: 0.9rem;
  }
  .primary {
    background: var(--primary);
    color: var(--on-primary);
  }
  .primary:disabled {
    opacity: 0.6;
  }
  .ghost {
    border: 1px solid var(--line);
  }
  .confirm {
    margin: 0 0 8px;
    font-size: 0.9rem;
  }
  .done {
    margin: 10px 0 0;
    color: var(--gap);
    font-size: 0.9rem;
  }
  .error {
    margin: 8px 12px;
    padding: 8px 10px;
    border-radius: var(--radius);
    background: var(--error-bg);
    color: var(--error);
    font-size: 0.85rem;
  }
</style>
