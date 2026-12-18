<script lang="ts">
  import {
    api,
    duration,
    energyLabel,
    errorText,
    placeLabel,
    type Energy,
    type GapItem,
    type SuggestView,
  } from "./api";

  let {
    gap,
    onClose,
    onChanged,
    onAddTask,
  }: {
    gap: GapItem;
    onClose: () => void;
    /** Something changed the day (a task was started or done). */
    onChanged: () => void;
    /** Add a new task; `start` is the time chosen in this sheet. */
    onAddTask: (start: string) => void;
  } = $props();

  let location = $state<"home" | "out" | undefined>(undefined);
  let energy = $state<Energy | undefined>(undefined);
  let view = $state<SuggestView | null>(null);
  let skipped = $state<string[]>([]);
  let error = $state("");
  let busy = $state(false);
  /** When "start" puts the task ("HH:MM"); follows the gap until changed. */
  let at = $state("");
  let atTouched = $state(false);

  const visible = $derived(
    view ? view.suggestions.filter((s) => !skipped.includes(s.task.id)) : [],
  );

  async function load() {
    try {
      view = await api.suggest(gap.start_at, gap.end_at, location, energy);
      if (!atTouched) at = view.start;
      error = "";
    } catch (e) {
      error = errorText(e);
    }
  }

  $effect(() => {
    // Reload when the gap or the filters change.
    void [gap, location, energy];
    load();
  });

  async function act(f: () => Promise<unknown>) {
    busy = true;
    try {
      await f();
      onChanged();
      onClose();
    } catch (e) {
      error = errorText(e);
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
<div class="sheet" role="dialog" aria-modal="true" aria-labelledby="sheet-title" tabindex="-1">
  <div class="handle"></div>
  <h2 id="sheet-title">
    {#if view}
      {view.current ? "今の隙間" : "この隙間"}
      <span class="tabular">{view.range}</span>
    {:else}
      隙間 <span class="tabular">{gap.start}〜{gap.end}</span>
    {/if}
  </h2>
  {#if view}
    <p class="left tabular">
      {view.current ? "残り" : "使える時間"}
      <strong>{duration(view.minutes)}</strong>
    </p>
  {/if}

  <label class="at">
    <span>開始</span>
    <input
      class="tabular"
      type="time"
      bind:value={at}
      oninput={() => (atTouched = true)}
      aria-label="始める時刻"
    />
    <span class="hint">「始める」でこの時刻から入れます</span>
  </label>

  <div class="filters">
    <div class="seg" role="group" aria-label="今いる場所">
      <button class:on={location === undefined} onclick={() => (location = undefined)}>どこでも</button>
      <button class:on={location === "home"} onclick={() => (location = "home")}>{placeLabel.home}</button>
      <button class:on={location === "out"} onclick={() => (location = "out")}>{placeLabel.out}</button>
    </div>
    <div class="seg" role="group" aria-label="体力">
      <button class:on={energy === undefined} onclick={() => (energy = undefined)}>体力 自動</button>
      {#each ["low", "mid", "high"] as const as level (level)}
        <button class:on={energy === level} onclick={() => (energy = level)}>{energyLabel[level]}</button>
      {/each}
    </div>
  </div>

  {#if error}
    <p class="error" role="alert">{error}</p>
  {/if}

  {#if view && visible.length === 0}
    <p class="empty">この隙間に合うタスクがありません</p>
  {/if}

  <ol class="list">
    {#each visible as s, i (s.task.id)}
      <li class="card">
        <div class="head">
          <span class="rank">{i + 1}</span>
          <span class="name">{s.task.title}</span>
          <span class="est tabular">{s.task.estimate_min}分</span>
        </div>
        <p class="reason">{s.reason}</p>
        <div class="actions">
          <button
            class="primary"
            disabled={busy}
            onclick={() => act(() => api.taskStart(s.task.id, gap.start_at, gap.end_at, at || undefined))}
          >始める</button>
          <button disabled={busy} onclick={() => act(() => api.taskDoneInGap(s.task.id, gap.start_at, gap.end_at))}>済み</button>
          <button disabled={busy} onclick={() => (skipped = [...skipped, s.task.id])}>スキップ</button>
        </div>
      </li>
    {/each}
  </ol>

  <button class="add" onclick={() => onAddTask(at || gap.start)}>＋ タスクを追加</button>
</div>

<style>
  .at {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 6px 0 4px;
    font-size: 0.85rem;
  }
  .at input {
    padding: 4px 8px;
    border: 1px solid var(--line);
    border-radius: var(--radius);
    background: var(--surface);
    color: var(--text);
    font: inherit;
  }
  .at .hint {
    color: var(--muted);
    font-size: 0.75rem;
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
  h2 {
    margin: 0;
    font-size: 1.1rem;
  }
  .left {
    margin: 2px 0 10px;
    color: var(--muted);
    font-size: 0.9rem;
  }
  .left strong {
    color: var(--gap);
  }
  .filters {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-bottom: 10px;
  }
  .seg {
    display: inline-flex;
    border: 1px solid var(--line);
    border-radius: 999px;
    overflow: hidden;
    background: var(--surface);
  }
  .seg button {
    padding: 4px 10px;
    font-size: 0.82rem;
    color: var(--muted);
  }
  .seg button.on {
    background: var(--primary);
    color: var(--on-primary);
  }
  .error {
    padding: 8px 10px;
    border-radius: var(--radius);
    background: var(--error-bg);
    color: var(--error);
  }
  .empty {
    margin: 0;
    text-align: center;
    color: var(--muted);
    padding: 12px 0 4px;
  }
  .add {
    display: block;
    width: 100%;
    margin-top: 10px;
    padding: 8px;
    border-radius: var(--radius);
    border: 1px dashed var(--line);
    color: var(--accent);
    font-weight: 500;
  }
  .list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 8px;
  }
  .card {
    padding: 10px 12px;
    border-radius: var(--radius);
    background: var(--surface);
    border: 1px solid var(--line);
  }
  .head {
    display: flex;
    align-items: baseline;
    gap: 8px;
  }
  .rank {
    color: var(--gap);
    font-weight: 500;
  }
  .name {
    flex: 1;
    font-weight: 500;
    overflow-wrap: anywhere;
  }
  .est {
    color: var(--muted);
    font-size: 0.85rem;
  }
  .reason {
    margin: 4px 0 8px;
    color: var(--muted);
    font-size: 0.85rem;
  }
  .actions {
    display: flex;
    gap: 8px;
  }
  .actions button {
    padding: 5px 14px;
    border-radius: var(--radius);
    border: 1px solid var(--line);
    font-size: 0.88rem;
  }
  .actions .primary {
    background: var(--primary);
    border-color: var(--gap);
    color: var(--on-primary);
    font-weight: 500;
  }
  .actions button:disabled {
    opacity: 0.5;
  }
</style>
