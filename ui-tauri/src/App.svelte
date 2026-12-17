<script>
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { statusRows } from './lib/status.js';
  import { constraintLabel, lineTitle, statusLabel } from './lib/preview.js';

  let status = $state(null);
  let error = $state('');
  const rows = $derived(statusRows(status));
  let draft = $state('');
  let preview = $state(null);
  let previewError = $state('');

  async function load() {
    error = '';
    try {
      status = await invoke('engine_status');
    } catch (reason) {
      error = reason instanceof Error ? reason.message : String(reason);
    }
  }

  async function parseDemand() {
    previewError = '';
    try {
      preview = await invoke('parse_demand_preview', { text: draft });
    } catch (reason) {
      preview = null;
      previewError = reason instanceof Error ? reason.message : String(reason);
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

  <section class="card" aria-label="文本需求解析">
    <h2>文本需求解析（只读）</h2>
    <p class="hint">输入需求文本后交给核心解析；本页只展示核心返回的清单与结构化槽位。</p>
    <textarea rows="4" bind:value={draft} aria-label="需求文本"></textarea>
    <button class="refresh" onclick={parseDemand}>解析需求</button>
    {#if previewError}
      <p class="message" role="alert">解析调用失败：{previewError}</p>
    {/if}
    {#if preview}
      <dl>
        <div class="row">
          <dt>状态</dt>
          <dd>{statusLabel(preview.status)}</dd>
        </div>
      </dl>
      {#if preview.normalization_line}
        <p class="trace">{preview.normalization_line}</p>
      {/if}
      <pre class="human">{preview.human}</pre>
      {#if preview.lines.length > 0}
        <h3>结构化层</h3>
        {#each preview.lines as line, index (index)}
          <article class="line-card">
            <p class="line-title">{lineTitle(line)}</p>
            {#each line.hard as item, itemIndex (itemIndex)}
              <p class="constraint">硬约束：{constraintLabel(item)}</p>
            {/each}
            {#each line.expect as item, itemIndex (itemIndex)}
              <p class="constraint">期望：{constraintLabel(item)}</p>
            {/each}
            {#if line.port_basis}
              <p class="hint">口径：{line.port_basis}</p>
            {/if}
          </article>
        {/each}
      {/if}
      {#if preview.parse_notes.length > 0}
        <p class="hint">提示：{preview.parse_notes.join('；')}</p>
      {/if}
      {#if preview.out_of_scope.length > 0}
        <p class="hint">不属本报价范围：{preview.out_of_scope.join('；')}</p>
      {/if}
      {#if preview.beyond_capacity.length > 0}
        <p class="hint">超出产品库能力：{preview.beyond_capacity.join('；')}</p>
      {/if}
      {#if preview.error}
        <p class="hint">核心说明：{preview.error}</p>
      {/if}
    {/if}
  </section>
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
  h2,
  h3,
  p {
    margin: 0;
  }

  h1 {
    font-size: 2rem;
  }

  h2 {
    font-size: 1.05rem;
  }

  h3 {
    font-size: 0.95rem;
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

  textarea {
    font: inherit;
    padding: 10px;
    border: 1px solid color-mix(in srgb, CanvasText 20%, transparent);
    border-radius: 10px;
    background: Canvas;
    color: CanvasText;
    resize: vertical;
  }

  .hint {
    color: GrayText;
    font-size: 0.9rem;
  }

  .trace,
  .human {
    margin: 0;
    white-space: pre-wrap;
    font-family: ui-monospace, "SF Mono", monospace;
    font-size: 0.82rem;
  }

  .line-card {
    padding: 12px;
    border-radius: 10px;
    background: color-mix(in srgb, Canvas 90%, CanvasText 10%);
    display: grid;
    gap: 4px;
  }

  .line-title {
    font-weight: 600;
  }

  .constraint {
    font-size: 0.85rem;
  }

  .message {
    color: GrayText;
  }
</style>
