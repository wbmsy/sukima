<script lang="ts">
  import { onMount } from "svelte";
  import { api, errorText, type GapItem, type WeekView } from "./api";

  let {
    startDate,
    onDay,
    onEvent,
    onTask,
    onGap,
  }: {
    /** Any day of the week to show first (this week when omitted). */
    startDate?: string;
    onDay: (date: string) => void;
    onEvent: (id: string, date: string) => void;
    onTask: (id: string, date: string) => void;
    onGap: (gap: GapItem, date: string) => void;
  } = $props();

  let view = $state<WeekView | null>(null);
  let error = $state("");
  const weekdays = ["日", "月", "火", "水", "木", "金", "土"];
  /** Pixels per minute of the scale. */
  const PX = 0.9;

  export async function load(date?: string) {
    try {
      view = await api.week(date);
      error = "";
    } catch (e) {
      error = errorText(e);
    }
  }

  /** The shown week again (after a sync or a change elsewhere). */
  export function reload() {
    return load(view?.start);
  }

  /** The week before (-1) or after (1): ‹ ›, and a swipe from App. */
  export async function step(by: -1 | 1) {
    if (view) await load(by < 0 ? view.prev : view.next);
  }

  /** The month to show when switching to the month view. */
  export function month(): { year: number; month: number } | null {
    return view ? { year: view.year, month: view.month } : null;
  }

  /** "45分", "2h", "2h30" — short enough for a narrow column. */
  function short(minutes: number): string {
    const h = Math.floor(minutes / 60);
    const m = minutes % 60;
    if (h === 0) return `${m}分`;
    return m === 0 ? `${h}h` : `${h}h${m}`;
  }

  onMount(() => {
    load(startDate);
  });
</script>

<header>
  <button class="nav" aria-label="前の週" onclick={() => step(-1)}>‹</button>
  <h1>{view?.title ?? ""}</h1>
  <button class="nav" aria-label="次の週" onclick={() => step(1)}>›</button>
