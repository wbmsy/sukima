<script lang="ts">
  import { onMount } from "svelte";
  import { api, errorText, type TaskFavorite } from "./api";

  let {
    current,
    onPick,
    onError,
  }: {
    /** What the form holds now (registered by "登録"). */
    current: () => TaskFavorite;
    /** A favorite was chosen: fill the form with it. */
    onPick: (f: TaskFavorite) => void;
    onError: (message: string) => void;
  } = $props();

  /** The favorites of this device, entered by hand. */
  let list = $state<TaskFavorite[]>([]);
  /** Removing: chips show ✕ and a tap takes one off. */
  let editing = $state(false);

  const now = $derived(current());
  const title = $derived(now.title.trim());
  const saved = $derived(list.find((f) => f.title === title));
  /** Saved with the same estimate, place, energy and priority. */
  const same = $derived(
    !!saved &&
      saved.estimate_min === Number(now.estimate_min) &&
      saved.place === now.place &&
      saved.energy === now.energy &&
      saved.priority === now.priority,
  );

  onMount(async () => {
    try {
      list = await api.taskFavorites();
    } catch (e) {
      onError(errorText(e));
    }
  });

  async function register() {
    try {
      list = await api.taskFavoriteAdd({ ...now, title, estimate_min: Number(now.estimate_min) });
    } catch (e) {
      onError(errorText(e));
    }
  }

  async function remove(t: string) {
    try {
      list = await api.taskFavoriteRemove(t);
      if (list.length === 0) editing = false;
    } catch (e) {
      onError(errorText(e));
    }
  }
</script>

<div class="favorites">
  <div class="head">
    <span class="label">よく使う</span>
    {#if list.length > 0}
      <button type="button" class="link" onclick={() => (editing = !editing)}>
        {editing ? "完了" : "編集"}
      </button>
    {/if}
    <button type="button" class="link add" disabled={!title || same} onclick={register}>
      {same ? "★ 登録済み" : saved ? "★ 内容を更新" : "☆ この内容を登録"}
    </button>
  </div>
  {#if list.length === 0}
    <p class="hint">タイトルを入れて「この内容を登録」すると、次からここで選べます</p>
  {:else}
    <div class="chips">
      {#each list as f (f.title)}
        {#if editing}
          <button type="button" class="fav removing" onclick={() => remove(f.title)} aria-label="{f.title}を外す">
            {f.title}<span class="x" aria-hidden="true">✕</span>
          </button>
        {:else}
          <button type="button" class="fav" class:on={f.title === title} onclick={() => onPick(f)}>
            {f.title}<span class="min tabular">{f.estimate_min}分</span>
          </button>
        {/if}
      {/each}
    </div>
  {/if}
</div>

<style>
  .favorites {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .head {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .label {
    font-size: 0.8rem;
    color: var(--muted);
  }
  .link {
    padding: 2px 4px;
    border: none;
    background: none;
    color: var(--accent);
    font-size: 0.8rem;
  }
  .link.add {
    margin-left: auto;
  }
  .link:disabled {
    color: var(--muted);
  }
  .hint {
    margin: 0;
    font-size: 0.75rem;
    color: var(--muted);
  }
  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    max-height: 5.6rem;
    overflow-y: auto;
  }
  .fav {
    display: inline-flex;
    align-items: baseline;
    gap: 4px;
    max-width: 100%;
    padding: 4px 10px;
    border: 1px solid var(--line);
    border-radius: 16px;
    background: var(--surface);
    font-size: 0.8rem;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .fav.on {
    border-color: var(--accent);
    background: color-mix(in srgb, var(--accent) 12%, var(--surface));
  }
  .fav.removing {
    border-style: dashed;
  }
  .min,
  .x {
    font-size: 0.7rem;
    color: var(--muted);
  }
</style>
