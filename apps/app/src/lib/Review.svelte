<script lang="ts">
  import { onMount } from "svelte";
  import { api, duration, errorText, type ReviewView } from "./api";

  let view = $state<ReviewView | null>(null);
  let error = $state("");

  const week = $derived(view?.weeks[0] ?? null);
  const past = $derived(view?.weeks.slice(1) ?? []);

  /** Fill width of a meter, in percent. */
  function fill(used: number, gap: number): number {
    return gap > 0 ? Math.min(100, (used / gap) * 100) : 0;
  }

  onMount(async () => {
    try {
      view = await api.review();
    } catch (e) {
      error = errorText(e);
    }
  });
</script>

<header>
  <h1>振り返り</h1>
  <p class="sub">隙間時間のうち、タスクに使った時間</p>
</header>

{#if error}
  <p class="error" role="alert">{error}</p>
{/if}

{#if week}
  <section class="card">
    <h2>今週 <span class="range">{week.label}</span></h2>
    <p class="hero">{week.rate === null ? "—" : `${week.rate}%`}</p>
    <dl class="stats">
      <div>
        <dt>隙間</dt>
        <dd>{duration(week.gap_min)}</dd>
      </div>
      <div>
        <dt>使った</dt>
        <dd>{duration(week.used_min)}</dd>
      </div>
      <div>
        <dt>完了</dt>
        <dd>{week.done}件</dd>
      </div>
    </dl>

    <ul class="meters">
      {#each week.days as d (d.date)}
        <li class:today={d.today} class:future={d.future}>
          <span class="name">{d.weekday}<small>{d.date}</small></span>
          {#if d.future}
            <span class="track"></span>
            <span class="figure">—</span>
          {:else}
            <span
              class="track"
              role="meter"
              aria-valuemin="0"
              aria-valuemax={d.gap_min}
              aria-valuenow={d.used_min}
              aria-label="{d.weekday}曜日：隙間{duration(d.gap_min)}のうち{duration(d.used_min)}"
              title="隙間 {duration(d.gap_min)}・使った {duration(d.used_min)}"
            >
              <span class="fill" style:width="{fill(d.used_min, d.gap_min)}%"></span>
            </span>
            <span class="figure tabular">{duration(d.used_min)} / {duration(d.gap_min)}</span>
          {/if}
        </li>
      {/each}
    </ul>
  </section>

  {#if past.length > 0}
    <section class="card">
      <h2>これまで</h2>
      <ul class="meters weeks">
        {#each past as w (w.label)}
          <li>
            <span class="name">{w.label}</span>
            <span
              class="track"
              role="meter"
              aria-valuemin="0"
              aria-valuemax="100"
              aria-valuenow={w.rate ?? 0}
              aria-label="{w.label}：活用率{w.rate ?? 0}%"
              title="隙間 {duration(w.gap_min)}・使った {duration(w.used_min)}・完了 {w.done}件"
            >
              <span class="fill" style:width="{w.rate ?? 0}%"></span>
            </span>
            <span class="figure tabular">{w.rate === null ? "—" : `${w.rate}%`}</span>
          </li>
        {/each}
      </ul>
    </section>
  {/if}

  <p class="note">
    提案シートの「始める」「済み」で記録されます。「始める」で入れた予定を消すと、使った時間からも外れます。
  </p>
{/if}

<style>
  header {
    padding: 14px 16px 6px;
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
  .error {
    margin: 8px 12px;
    padding: 8px 10px;
    border-radius: var(--radius);
    background: var(--error-bg);
    color: var(--error);
  }
  .card {
    margin: 8px 12px;
    padding: 12px 14px;
    border-radius: var(--radius);
    background: var(--surface);
    border: 1px solid var(--line);
  }
  h2 {
    margin: 0;
    font-size: 0.95rem;
  }
  .range {
    margin-left: 6px;
    color: var(--muted);
    font-weight: 400;
    font-size: 0.85rem;
  }
  .hero {
    margin: 4px 0 2px;
    font-size: 3rem;
    font-weight: 500;
    line-height: 1.1;
  }
  .stats {
    display: flex;
    gap: 20px;
    margin: 0 0 12px;
  }
  .stats dt {
    color: var(--muted);
    font-size: 0.78rem;
  }
  .stats dd {
    margin: 0;
    font-weight: 500;
  }
  .meters {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 6px;
  }
  .meters li {
    display: grid;
    grid-template-columns: 5.4em 1fr 8.5em;
    align-items: center;
    gap: 10px;
    font-size: 0.85rem;
  }
  .weeks li {
    grid-template-columns: 7.5em 1fr 3em;
  }
  .name {
    white-space: nowrap;
  }
  .name small {
    margin-left: 4px;
    color: var(--muted);
    font-size: 0.75rem;
  }
  .today .name {
    color: var(--now);
    font-weight: 500;
  }
  .track {
    height: 8px;
    border-radius: 4px;
    background: var(--gap-bg);
    overflow: hidden;
  }
  .fill {
    display: block;
    height: 100%;
    border-radius: 4px;
    background: var(--gap);
  }
  .future .track {
    background: none;
    border: 1px dashed var(--line);
  }
  .figure {
    text-align: right;
    color: var(--muted);
    white-space: nowrap;
  }
  .future .name,
  .future .figure {
    color: var(--muted);
  }
  .note {
    margin: 8px 16px 16px;
    color: var(--muted);
    font-size: 0.8rem;
  }
</style>
