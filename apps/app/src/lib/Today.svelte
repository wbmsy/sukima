<script lang="ts" module>
  // The page carries today's screen from startup; it is only right for the
  // first screen. Later ones (switching tabs back) must ask Rust again, or
  // they show what was there at startup.
  let startupViewUsed = false;
</script>

<script lang="ts">
  import { onMount, tick, untrack } from "svelte";
  import {
    api,
    duration,
    errorText,
    shiftDate,
    type EventItem,
    type GapItem,
    type GroupItem,
    type Item,
    type TaskItem,
    type TodayView,
  } from "./api";

  let {
    startDate,
    onScrollTop,
    onGap,
    onEvent,
    onTask,
  }: {
    startDate?: string;
    onScrollTop?: () => void;
    onGap?: (gap: GapItem, date: string) => void;
    /** An event was tapped (`id`), or "add" (`null`) on the shown day. */
    onEvent?: (id: string | null, date: string) => void;
    /** A task's time was tapped (`id`), or "add a task" (`null`) on the shown day. */
    onTask?: (id: string | null, date: string) => void;
  } = $props();

  // Rust puts today's screen into the page (see lib.rs), so the first frame
  // is drawn without waiting for a command.
  const initial = (window as { __SUKIMA_TODAY__?: TodayView | null }).__SUKIMA_TODAY__ ?? null;
  // The day this screen opened on; the screen is recreated to open another.
  const opened = untrack(() => startDate);
  const fromStartup = !opened && !startupViewUsed && initial !== null;
  startupViewUsed = true;
  let view = $state<TodayView | null>(fromStartup ? initial : null);
  let error = $state("");
  let date = $state<string | undefined>(undefined);
  /** Bumped by each load: only the latest one's answer is shown. */
  let loadSeq = 0;

  /** Row height grows with the duration, within readable limits. */
  function height(minutes: number): number {
    return Math.round(Math.min(260, Math.max(44, minutes * 0.9)));
  }

  /** Pixels per minute in a group: enough for its shortest event to be read. */
  function groupScale(g: GroupItem): number {
    const shortest = Math.max(15, Math.min(...g.events.map((e) => e.minutes)));
    const scale = Math.max(height(g.minutes) / g.minutes, 44 / shortest);
    return Math.min(scale, 720 / g.minutes);
  }

  function itemKey(item: Item): string {
    if (item.kind === "event" || item.kind === "task") return item.id;
    if (item.kind === "group") return `group-${item.events[0]?.id}`;
    return `gap-${item.start_at}`;
  }

  /** Shows day `d`: by default the day on screen, `null` for today. (Not
   * `undefined` for today: an `undefined` argument takes the default.) */
  export async function load(d: string | null | undefined = date) {
    // The day asked for is the day on screen from now on, so a reload started
    // meanwhile (sync, back in front, the minute timer) keeps it. An older
    // answer arriving late is dropped (e.g. a reload racing a widget tap).
    date = d ?? undefined;
    const seq = ++loadSeq;
    try {
      const next = await api.today(d ?? undefined);
      if (seq !== loadSeq) return;
      const changedDay = next.date !== view?.date;
      view = next;
      if (changedDay && next.is_today) scrollToNow();
      else if (changedDay) onScrollTop?.();
      error = "";
    } catch (e) {
      if (seq === loadSeq) error = errorText(e);
    }
  }

  /** Another day (‹ ›, and a swipe from App). */
  export async function go(days: number) {
    if (view) await load(shiftDate(view.date, days));
  }

  /** Brings the current entry into view (once, when today is first shown). */
  async function scrollToNow() {
    await tick();
    document.querySelector(".row.current")?.scrollIntoView({ block: "center" });
  }

  onMount(() => {
    const t0 = performance.now();
    if (fromStartup) {
      scrollToNow().then(async () => {
        await tick();
        // After the browser has painted the first frame.
        requestAnimationFrame(() =>
          setTimeout(() => {
            const marks = {
              script_start: Math.round(t0),
              painted: Math.round(performance.now()),
            };
            api.startupDone(marks).catch(() => {});
            // Anything that changed since Rust wrote the startup screen.
            load();
          }, 0),
        );
      });
    } else {
      load(opened);
    }
    // Keep "now" and past gaps current, and any day up to date with changes
    // made elsewhere (a local read; cheap).
    const timer = setInterval(() => load(date), 60_000);
    return () => clearInterval(timer);
  });
</script>

