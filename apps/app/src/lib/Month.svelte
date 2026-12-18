<script lang="ts">
  import { onMount } from "svelte";
  import { api, errorText, type GapItem, type MonthView } from "./api";
  import Week from "./Week.svelte";

  let {
    onDay,
    onEvent,
    onTask,
    onGap,
  }: {
    onDay: (date: string) => void;
    onEvent: (id: string, date: string) => void;
    onTask: (id: string, date: string) => void;
    onGap: (gap: GapItem, date: string) => void;
  } = $props();

  /** Month or week, remembered on this device. */
  const MODE_KEY = "sukima.calendar_mode";
  let mode = $state<"month" | "week">(localStorage.getItem(MODE_KEY) === "week" ? "week" : "month");
  let week = $state<Week | null>(null);
  /** The day the week view opens on. */
  let weekFrom = $state<string | undefined>(undefined);

  function setMode(m: "month" | "week") {
    if (m === mode) return;
    if (m === "week") {
      // This week when the month shown holds today, else its first week.
      const hasToday = view?.weeks.flat().some((c) => c.is_today);
      weekFrom = view && !hasToday ? `${view.year}-${String(view.month).padStart(2, "0")}-01` : undefined;
    } else {
      const shown = week?.month();
      if (shown) void load(shown.year, shown.month);
    }
    mode = m;
    localStorage.setItem(MODE_KEY, m);
  }

  let view = $state<MonthView | null>(null);
  let error = $state("");
  const weekdays = ["日", "月", "火", "水", "木", "金", "土"];

  export async function load(year?: number, month?: number) {
    try {
      view = await api.month(year, month);
      error = "";
    } catch (e) {
      error = errorText(e);
    }
  }

  /** The shown month again (after a sync or a change elsewhere). */
  export function reload() {
    if (mode === "week") return week ? week.reload() : Promise.resolve();
    return view ? load(view.year, view.month) : load();
  }

  /** The month before (-1) or after (1): ‹ ›, and a swipe from App. */
  export async function step(by: -1 | 1) {
    if (mode === "week") return week?.step(by);
    if (!view) return;
    if (by < 0) await load(view.prev_year, view.prev_month);
    else await load(view.next_year, view.next_month);
  }

  /** "45m", "2h", "2h30" — short enough for a cell. */
  function short(minutes: number): string {
    const h = Math.floor(minutes / 60);
    const m = minutes % 60;
    if (h === 0) return `${m}m`;
    return m === 0 ? `${h}h` : `${h}h${String(m).padStart(2, "0")}`;
  }

  onMount(() => {
    load();
  });
</script>

<div class="modes" role="tablist" aria-label="表示">
  <button role="tab" class:on={mode === "month"} aria-selected={mode === "month"} onclick={() => setMode("month")}
    >月</button
  >
  <button role="tab" class:on={mode === "week"} aria-selected={mode === "week"} onclick={() => setMode("week")}
    >週</button
  >
</div>

