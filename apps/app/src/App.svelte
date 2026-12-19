<script lang="ts">
  import { onMount } from "svelte";
  import { exit, onBackButtonPress } from "@tauri-apps/api/app";
  import Today from "./lib/Today.svelte";
  // Only the today screen is needed at startup; the rest load on first use.
  function lazy<T>(load: () => Promise<{ default: T }>): () => Promise<T> {
    let loaded: Promise<T> | undefined;
    return () => (loaded ??= load().then((m) => m.default));
  }
  const Month = lazy(() => import("./lib/Month.svelte"));
  const Tasks = lazy(() => import("./lib/Tasks.svelte"));
  const Review = lazy(() => import("./lib/Review.svelte"));
  const Settings = lazy(() => import("./lib/Settings.svelte"));
  const SuggestSheet = lazy(() => import("./lib/SuggestSheet.svelte"));
  const EventSheet = lazy(() => import("./lib/EventSheet.svelte"));
  const TaskSheet = lazy(() => import("./lib/TaskSheet.svelte"));
  import { api, type GapItem, type SyncStatus, type TaskLink } from "./lib/api";
  import { applyTheme } from "./lib/theme";
  import { dismissUndo, undo } from "./lib/undo.svelte";

  async function undoNow() {
    const offer = undo.offer;
    dismissUndo();
    try {
      await offer?.restore();
      redraw();
    } catch {
      // Gone meanwhile (deleted on another device): nothing to bring back.
    }
  }

  type Tab = "today" | "month" | "tasks" | "review" | "settings";
  let tab = $state<Tab>("today");
  let gap = $state<GapItem | null>(null);
  /** The day the open gap is on. */
  let gapDate = $state("");
  /** The event sheet: an event's id, or `null` to add one on `date`. */
  let eventSheet = $state<{ id: string | null; date: string } | null>(null);
  /** The task sheet: a task's id, or `null` to add one on `date` (from `start`). */
  let taskSheet = $state<{
    id: string | null;
    date: string;
    start?: string;
    gap?: { start: string; end: string };
  } | null>(null);
  /** Day to open on the today tab (from the month view); today when unset. */
  let day = $state<string | undefined>(undefined);
  let sync = $state<SyncStatus | null>(null);
  let today = $state<ReturnType<typeof Today> | null>(null);
  let month = $state<{ reload: () => Promise<void>; step: (by: -1 | 1) => void } | null>(null);
  let tasksView = $state<{ closeForm: () => boolean } | null>(null);
  let suggestSheet = $state<{ closeDetail: () => boolean } | null>(null);
  let scroller = $state<HTMLDivElement | null>(null);

  const tabs: { id: Tab; label: string }[] = [
    { id: "today", label: "日" },
    { id: "month", label: "月" },
    { id: "tasks", label: "タスク" },
    { id: "review", label: "振り返り" },
    { id: "settings", label: "設定" },
  ];

  function show(t: Tab) {
    if (t === "today") day = undefined;
    tab = t;
    scroller?.scrollTo(0, 0);
  }

  /** Shows a day on the today tab (from a widget link). */
  function openDay(d: string) {
    gap = null;
    if (tab === "today" && today) {
      today.load(d);
    } else {
      day = d;
      tab = "today";
    }
  }

  // Bumped to redraw the task list after the widget changed tasks.
  let tasksRev = $state(0);

  /** Reads the shown day and month again (other tabs read on opening). */
  function redraw() {
    today?.load();
    // The month on screen, not back to this month.
    month?.reload();
  }

  /** Tasks checked off on the widget: apply them, then redraw. */
  async function applyWidgetChecks() {
    const changed = await api.widgetChecks().catch(() => false);
    if (changed) {
      redraw();
      tasksRev++;
    }
  }

  // Back in front: sync (other devices may have changed things), but not
  // again for a quick switch back and forth.
  const RESUME_SYNC_MS = 30_000;
  let lastResumeSync = 0;

  function resumed() {
    void applyWidgetChecks();
    redraw();
    if (Date.now() - lastResumeSync > RESUME_SYNC_MS) {
      lastResumeSync = Date.now();
      api.syncNow().catch(() => {});
    }
  }

  async function openTask(link: TaskLink) {
    await applyWidgetChecks();
    gap = null;
    eventSheet = null;
    if (link.kind === "new") {
      taskSheet = null;
      show("tasks");
      return;
    }
    if (tab !== "today") show("today");
    const date = new Date().toLocaleDateString("sv-SE");
    taskSheet = { id: link.id, date };
  }

  // Pull down at the top of a screen to sync now (like a browser reload).
  const PULL_TRIGGER = 64;
  const PULL_MAX = 96;
  let pull = $state(0);
  let refreshing = $state(false);
  let pullFrom: number | null = null;
  let refreshTimer: ReturnType<typeof setTimeout> | undefined;
  let refreshStarted = 0;
  /** The spinner stays this long at least, so a quick sync is still seen. */
  const REFRESH_MIN_MS = 600;

  function refreshDone() {
    if (!refreshing) return;
    clearTimeout(refreshTimer);
    const left = REFRESH_MIN_MS - (Date.now() - refreshStarted);
    refreshTimer = setTimeout(() => (refreshing = false), Math.max(0, left));
  }

  // Swipe left / right on the day or month screen: the next / previous one.
  const SWIPE_MIN = 60;
  const SWIPE_MAX_MS = 700;
  let touchFrom: { x: number; y: number; at: number } | null = null;
  let touchLast = { x: 0, y: 0 };
  /** The page follows a sideways drag (day and month), like turning a page. */
  let drag = $state(0);
  /** Animating the page out or in (the transform has a transition). */
  let turning = $state(false);
  /** Decided once per touch: sideways (page turn) or not. */
  let sideways: boolean | null = null;
  const TURN_MS = 180;
  const swipeable = () => tab === "today" || tab === "month";

  function pullStart(e: TouchEvent) {
    // Not inside a sheet or dialog (they scroll themselves).
    const sheetOpen = Boolean(eventSheet || taskSheet || gap || document.querySelector('[role="dialog"]'));
    const t = e.touches[0];
    touchFrom = sheetOpen || e.touches.length > 1 ? null : { x: t.clientX, y: t.clientY, at: Date.now() };
    touchLast = { x: t.clientX, y: t.clientY };
    sideways = null;
    // Pulling only from the very top.
    pullFrom = (scroller?.scrollTop ?? 0) <= 0 && !sheetOpen && !refreshing ? t.clientY : null;
  }

  function pullMove(e: TouchEvent) {
    const t = e.touches[0];
    touchLast = { x: t.clientX, y: t.clientY };
    if (touchFrom && swipeable() && !turning) {
      const dx = t.clientX - touchFrom.x;
      const dy = t.clientY - touchFrom.y;
      if (sideways === null && Math.hypot(dx, dy) > 10) sideways = Math.abs(dx) > Math.abs(dy) * 1.5;
      if (sideways) drag = dx;
    }
    if (pullFrom === null || !touchFrom) return;
    const d = t.clientY - pullFrom;
    // A sideways move is a swipe, not a pull.
    const across = Math.abs(t.clientX - touchFrom.x) > Math.abs(d);
    // Resists a little, like the native gesture.
    pull = d > 0 && !across && (scroller?.scrollTop ?? 0) <= 0 ? Math.min(d * 0.5, PULL_MAX) : 0;
  }

  function pullEnd() {
    if (pullFrom !== null && pull >= PULL_TRIGGER) void refresh();
    else if (touchFrom) swiped(touchLast.x - touchFrom.x, touchLast.y - touchFrom.y, Date.now() - touchFrom.at);
    pullFrom = null;
    touchFrom = null;
    pull = 0;
    if (drag !== 0 && !turning) {
      // Not far or fast enough: the page goes back.
      turning = true;
      drag = 0;
      setTimeout(() => (turning = false), TURN_MS);
    }
  }

  /** Taken over by the system (scrolling…): neither a pull nor a swipe. */
  function touchCancel() {
    pullFrom = null;
    touchFrom = null;
    pull = 0;
    if (!turning) drag = 0;
  }

  /** A quick, mostly sideways move: left shows the next day or month. */
  function swiped(dx: number, dy: number, ms: number) {
    const width = window.innerWidth;
    const flick = Math.abs(dx) >= SWIPE_MIN && Math.abs(dx) >= Math.abs(dy) * 2 && ms <= SWIPE_MAX_MS;
    const far = sideways === true && Math.abs(dx) >= width * 0.3;
    if (!swipeable() || turning || !(flick || far)) return;
    void turn(dx < 0 ? 1 : -1);
  }

  const frame = () => new Promise((r) => requestAnimationFrame(() => r(null)));
  const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

  /** Slides the page out, loads the next one and slides it in from the
   * other side. */
  async function turn(by: -1 | 1) {
    const width = window.innerWidth;
    turning = true;
    drag = -by * width;
    await wait(TURN_MS);
    try {
      if (tab === "today") await today?.go(by);
      else if (tab === "month") await month?.step(by);
    } finally {
      turning = false;
      drag = by * width;
      await frame();
      await frame();
      turning = true;
      drag = 0;
      await wait(TURN_MS);
      turning = false;
    }
  }

  async function refresh() {
    refreshing = true;
    refreshStarted = Date.now();
    void applyWidgetChecks();
    redraw();
    // Ends with the sync's "finished" status; the timer is a fallback.
    clearTimeout(refreshTimer);
    refreshTimer = setTimeout(() => (refreshing = false), 30_000);
    await api.syncNow().catch(() => (refreshing = false));
  }

  onMount(() => {
    // The theme chosen on this device (shown from localStorage already).
    api.theme().then((t) => applyTheme(t.current), () => {});
    // Opened from the widget: after the first paint, move to that day.
    api
      .openedDay()
      .then((d) => d && openDay(d))
      .catch(() => {});
    const unlistenDay = api.onOpenDay(openDay);
    // The task widget: a task to show, or "+" to open the tasks tab.
    api
      .openedTask()
      .then((t) => t && openTask(t))
      .catch(() => {});
    const unlistenTask = api.onOpenTask(openTask);
    void applyWidgetChecks();
    const onVisible = () => {
      if (document.visibilityState === "visible") resumed();
    };
    document.addEventListener("visibilitychange", onVisible);
    // Android's back button: close what is open, then go back to today,
    // then quit. (Not available on the desktop; the error is ignored.)
    const back = onBackButtonPress(() => {
      if (eventSheet) eventSheet = null;
      else if (taskSheet) taskSheet = null;
      else if (gap) {
        if (!suggestSheet?.closeDetail()) gap = null;
      } else if (tab === "tasks" && tasksView?.closeForm()) {
        // Closed the task form popup.
      } else if (tab !== "today") show("today");
      else void exit(0);
    }).catch(() => null);
    // Background sync: redraw after each one. Only the end is looked at: the
    // start may have been sent while the page was in the background.
    const unlisten = api.onSyncStatus((s) => {
      sync = s;
      if (!s.running) {
        redraw();
        refreshDone();
      }
    });
    window.addEventListener("touchstart", pullStart, { passive: true });
    window.addEventListener("touchmove", pullMove, { passive: true });
    window.addEventListener("touchend", pullEnd);
    window.addEventListener("touchcancel", touchCancel);
    return () => {
      window.removeEventListener("touchstart", pullStart);
      window.removeEventListener("touchmove", pullMove);
      window.removeEventListener("touchend", pullEnd);
      window.removeEventListener("touchcancel", touchCancel);
      unlisten.then((f) => f());
      unlistenDay.then((f) => f());
      unlistenTask.then((f) => f());
      document.removeEventListener("visibilitychange", onVisible);
      back.then((l) => l?.unregister());
    };
  });