<header>
  <button class="nav" onclick={() => go(-1)} aria-label="前の日">‹</button>
  <div class="title">
    <h1>{view?.heading ?? ""}</h1>
    {#if view}
      <p class="sub tabular">
        {#if view.is_today}
          残りの隙間 <strong>{duration(view.free_minutes)}</strong>
        {:else}
          隙間 <strong>{duration(view.free_minutes)}</strong>
        {/if}
        <span class="window">{view.window_start}〜{view.window_end}</span>
      </p>
    {/if}
  </div>
  <button class="nav" onclick={() => go(1)} aria-label="次の日">›</button>
</header>

{#if view}
  <div class="tools">
    {#if !view.is_today}
      <button class="back" onclick={() => load(null)}>今日に戻る</button>
    {/if}
    <button class="back" onclick={() => view && onTask?.(null, view.date)}>＋ タスク</button>
    <button class="back" onclick={() => view && onEvent?.(null, view.date)}>＋ 予定</button>
  </div>
{/if}

{#if error}
  <p class="error" role="alert">{error}</p>
{/if}

{#if view}
  {#if view.all_day.length > 0}
    <ul class="all-day">
      {#each view.all_day as e (e.id)}
        <li style:--c={e.color} title={e.calendar_name}>
          <button class="chip" onclick={() => view && onEvent?.(e.id, view.date)}>
            <span class="dot"></span>{e.title}
            {#if e.when}<span class="span-when tabular">{e.when}</span>{/if}
          </button>
        </li>
      {/each}
    </ul>
  {/if}

  <ol class="timeline">
    {#each view.items as item, i (itemKey(item))}
      {@const scale = item.kind === "group" ? groupScale(item) : 0}
      <li
        class="row"
        class:current={item.current}
        style:min-height="{item.kind === 'group' ? Math.round(item.minutes * scale) + 6 : height(item.minutes)}px"
      >
        <time class="clock tabular">{item.start}</time>
        {#if item.kind === "event"}
          {@render event(item)}
        {:else if item.kind === "task"}
          {@render slot(item)}
        {:else if item.kind === "group"}
          <div class="group" role="group" aria-label="{item.start}〜{item.end}の重なっている予定">
            {#each item.events as e (e.id)}
              <div
                class="placed"
                style:left="{(e.column / item.columns) * 100}%"
                style:width="calc({100 / item.columns}% - 2px)"
                style:top="{Math.round(e.offset_min * scale)}px"
                style:height="{Math.max(40, Math.round(e.minutes * scale) - 2)}px"
              >
                {#if e.kind === "task"}{@render slot(e)}{:else}{@render event(e)}{/if}
              </div>
            {/each}
          </div>
        {:else}
          <button
            class="gap"
            class:past={item.past}
            disabled={item.past}
            onclick={() => view && onGap?.(item, view.date)}
          >
            <span class="gap-label">隙間 <strong class="tabular">{duration(item.minutes)}</strong></span>
            <span class="meta tabular"
              >{item.start}〜{item.end}{#if item.left_min != null}<span class="left">あと{duration(item.left_min)}</span
                >{/if}</span
            >
            {#if !item.past}<span class="hint">何をする？</span>{/if}
          </button>
        {/if}
        {#if item.current}<span class="now-badge">今</span>{/if}
      </li>
      {#if i === view.items.length - 1}
        <li class="row end"><time class="clock tabular">{view.end}</time></li>
      {/if}
    {/each}
  </ol>
{/if}

{#snippet event(e: EventItem)}
  <button
    class="event"
    class:now={e.current}
    style:--c={e.color}
    onclick={() => view && onEvent?.(e.id, view.date)}
  >
    <div class="event-title">{e.title}</div>
    <div class="meta tabular">
      {e.when}
      {#if e.left_min != null}<span class="left">あと{duration(e.left_min)}</span>{/if}
      {#if e.calendar_name}<span class="cal">{e.calendar_name}</span>{/if}
    </div>
  </button>
{/snippet}

{#snippet slot(t: TaskItem)}
  <button
    class="event slot"
    class:now={t.current}
    class:finished={t.status !== "scheduled"}
    onclick={() => view && onTask?.(t.id, view.date)}
  >
    <div class="event-title">
      <span class="mark" aria-hidden="true">{t.status === "scheduled" ? "□" : "☑"}</span>{t.title}
    </div>
    <div class="meta tabular">
      {t.start}〜{t.end}{#if t.left_min != null}<span class="left">あと{duration(t.left_min)}</span>{/if}<span class="cal">{t.status === "scheduled" ? "タスク" : t.status === "done" ? "完了" : "時間が過ぎました"}</span>
    </div>
  </button>
{/snippet}

<style>
  header {
    position: sticky;
    top: 0;
    z-index: 2;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 14px 12px 10px;
    background: var(--bg);
    border-bottom: 1px solid var(--line);
  }
  .title {
    flex: 1;
    text-align: center;
  }
  h1 {
    margin: 0;
    font-size: 1.25rem;
    font-weight: 400;
  }
  .sub {
    margin: 2px 0 0;
    color: var(--muted);
    font-size: 0.8rem;
  }
  .sub strong {
    color: var(--gap);
    font-weight: 500;
  }
  .window {
    margin-left: 8px;
  }
  .nav {
    width: 36px;
    height: 36px;
    border-radius: 50%;
    font-size: 1.5rem;
    line-height: 1;
    color: var(--muted);
  }
  .nav:hover {
    background: var(--surface);
    color: var(--text);
  }
  .tools {
    display: flex;
    justify-content: center;
    gap: 8px;
    margin: 10px 12px 0;
  }
  .back {
    display: block;
    padding: 4px 14px;
    border-radius: 999px;
    background: var(--surface);
    border: 1px solid var(--line);
    font-size: 0.85rem;
  }
  .error {
    margin: 12px;
    padding: 10px 12px;
    border-radius: var(--radius);
    background: var(--error-bg);
    color: var(--error);
  }

  .all-day {
    list-style: none;
    margin: 10px 12px 0;
    padding: 0;
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .all-day li {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 2px 10px;
    border-radius: 6px;
    background: color-mix(in srgb, var(--c) 22%, var(--surface));
    font-size: 0.8rem;
    font-weight: 500;
  }
  .chip {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .span-when {
    font-size: 0.7rem;
    font-weight: 400;
    color: var(--muted);
  }
  .dot {
    flex: none;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--c);
  }

  .timeline {
    list-style: none;
    margin: 0;
    padding: 12px 12px 40px;
  }
  .row {
    position: relative;
    display: grid;
    grid-template-columns: 40px 1fr;
    gap: 8px;
    padding-bottom: 4px;
  }
  .row.end {
    min-height: 0;
  }
  .clock {
    color: var(--muted);
    font-size: 0.7rem;
    padding-top: 3px;
    text-align: right;
  }

  .event {
    display: block;
    width: 100%;
    text-align: left;
    border-radius: 6px;
    /* A pale tint of the calendar color keeps any color readable. */
    background: color-mix(in srgb, var(--c) 22%, var(--surface));
    border: none;
    border-left: 3px solid var(--c);
    padding: 5px 10px;
    min-width: 0;
  }
  .group {
    position: relative;
  }
  .placed {
    position: absolute;
    display: flex;
  }
  .placed .event {
    height: 100%;
    overflow: hidden;
    padding: 3px 5px;
  }
  .placed .event-title {
    font-size: 0.75rem;
    line-height: 1.25;
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    overflow: hidden;
  }
  .placed .meta {
    font-size: 0.65rem;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .placed .cal,
  .placed .mark {
    display: none;
  }
  .slot {
    border: 1px dashed color-mix(in srgb, var(--accent) 45%, transparent);
    border-left: 3px solid var(--accent);
    background: color-mix(in srgb, var(--accent) 8%, var(--surface));
  }
  .slot.finished {
    opacity: 0.6;
  }
  .slot.finished .event-title {
    text-decoration: line-through;
  }
  .mark {
    margin-right: 4px;
    color: var(--accent);
  }
  .event-title {
    font-size: 0.875rem;
    font-weight: 500;
    line-height: 1.3;
    overflow-wrap: anywhere;
  }
  .meta {
    color: var(--muted);
    font-size: 0.72rem;
  }
  .cal {
    margin-left: 6px;
    padding-left: 6px;
    border-left: 1px solid var(--line);
  }

  .gap {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    text-align: left;
    border-radius: 6px;
    background: var(--gap-bg);
    border: 1px dashed var(--gap-line);
    padding: 5px 10px;
    color: var(--gap);
    transition: border-color 0.12s;
  }
  .gap:hover:not(:disabled) {
    border-color: var(--gap);
  }
  .gap.past {
    opacity: 0.45;
    cursor: default;
  }
  .gap-label {
    font-size: 0.875rem;
    font-weight: 500;
  }
  .hint {
    margin-top: auto;
    font-size: 0.72rem;
    opacity: 0.8;
  }

  .event.now,
  .current .gap {
    box-shadow: 0 0 0 1.5px var(--now);
  }
  /* Time left of what is happening now. */
  .left {
    margin-left: 6px;
    color: var(--now);
    font-weight: 600;
  }
  .now-badge {
    position: absolute;
    left: 0;
    top: 20px;
    padding: 0 6px;
    border-radius: 999px;
    background: var(--now);
    color: white;
    font-size: 0.62rem;
    font-weight: 500;
  }
</style>