</header>
{#if view && !view.has_today}
  <button class="back" onclick={() => load()}>今週に戻る</button>
{/if}

{#if error}
  <p class="error" role="alert">{error}</p>
{/if}

{#if view}
  <div class="week">
    <div class="head">
      <div class="corner"></div>
      {#each view.days as d (d.date)}
        <button class="day" class:today={d.is_today} onclick={() => onDay(d.date)} aria-label="{d.date} を開く">
          <span class="wd" class:sun={d.weekday === 0} class:sat={d.weekday === 6}>{weekdays[d.weekday]}</span>
          <span class="num tabular">{d.day}</span>
          {#if d.free_minutes > 0}<span class="free tabular">{short(d.free_minutes)}</span>{/if}
        </button>
      {/each}
      {#if view.days.some((d) => d.all_day.length > 0)}
        <div class="corner"></div>
        {#each view.days as d (d.date)}
          <div class="all-day">
            {#each d.all_day as e, i (i)}
              <span class="bar {e.part}" style:--c={e.color} aria-hidden={e.part === "blank" || !e.label}
                >{e.label ? e.title : " "}</span
              >
            {/each}
          </div>
        {/each}
      {/if}
    </div>

    <div class="body" style:height="{view.length_min * PX}px">
      <div class="hours">
        {#each view.hours as h (h.top)}
          <span class="hour tabular" style:top="{h.top * PX}px">{h.label}</span>
        {/each}
      </div>
      {#each view.days as d (d.date)}
        <div class="col" class:today={d.is_today} style:--hour="{60 * PX}px">
          {#each d.gaps as g (g.top)}
            <button
              class="gap"
              class:past={g.gap.past}
              style:top="{g.top * PX}px"
              style:height="{g.height * PX}px"
              aria-label="隙間 {g.gap.start}〜{g.gap.end}"
              onclick={() => onGap(g.gap, d.date)}
            >
              {#if g.height * PX >= 22}<span class="tabular">{short(g.gap.minutes)}</span>{/if}
            </button>
          {/each}
          {#each d.blocks as b (b.id)}
            <button
              class="block {b.kind}"
              class:done={b.done}
              style:--c={b.color || "var(--accent)"}
              style:top="{b.top * PX}px"
              style:height="{Math.max(b.height * PX, 14)}px"
              style:left="{(b.column / b.columns) * 100}%"
              style:width="{100 / b.columns}%"
              aria-label="{b.title} {b.range}"
              onclick={() => (b.kind === "task" ? onTask(b.id, d.date) : onEvent(b.id, d.date))}
            >
              {b.title}
            </button>
          {/each}
          {#if d.is_today && view.now_top != null}
            <div class="now" style:top="{view.now_top * PX}px"></div>
          {/if}
        </div>
      {/each}
    </div>
  </div>
  <p class="legend">緑の枠は隙間（タップで何をするか選べます）。日付の下の数字は、その日の隙間の合計です</p>
{/if}

<style>
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 14px 12px 10px;
  }
  h1 {
    margin: 0;
    font-size: 1.1rem;
    font-weight: 400;
  }
  .nav {
    width: 36px;
    height: 36px;
    border-radius: 50%;
    font-size: 1.5rem;
    color: var(--muted);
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
  .week {
    margin: 0 4px;
    --time: 22px;
  }
  .head,
  .body {
    display: grid;
    grid-template-columns: var(--time) repeat(7, minmax(0, 1fr));
  }
  .head {
    position: sticky;
    top: 0;
    z-index: 3;
    background: var(--bg);
    border-bottom: 1px solid var(--line);
  }
  .day {
    display: flex;
    flex-direction: column;
    align-items: center;
    padding: 4px 0 3px;
    border-radius: var(--radius);
  }
  .wd {
    font-size: 0.68rem;
    color: var(--muted);
  }
  .sun {
    color: var(--sun);
  }
  .sat {
    color: var(--sat);
  }
  .num {
    min-width: 24px;
    padding: 0 4px;
    border-radius: 999px;
    font-size: 0.9rem;
    font-weight: 500;
    text-align: center;
  }
  .day.today .num {
    background: var(--accent);
    color: var(--on-accent);
  }
  .free {
    font-size: 0.6rem;
    font-weight: 500;
    color: var(--gap);
  }
  .all-day {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
    padding: 1px 1px 3px;
  }
  .bar {
    font-size: 0.6rem;
    line-height: 1.4;
    padding: 0 2px;
    border-radius: 3px;
    background: color-mix(in srgb, var(--c) 45%, var(--surface));
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  /* A bar over several days runs on into the next day. */
  .bar.start,
  .bar.middle {
    margin-right: -1px;
    border-top-right-radius: 0;
    border-bottom-right-radius: 0;
    overflow: visible;
  }
  .bar.middle,
  .bar.end {
    margin-left: -1px;
    border-top-left-radius: 0;
    border-bottom-left-radius: 0;
  }
  .bar.blank {
    visibility: hidden;
  }
  .body {
    position: relative;
    margin-top: 4px;
  }
  .hours {
    position: relative;
  }
  .hour {
    position: absolute;
    right: 3px;
    transform: translateY(-50%);
    font-size: 0.6rem;
    color: var(--muted);
  }
  .hour:first-child {
    transform: none;
  }
  .col {
    position: relative;
    border-left: 1px solid var(--line);
    /* A faint line every hour. */
    background-image: linear-gradient(to bottom, var(--line) 1px, transparent 1px);
    background-size: 100% var(--hour);
  }
  .col.today {
    background-color: color-mix(in srgb, var(--accent) 5%, transparent);
  }
  .gap {
    position: absolute;
    left: 1px;
    right: 1px;
    display: flex;
    align-items: flex-start;
    justify-content: center;
    padding-top: 2px;
    border-radius: 3px;
    background: var(--gap-bg);
    border: 1px dashed var(--gap-line);
    color: var(--gap);
    font-size: 0.58rem;
    font-weight: 500;
    overflow: hidden;
  }
  .gap.past {
    opacity: 0.45;
  }
  .block {
    position: absolute;
    z-index: 1;
    display: flex;
    flex-direction: column;
    justify-content: flex-start;
    align-items: stretch;
    padding: 1px 2px;
    border-radius: 3px;
    /* A pale tint of the calendar color keeps any color readable. */
    background: color-mix(in srgb, var(--c) 28%, var(--surface));
    border-left: 2px solid var(--c);
    box-shadow: 0 0 0 1px var(--bg);
    font-size: 0.58rem;
    line-height: 1.2;
    text-align: left;
    overflow: hidden;
    overflow-wrap: anywhere;
  }
  .block.task {
    border: 1px dashed color-mix(in srgb, var(--accent) 45%, transparent);
    border-left: 2px solid var(--accent);
    background: color-mix(in srgb, var(--accent) 10%, var(--surface));
  }
  .block.done {
    opacity: 0.55;
    text-decoration: line-through;
  }
  .now {
    position: absolute;
    left: -1px;
    right: 0;
    z-index: 2;
    height: 2px;
    background: var(--now);
    pointer-events: none;
  }
  .now::before {
    content: "";
    position: absolute;
    left: -3px;
    top: -3px;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--now);
  }
  .legend {
    margin: 8px 12px;
    font-size: 0.75rem;
    color: var(--muted);
  }
</style>
