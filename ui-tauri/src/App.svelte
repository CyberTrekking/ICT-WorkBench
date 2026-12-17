<script>
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { statusRows } from './lib/status.js';

  let status = $state(null);
  let error = $state('');
  const rows = $derived(statusRows(status));

  async function load() {
    error = '';
    try {
      status = await invoke('engine_status');
    } catch (reason) {
      error = reason instanceof Error ? reason.message : String(reason);
    }
  }

  onMount(load);
</script>

<main class="shell">
  <header class="shell-header">
    <div>
      <p class="eyebrow">双 UI 壳 · 核心只读切片</p>
      <h1>ICT WorkBench</h1>
    </div>
    <button class="refresh" onclick={load}>重新读取</button>
  </header>

  {#if rows.length > 0}
    <section class="card" aria-label="核心状态">
      <h2>核心已连接</h2>
      <dl>
        {#each rows as row (row.label)}
          <div class="row">
            <dt>{row.label}</dt>
            <dd>{row.value}</dd>
          </div>
        {/each}
      </dl>
    </section>
  {:else if error}
    <p class="message" role="alert">读取失败：{error}</p>
  {:else}
    <p class="message">正在读取核心状态…</p>
  {/if}
</main>

<style>
  .shell {
    max-width: 720px;
    margin: 0 auto;
    padding: 32px 24px;
    display: grid;
    gap: 24px;
  }

  .shell-header {
    display: flex;
    align-items: end;
    justify-content: space-between;
    gap: 16px;
  }

  .eyebrow {
    margin: 0 0 4px;
    color: GrayText;
    font-size: 0.85rem;
  }

  h1,
  h2 {
    margin: 0;
  }

  h1 {
    font-size: 2rem;
  }

  h2 {
    font-size: 1.05rem;
  }

  .refresh {
    padding: 8px 14px;
    border: 1px solid GrayText;
    border-radius: 8px;
    background: ButtonFace;
    color: ButtonText;
    cursor: pointer;
  }

  .card {
    padding: 20px;
    border: 1px solid color-mix(in srgb, CanvasText 14%, transparent);
    border-radius: 16px;
    background: color-mix(in srgb, Canvas 94%, CanvasText 6%);
    display: grid;
    gap: 14px;
  }

  dl {
    margin: 0;
    display: grid;
    gap: 10px;
  }

  .row {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 16px;
  }

  dt {
    color: GrayText;
  }

  dd {
    margin: 0;
    font-variant-numeric: tabular-nums;
  }

  .message {
    color: GrayText;
  }
</style>