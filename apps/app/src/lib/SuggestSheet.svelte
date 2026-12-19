<script lang="ts">
  import {
    api,
    duration,
    energyLabel,
    errorText,
    placeLabel,
    repeatLabel,
    type Energy,
    type GapItem,
    type Suggestion,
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
  let detail = $state<Suggestion | null>(null);
  let error = $state("");
  let busy = $state(false);
  /** When "start" puts the task ("HH:MM"); follows the gap until changed. */
  let at = $state("");
  let atTouched = $state(false);

  const visible = $derived(
    view ? view.suggestions.filter((s) => !skipped.includes(s.task.id)) : [],
  );

  const toMin = (hm: string) => {
    const [h, m] = hm.split(":").map(Number);
    return h * 60 + m;
  };
  const toHm = (min: number) => {
    const m = ((min % 1440) + 1440) % 1440;
    return `${String(Math.floor(m / 60)).padStart(2, "0")}:${String(m % 60).padStart(2, "0")}`;
  };
  /** Normalized "HH:MM" for the chosen start time (or the gap's start). */
  const startHm = $derived(/^\d\d:\d\d/.test(at) ? at.slice(0, 5) : (view?.start ?? gap.start));
  const remainingFromAt = $derived.by(() => {
    const length = (toMin(gap.end) - toMin(gap.start) + 1440) % 1440 || 1440;
    const offset = (toMin(startHm) - toMin(gap.start) + 1440) % 1440;
    return offset < length ? length - offset : 0;
  });
  function overMinutes(estimateMin: number): number {
    return remainingFromAt > 0 ? Math.max(0, estimateMin - remainingFromAt) : 0;
  }
  function endClock(estimateMin: number): string {
    return toHm(toMin(startHm) + estimateMin);
  }
  const allOverflow = $derived(
    visible.length > 0 && visible.every((s) => overMinutes(s.task.estimate_min) > 0),
  );

  const priorityLabel = (p: number) => (p === 1 ? "高" : p === 2 ? "中" : "低");

  /** Closes the task detail popup first (used by Android's back button). */
  export function closeDetail(): boolean {
    if (!detail) return false;
    detail = null;
    return true;
  }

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
    if (e.key !== "Escape") return;
    if (detail) detail = null;
    else onClose();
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
    <p class="empty">追加できる未予定のタスクがありません</p>
  {:else if allOverflow}
    <p class="empty-note">この隙間に収まるタスクはありません（隙間を過ぎるタスクも追加できます）</p>
  {/if}

  <ol class="list">
    {#each visible as s, i (s.task.id)}
      {@const over = overMinutes(s.task.estimate_min)}
      <li class="card" class:over={over > 0}>
        <button type="button" class="card-body" onclick={() => (detail = s)}>
          <div class="head">
            <span class="rank">{i + 1}</span>
            <span class="name">{s.task.title}</span>
            <span class="est tabular">{s.task.estimate_min}分</span>
          </div>
          <p class="reason">{s.reason}</p>
          {#if over > 0}
            <p class="warn tabular" role="note">
              ⚠ 隙間（〜{gap.end}）を{duration(over)}過ぎます（終了予定 {endClock(s.task.estimate_min)}）
            </p>
          {/if}
        </button>
        <div class="actions">
          <button
            class="primary"
            disabled={busy}
            onclick={() => act(() => api.taskStart(s.task.id, gap.start_at, gap.end_at, at ? startHm : undefined))}
          >始める</button>
          <button disabled={busy} onclick={() => act(() => api.taskDoneInGap(s.task.id, gap.start_at, gap.end_at))}>済み</button>
          <button disabled={busy} onclick={() => (skipped = [...skipped, s.task.id])}>スキップ</button>
        </div>
      </li>
    {/each}
  </ol>

  <button class="add" onclick={() => onAddTask(startHm || gap.start)}>＋ タスクを追加</button>
</div>

{#if detail}
  {@const task = detail.task}
  {@const detailOver = overMinutes(task.estimate_min)}
  <div class="detail-backdrop" role="presentation" onclick={() => (detail = null)}></div>
  <div class="detail" role="dialog" aria-modal="true" aria-labelledby="suggest-detail-title" tabindex="-1">
    <div class="detail-head">
      <h3 id="suggest-detail-title">{task.title}</h3>
      <button type="button" class="detail-close" aria-label="閉じる" onclick={() => (detail = null)}>×</button>
    </div>
    <dl class="meta">
      <div>
        <dt>所要</dt>
        <dd class="tabular">{duration(task.estimate_min)}</dd>
      </div>
      <div>
        <dt>場所</dt>
        <dd>{placeLabel[task.place]}</dd>
      </div>
      <div>
        <dt>体力</dt>
        <dd>{energyLabel[task.energy]}</dd>
      </div>
      <div>
        <dt>優先度</dt>
        <dd class:prio={task.priority === 1}>{priorityLabel(task.priority)}</dd>
      </div>
      {#if task.repeat !== "never"}
        <div>
          <dt>繰り返し</dt>
          <dd>{repeatLabel[task.repeat]}</dd>
        </div>
      {/if}
    </dl>
    <p class="detail-reason">{detail.reason}</p>
    {#if detailOver > 0}
      <p class="warn detail-warn tabular" role="note">
        ⚠ 隙間（〜{gap.end}）を{duration(detailOver)}過ぎます（終了予定 {endClock(task.estimate_min)}）
      </p>
    {/if}
    {#if task.notes}
      <div class="detail-notes-wrap">
        <span class="detail-notes-label">メモ</span>
        <p class="detail-notes">{task.notes}</p>
      </div>
    {/if}
    <div class="actions">
      <button
        class="primary"
        disabled={busy}
        onclick={() => act(() => api.taskStart(task.id, gap.start_at, gap.end_at, at ? startHm : undefined))}
      >始める</button>
      <button disabled={busy} onclick={() => act(() => api.taskDoneInGap(task.id, gap.start_at, gap.end_at))}>済み</button>
      <button type="button" onclick={() => (detail = null)}>閉じる</button>
    </div>
  </div>
{/if}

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
  .empty-note {
    margin: 0 0 8px;
    color: var(--muted);
    font-size: 0.82rem;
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
  .card.over {
    border-left: 3px solid var(--now);
  }
  .warn {
    margin: 0 0 8px;
    padding: 5px 8px;
    border-radius: 6px;
    background: var(--error-bg);
    color: var(--error);
    font-size: 0.8rem;
    line-height: 1.4;
  }
  .detail-warn {
    margin: 10px 0 0;
  }
  .card-body {
    display: block;
    width: 100%;
    text-align: left;
    border-radius: 6px;
  }
  .card-body:hover .name {
    color: var(--accent);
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
  .detail-backdrop {
    position: fixed;
    inset: 0;
    z-index: 20;
    background: rgb(0 0 0 / 0.45);
  }
  .detail {
    position: fixed;
    z-index: 21;
    left: 50%;
    top: 50%;
    transform: translate(-50%, -50%);
    width: min(480px, calc(100% - 28px));
    max-height: 80vh;
    overflow-y: auto;
    padding: 16px;
    border-radius: 14px;
    background: var(--bg);
    border: 1px solid var(--line);
    box-shadow: 0 12px 32px rgb(0 0 0 / 0.28);
  }
  .detail-head {
    display: flex;
    align-items: flex-start;
    gap: 8px;
  }
  .detail-head h3 {
    flex: 1;
    margin: 0;
    font-size: 1.08rem;
    line-height: 1.35;
    overflow-wrap: anywhere;
  }
  .detail-close {
    flex: none;
    width: 28px;
    height: 28px;
    border-radius: 50%;
    color: var(--muted);
    font-size: 1.2rem;
    line-height: 1;
  }
  .detail-close:hover {
    background: var(--surface);
    color: var(--text);
  }
  .meta {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin: 12px 0 0;
  }
  .meta > div {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 3px 9px;
    border-radius: 999px;
    background: var(--surface);
    border: 1px solid var(--line);
    font-size: 0.8rem;
  }
  .meta dt {
    color: var(--muted);
  }
  .meta dd {
    margin: 0;
    font-weight: 500;
  }
  .meta dd.prio {
    color: var(--now);
  }
  .detail-reason {
    margin: 10px 0 0;
    color: var(--muted);
    font-size: 0.85rem;
    line-height: 1.5;
  }
  .detail-notes-wrap {
    margin-top: 12px;
  }
  .detail-notes-label {
    display: block;
    margin-bottom: 4px;
    color: var(--muted);
    font-size: 0.78rem;
  }
  .detail-notes {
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
  .detail .actions {
    margin-top: 14px;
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