{#if mode === "week"}
  <Week bind:this={week} startDate={weekFrom} {onDay} {onEvent} {onTask} {onGap} />
{:else}
<header>
  <button class="nav" aria-label="前の月" onclick={() => step(-1)}
    >‹</button
  >
  <h1>{view?.title ?? ""}</h1>
  <button class="nav" aria-label="次の月" onclick={() => step(1)}
    >›</button
  >
</header>
{#if view && !view.weeks.flat().some((c) => c.is_today)}
  <button class="back" onclick={() => load()}>今月に戻る</button>
{/if}

{#if error}
  <p class="error" role="alert">{error}</p>
{/if}

{#if view}
  <div class="grid" role="grid" aria-label={view.title}>
    <div class="row head" role="row">
      {#each weekdays as w, i (w)}
        <div class="wd" class:sun={i === 0} class:sat={i === 6} role="columnheader">{w}</div>
      {/each}
    </div>
    {#each view.weeks as week, wi (wi)}
      <div class="row" role="row">
        {#each week as c (c.date)}
          <button
            class="cell"
            class:out={!c.in_month}
            class:today={c.is_today}
            role="gridcell"
            aria-label="{c.date} の予定"
            onclick={() => onDay(c.date)}
          >
            <span class="num tabular" class:sun={c.weekday === 0} class:sat={c.weekday === 6}
              >{c.day}</span
            >
            <span class="events">
              {#each c.events as e, i (i)}
                <span
                  class="ev {e.part}"
                  class:all-day={e.all_day || e.part !== "single"}
                  style:--c={e.color}
                  aria-hidden={e.part === "blank" || !e.label}>{e.label ? e.title : "\u00a0"}</span
                >
              {/each}
              {#if c.more > 0}<span class="more">+{c.more}</span>{/if}
            </span>
            {#if c.free_minutes > 0}
              <span class="free tabular">{short(c.free_minutes)}</span>
            {/if}
          </button>
        {/each}
      </div>
    {/each}
  </div>
  <p class="legend">右下の緑の数字は、その日の隙間の合計です</p>
{/if}
{/if}

<style>
  .modes {
    display: flex;
    width: fit-content;
    margin: 10px auto 0;
    padding: 2px;
    border-radius: 999px;
    background: var(--surface);
    border: 1px solid var(--line);
  }
  .modes button {
    padding: 3px 18px;
    border-radius: 999px;
    font-size: 0.85rem;
    color: var(--muted);
  }
  .modes button.on {
    background: var(--accent);
    color: var(--on-accent);
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 14px 12px 10px;
  }
  h1 {
    margin: 0;
    font-size: 1.25rem;
    font-weight: 400;
  }
  .nav {
    width: 36px;
    height: 36px;
    border-radius: 50%;
    font-size: 1.5rem;
    color: var(--muted);
  }
  .nav:hover {
    background: var(--surface);
    color: var(--text);
  }
  .back {
    display: block;
    margin: 0 auto 8px;
    padding: 4px 14px;
    border-radius: 999px;
    background: var(--surface);
    border: 1px solid var(--line);
    font-size: 0.85rem;
  }
  .error {
    margin: 8px 12px;
    padding: 8px 10px;
    border-radius: var(--radius);
    background: var(--error-bg);
    color: var(--error);
  }
  .grid {
    margin: 0 6px;
    border-top: 1px solid var(--line);
    border-left: 1px solid var(--line);
  }
  .row {
    display: grid;
    grid-template-columns: repeat(7, minmax(0, 1fr));
  }
  .wd {
    padding: 4px 0;
    text-align: center;
    font-size: 0.75rem;
    color: var(--muted);
    border-right: 1px solid var(--line);
    border-bottom: 1px solid var(--line);
  }
  .sun {
    color: var(--sun);
  }
  .sat {
    color: var(--sat);
  }
  .cell {
    position: relative;
    min-height: 86px;
    padding: 3px 3px 16px;
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 2px;
    text-align: left;
    background: var(--surface);
    border-right: 1px solid var(--line);
    border-bottom: 1px solid var(--line);
    overflow: hidden;
  }
  .cell:hover {
    background: var(--gap-bg);
  }
  .cell.out {
    background: var(--bg);
  }
  .cell.out .num,
  .cell.out .ev {
    opacity: 0.45;
  }
  .num {
    align-self: flex-start;
    min-width: 22px;
    padding: 0 4px;
    border-radius: 999px;
    font-size: 0.8rem;
    font-weight: 500;
    text-align: center;
  }
  .today .num {
    background: var(--accent);
    color: var(--on-accent);
  }
  .events {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
  }
  .ev {
    font-size: 0.66rem;
    line-height: 1.35;
    padding: 0 3px;
    border-radius: 3px;
    background: color-mix(in srgb, var(--c) 22%, var(--surface));
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .ev.all-day {
    background: color-mix(in srgb, var(--c) 45%, var(--surface));
  }
  /* A bar over several days runs through the cells' padding to the next day. */
  .ev.start,
  .ev.middle {
    margin-right: -3px;
    border-top-right-radius: 0;
    border-bottom-right-radius: 0;
  }
  .ev.middle,
  .ev.end {
    margin-left: -3px;
    border-top-left-radius: 0;
    border-bottom-left-radius: 0;
  }
  .ev.blank {
    visibility: hidden;
  }
  .more {
    font-size: 0.65rem;
    color: var(--muted);
  }
  .free {
    position: absolute;
    right: 3px;
    bottom: 2px;
    font-size: 0.66rem;
    font-weight: 500;
    color: var(--gap);
  }
  .legend {
    margin: 8px 12px;
    font-size: 0.75rem;
    color: var(--muted);
  }
</style>