</script>

{#if pull > 0 || refreshing}
  <div
    class="pull"
    class:ready={pull >= PULL_TRIGGER}
    class:spinning={refreshing}
    style:top="{refreshing ? 56 : pull - 40}px"
    style:transform="rotate({refreshing ? 0 : pull * 4}deg)"
    role="status"
    aria-label={refreshing ? "同期中" : "離すと同期"}
  >
    ↻
  </div>
{/if}

<div class="viewport" bind:this={scroller}>
  <main
    class:turning
    style:transform={drag ? `translateX(${drag}px)` : undefined}
    style:opacity={drag ? Math.max(0.4, 1 - Math.abs(drag) / window.innerWidth) : undefined}
  >
    {#if tab === "today"}
      <Today
        bind:this={today}
        startDate={day}
        onScrollTop={() => scroller?.scrollTo(0, 0)}
        onGap={(g, d) => {
          gap = g;
          gapDate = d;
        }}
        onEvent={(id, date) => (eventSheet = { id, date })}
        onTask={(id, date) => (taskSheet = { id, date })}
      />
    {:else if tab === "month"}
      {#await Month() then C}
        <C
          bind:this={month}
          onDay={(d: string) => {
            day = d;
            tab = "today";
            scroller?.scrollTo(0, 0);
          }}
          onEvent={(id: string, date: string) => (eventSheet = { id, date })}
          onTask={(id: string, date: string) => (taskSheet = { id, date })}
          onGap={(g: GapItem, d: string) => {
            gap = g;
            gapDate = d;
          }}
        />
      {/await}
    {:else if tab === "tasks"}
      {#key tasksRev}
        {#await Tasks() then C}<C bind:this={tasksView} />{/await}
      {/key}
    {:else if tab === "review"}
      {#await Review() then C}<C />{/await}
    {:else}
      {#await Settings() then C}<C {sync} />{/await}
    {/if}
  </main>
</div>

{#if sync?.error && tab !== "settings"}
  <button class="sync-error" onclick={() => show("settings")}>
    Google同期：{sync.error}
  </button>
{/if}

{#if eventSheet}
  {#await EventSheet() then C}
    <C
      id={eventSheet.id}
      date={eventSheet.date}
      onClose={() => (eventSheet = null)}
      onSaved={(d: string) => today?.load(d)}
    />
  {/await}
{/if}

{#if taskSheet}
  {#await TaskSheet() then C}
    <C
      id={taskSheet.id}
      date={taskSheet.date}
      start={taskSheet.start}
      gap={taskSheet.gap}
      onClose={() => (taskSheet = null)}
      onChanged={(d: string) => today?.load(d)}
    />
  {/await}
{/if}

{#if gap}
  {#await SuggestSheet() then C}
    <C
      bind:this={suggestSheet}
      gap={gap}
      onClose={() => (gap = null)}
      onChanged={() => today?.load()}
      onAddTask={(start: string) => {
        // A popup over the today screen: the day shown stays where it is.
        if (gap) taskSheet = { id: null, date: gapDate, start, gap: { start: gap.start, end: gap.end } };
        gap = null;
      }}
    />
  {/await}
{/if}

{#if undo.offer}
  <div class="undo" role="status">
    <span class="undo-text">{undo.offer.message}</span>
    <button onclick={undoNow}>元に戻す</button>
  </div>
{/if}

<nav aria-label="画面">
  {#each tabs as t (t.id)}
    <button
      class:on={tab === t.id}
      aria-current={tab === t.id ? "page" : undefined}
      onclick={() => show(t.id)}
    >
      <span class="icon" aria-hidden="true">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">
          {#if t.id === "today"}
            <circle cx="12" cy="12" r="8.5" />
            <path d="M12 7.5V12l3 2" />
          {:else if t.id === "month"}
            <rect x="3.5" y="5" width="17" height="15.5" rx="2.5" />
            <path d="M8 3v3.5M16 3v3.5M3.5 10h17" />
            <path d="M8.5 14h1.5M14 14h1.5M8.5 17.5h1.5M14 17.5h1.5" />
          {:else if t.id === "tasks"}
            <path d="M4.5 7h1.5M9.5 7h10M4.5 12h1.5M9.5 12h10M4.5 17h1.5M9.5 17h10" />
          {:else if t.id === "review"}
            <path d="M4 19.5h16M7 19.5v-5.5M12 19.5v-11M17 19.5v-8" />
          {:else}
            <circle cx="12" cy="12" r="3" />
            <path
              d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.08a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.08a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"
            />
          {/if}
        </svg>
      </span>
      {t.label}
      {#if t.id === "settings" && sync?.running}<span class="spin" aria-label="同期中"></span>{/if}
    </button>
  {/each}
</nav>

<style>
  .pull {
    position: fixed;
    top: 0;
    left: 50%;
    /* Placed with top/margin only: any translate would swing round with the spin. */
    margin-left: -18px;
    z-index: 30;
    width: 36px;
    height: 36px;
    display: grid;
    place-items: center;
    border-radius: 50%;
    background: var(--surface);
    color: var(--muted);
    box-shadow: 0 1px 4px rgb(0 0 0 / 25%);
    font-size: 1.2rem;
    pointer-events: none;
  }
  .pull.ready,
  .pull.spinning {
    color: var(--accent);
  }
  .pull.spinning {
    animation: spin 0.9s linear infinite;
  }
  @keyframes spin {
    from {
      rotate: 0deg;
    }
    to {
      rotate: 360deg;
    }
  }
  .viewport {
    flex: 1;
    min-height: 0;
    width: 100%;
    overflow-y: auto;
    overflow-x: hidden;
    -webkit-overflow-scrolling: touch;
  }
  main {
    max-width: 640px;
    width: 100%;
    margin: 0 auto;
    min-height: 100%;
    padding-bottom: 16px;
    /* Sideways drags turn the page (handled here); the browser scrolls. */
    touch-action: pan-y;
  }
  main.turning {
    transition:
      transform 180ms ease-out,
      opacity 180ms ease-out;
  }
  @media (prefers-reduced-motion: reduce) {
    main.turning {
      transition: none;
    }
  }
  .undo {
    position: fixed;
    z-index: 40;
    left: 12px;
    right: 12px;
    bottom: calc(72px + env(safe-area-inset-bottom));
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 14px;
    border-radius: var(--radius);
    background: var(--text);
    color: var(--bg);
    box-shadow: 0 4px 16px rgb(0 0 0 / 25%);
    font-size: 0.9rem;
  }
  .undo-text {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .undo button {
    flex: none;
    color: color-mix(in srgb, var(--accent) 60%, var(--bg));
    font-weight: 600;
  }
  nav {
    flex: none;
    position: relative;
    z-index: 5;
    width: 100%;
    display: flex;
    justify-content: center;
    gap: 4px;
    padding: 6px 8px calc(6px + env(safe-area-inset-bottom));
    background: var(--surface);
    border-top: 1px solid var(--line);
  }
  nav button {
    position: relative;
    flex: 0 1 96px;
    display: flex;
    flex-direction: column;
    align-items: center;
    padding: 2px 0;
    border-radius: var(--radius);
    color: var(--muted);
    font-size: 0.75rem;
  }
  nav button.on {
    color: var(--text);
    font-weight: 500;
  }
  .icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    height: 28px;
    padding: 0 16px;
    margin-bottom: 2px;
    border-radius: 999px;
  }
  .icon svg {
    width: 20px;
    height: 20px;
    display: block;
  }
  nav button.on .icon {
    color: var(--accent);
    background: color-mix(in srgb, var(--accent) 16%, transparent);
  }
  .spin {
    position: absolute;
    top: 2px;
    right: 26px;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--gap);
    animation: pulse 1s ease-in-out infinite;
  }
  @keyframes pulse {
    50% {
      opacity: 0.2;
    }
  }
  .sync-error {
    position: fixed;
    z-index: 4;
    left: 50%;
    bottom: 64px;
    transform: translateX(-50%);
    max-width: min(600px, calc(100% - 24px));
    padding: 6px 12px;
    border-radius: var(--radius);
    background: var(--error-bg);
    color: var(--error);
    font-size: 0.8rem;
    text-align: left;
  }
</style>
