<script>
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { statusRows } from './lib/status.js';
  import { constraintLabel, lineTitle } from './lib/preview.js';
  import {
    TABS,
    LIBRARY_VIEWS,
    TRANSPARENCY_KEY,
    MOTION_KEY,
    money,
    percent,
    completeness,
    canRunPlan,
    statusLabel,
    filterSkus,
    rolesOf,
    missingParams,
    hasManualEntry,
    PRICE_SOURCES,
    readPriceSource,
    writePriceSource,
    priceForSource,
    readFlag,
    writeFlag,
    exportTargetName,
    auditEntry,
    formatAudit,
  } from './lib/workbench.js';

  let tab = $state('plan');
  let status = $state(null);
  let error = $state('');
  const rows = $derived(statusRows(status));

  let sidebarCollapsed = $state(false);
  let sidebarWidth = $state(232);
  let libraryGroupOpen = $state(true);
  let libraryView = $state('specs');

  let settings = $state(null);
  let library = $state(null);
  let libraryError = $state('');

  let draft = $state('');
  let attachments = $state([]);
  let prefs = $state('');
  let preview = $state(null);
  let previewError = $state('');
  let plan = $state(null);
  let planError = $state('');
  let planTextUsed = $state('');
  let answers = $state({});
  let activeTier = $state('economy');
  let confirmed = $state({});
  let rowOverrides = $state({});
  let editingRow = $state(null);
  let exportPath = $state('');
  let exportMessage = $state('');
  let auditLog = $state([]);

  let skuQuery = $state('');
  let roleFilter = $state('');
  let priceSourceUnit = $state('user');
  let priceSourceCost = $state('engineer');
  let flowStage = $state(0);
  let showRefine = $state(false);
  let parsedDraft = $state('');
  let editQuery = $state('');
  let hoverSku = $state('');
  let modalSku = $state(null);
  let supplementInput = $state('');
  let supplementNote = $state('');

  let transparency = $state(true);
  let motion = $state(true);
  let strict = $state(true);
  let validateMessage = $state('');

  const filteredSkus = $derived(filterSkus(library?.skus ?? [], skuQuery, roleFilter));
  const roles = $derived(rolesOf(library?.skus ?? []));
  const activeQuestions = $derived(
    (preview?.questions?.length ? preview.questions : settings?.ask_questions ?? []).slice(
      0,
      settings?.ask_max_questions ?? 3,
    ),
  );
  const progress = $derived(completeness(preview, plan));
  const ready = $derived(canRunPlan(preview) && !planError);
  const selectedTier = $derived(
    plan?.tiers?.find((t) => t.tier === activeTier) ?? plan?.tiers?.[0] ?? null,
  );

  async function loadCore() {
    error = '';
    try {
      status = await invoke('engine_status');
    } catch (reason) {
      error = reason instanceof Error ? reason.message : String(reason);
    }
  }

  async function loadSettings() {
    try {
      settings = await invoke('settings_snapshot');
    } catch (reason) {
      settings = null;
      error = reason instanceof Error ? reason.message : String(reason);
    }
  }

  async function loadLibrary() {
    libraryError = '';
    try {
      library = await invoke('library_snapshot');
    } catch (reason) {
      library = null;
      libraryError = reason instanceof Error ? reason.message : String(reason);
    }
  }

  async function parseDemand() {
    previewError = '';
    planError = '';
    plan = null;
    try {
      preview = await invoke('parse_demand_preview', { text: draft });
      if (preview && preview.status !== 'refused' && preview.lines.length > 0) {
        parsedDraft = draft;
        if (flowStage === 0) flowStage = 1;
      }
    } catch (reason) {
      preview = null;
      previewError = reason instanceof Error ? reason.message : String(reason);
    }
  }

  async function runPlan() {
    planError = '';
    plan = null;
    confirmed = {};
    rowOverrides = {};
    exportMessage = '';
    try {
      plan = await invoke('plan_preview', { text: draft });
      planTextUsed = draft;
      activeTier = plan.tiers?.[0]?.tier ?? 'economy';
      exportPath = exportTargetName(activeTier);
      auditLog = [...auditLog, auditEntry('生成三档方案', `输入长度 ${draft.length}，档位数 ${plan.tiers?.length ?? 0}`)];
    } catch (reason) {
      planError = reason instanceof Error ? reason.message : String(reason);
    }
  }

  function registerFiles(fileList) {
    const names = Array.from(fileList ?? []).map((f) => f.name).filter(Boolean);
    if (names.length > 0) attachments = [...attachments, ...names];
  }

  function onDrop(event) {
    event.preventDefault();
    registerFiles(event.dataTransfer?.files);
  }

  function rowKey(tier, index) {
    return `${tier}:${index}`;
  }

  function toggleConfirm(tier, row, index) {
    const key = rowKey(tier.tier, index);
    const next = !confirmed[key];
    confirmed = { ...confirmed, [key]: next };
    auditLog = [
      ...auditLog,
      auditEntry(next ? '人工确认' : '取消确认', `${tier.label} · ${row.layer} · ${row.sku} × ${row.qty}`),
    ];
  }

  function saveOverride(tier, row, index) {
    const key = rowKey(tier.tier, index);
    if (!editingRow?.sku) return;
    rowOverrides = { ...rowOverrides, [key]: editingRow.sku };
    auditLog = [
      ...auditLog,
      auditEntry('人工改型号', `${tier.label} · ${row.layer} · ${row.sku} → ${editingRow.sku}（待 core 复核）`),
    ];
    editingRow = null;
  }

  function addCaseExperience(tier) {
    auditLog = [
      ...auditLog,
      auditEntry('加入案例经验', `${tier.label} · ${tier.rows.length} 行（本机留痕，待 core 回译入库）`),
    ];
  }

  async function exportExternal() {
    if (!selectedTier) return;
    exportMessage = '';
    try {
      const raw = await invoke('export_plan_csv', {
        text: planTextUsed,
        tierKey: selectedTier.tier,
        path: exportPath,
      });
      const result = JSON.parse(raw);
      if (result.ok) {
        exportMessage = `已按对外白名单导出：${result.path}`;
        auditLog = [...auditLog, auditEntry('导出对外报价', `${selectedTier.label} → ${result.path}`)];
      } else {
        exportMessage = `导出未完成：${result.error}`;
      }
    } catch (reason) {
      exportMessage = `导出失败：${reason instanceof Error ? reason.message : String(reason)}`;
    }
  }

  function changePriceSource(slot, event) {
    const v = writePriceSource(localStorage, slot, event.currentTarget.value);
    if (slot === 'unit') priceSourceUnit = v;
    else priceSourceCost = v;
  }

  function onDraftInput(event) {
    draft = event.currentTarget.value;
    if (draft !== parsedDraft) flowStage = 0;
  }

  async function handleFlowButton() {
    if (flowStage === 0) {
      await parseDemand();
    } else if (flowStage === 1) {
      showRefine = true;
    } else {
      await runPlan();
    }
  }

  async function saveRefine() {
    showRefine = false;
    await parseDemand();
    flowStage = 2;
    auditLog = [...auditLog, auditEntry('完善需求已保存', `已答问题 ${Object.keys(answers).length} 项`)];
  }

  function toggleTransparency() {
    transparency = writeFlag(localStorage, TRANSPARENCY_KEY, !transparency);
  }

  function toggleMotion() {
    motion = writeFlag(localStorage, MOTION_KEY, !motion);
  }

  async function runStrictValidation() {
    await loadSettings();
    if (settings?.model_integrity_ok) {
      validateMessage = '严格校验通过：内置本地模型完整可用，无需回落。';
    } else {
      validateMessage = '严格校验失败：已回落内置最小模型并记录本机审计。';
      auditLog = [...auditLog, auditEntry('严格校验失败', '回落内置最小模型')];
    }
    strict = true;
  }

  function toggleStrict() {
    strict = !strict;
    if (strict) {
      runStrictValidation();
    } else {
      validateMessage = '严格校验已暂停（仅本机界面状态，不改变 core 口径）。';
    }
  }

  function registerSupplement(sku) {
    const note = supplementInput.trim();
    supplementNote = note
      ? `已登记本机待补项备注「${note}」（${sku}）；官网补参由 core 数据底座处理，本壳不直接抓取。`
      : '没有填写内容；官网补参由 core 数据底座处理。';
    auditLog = [...auditLog, auditEntry('补参面板登记', `${sku} · ${note || '空'}`)];
  }

  function switchTab(next) {
    tab = next;
    if (next === 'library' && !library) loadLibrary();
    if (next === 'settings' && !settings) loadSettings();
  }

  function onKeydown(event) {
    if (!(event.metaKey || event.ctrlKey)) return;
    if (event.key === '1') {
      event.preventDefault();
      switchTab('plan');
    } else if (event.key === '2') {
      event.preventDefault();
      switchTab('library');
    } else if (event.key === '3') {
      event.preventDefault();
      switchTab('settings');
    }
  }

  let resizing = false;
  function startResize(event) {
    resizing = true;
    const startX = event.clientX;
    const startWidth = sidebarWidth;
    const move = (e) => {
      if (!resizing) return;
      sidebarWidth = Math.max(168, Math.min(380, startWidth + (e.clientX - startX)));
    };
    const up = () => {
      resizing = false;
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', up);
    };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', up);
  }

  function resetWidth() {
    sidebarWidth = 232;
  }

  onMount(() => {
    loadCore();
    loadSettings();
    loadLibrary();
    priceSourceUnit = readPriceSource(localStorage, 'unit');
    priceSourceCost = readPriceSource(localStorage, 'cost');
    transparency = readFlag(localStorage, TRANSPARENCY_KEY, true);
    motion = readFlag(localStorage, MOTION_KEY, true);
    window.addEventListener('keydown', onKeydown);
    return () => window.removeEventListener('keydown', onKeydown);
  });
</script>

<main class="app" class:no-transparency={!transparency} class:reduce-motion={!motion}>
  <aside class="sidebar" data-ui="UI-G02" style="width: {sidebarCollapsed ? 64 : sidebarWidth}px">
    <div class="brand">
      <strong>ICT WorkBench</strong>
      <button class="ghost" onclick={() => (sidebarCollapsed = !sidebarCollapsed)} aria-label="折叠侧栏">
        {sidebarCollapsed ? '»' : '«'}
      </button>
    </div>
    <nav class="tabs" data-ui="UI-G01" aria-label="一级导航">
      {#each TABS as item (item.id)}
        <button
          class:active={tab === item.id}
          onclick={() => switchTab(item.id)}
          aria-current={tab === item.id ? 'page' : undefined}
        >
          {sidebarCollapsed ? item.label.slice(0, 1) : item.label}
          <span class="shortcut">{item.key}</span>
        </button>
      {/each}
    </nav>

    {#if !sidebarCollapsed}
      <div class="accordion" data-ui="UI-G03">
        <button class="group" onclick={() => (libraryGroupOpen = !libraryGroupOpen)} aria-expanded={libraryGroupOpen}>
          产品库 {libraryGroupOpen ? '▾' : '▸'}
        </button>
        {#if libraryGroupOpen}
          {#each LIBRARY_VIEWS as v (v.id)}
            <button
              class="subitem"
              class:active={tab === 'library' && libraryView === v.id}
              onclick={() => {
                tab = 'library';
                libraryView = v.id;
              }}
            >
              {v.label}
            </button>
          {/each}
        {/if}
      </div>
    {:else}
      <div class="flyout" data-ui="UI-G03" tabindex="0" aria-label="产品库二级入口">
        <span>产品库</span>
        {#each LIBRARY_VIEWS as v (v.id)}
          <button onclick={() => { sidebarCollapsed = false; tab = 'library'; libraryView = v.id; }}>{v.label}</button>
        {/each}
      </div>
    {/if}

    <div class="resize-handle" role="separator" aria-label="拖宽侧栏，双击复位" onpointerdown={startResize} ondblclick={resetWidth}></div>

    <section class="model-block" data-ui="UI-G06" aria-label="模型状态">
      <p class="eyebrow">内置模型（只读）</p>
      <p>{settings?.model_version ?? '读取中'}</p>
      <p class="hint">{settings?.model_integrity_ok ? '完整性校验通过' : '状态不可用'}</p>
      <select disabled aria-label="本地模型快速选择">
        <option>当前：内置最小模型</option>
      </select>
      <p class="hint">后期可选本地模型入口暂为空；无 Token、无网络调用。</p>
    </section>
  </aside>

  <div class="content-wrap">
    <header class="topbar" data-ui="UI-G04">
      <span class="eyebrow">核心只读切片</span>
      <span class="model-pill">{settings?.product_name ?? 'ICT WorkBench'} · v{settings?.core_version ?? '—'}</span>
      <span class="spacer"></span>
      <button class="ghost settings-entry" data-ui="UI-G05" onclick={() => switchTab('settings')} aria-label="设置">
        设置
        <span class="tooltip" role="tooltip">设置（⌘3）</span>
      </button>
      <button class="ghost" onclick={loadCore}>重新读取</button>
    </header>

    <div class="content">
      {#if rows.length > 0}
        <section class="card compact" aria-label="核心状态">
          <h2>核心已连接</h2>
          <dl>
            {#each rows as row (row.label)}
              <div class="row"><dt>{row.label}</dt><dd>{row.value}</dd></div>
            {/each}
          </dl>
        </section>
      {:else if error}
        <p class="message" role="alert">读取失败：{error}</p>
      {:else}
        <p class="message">正在读取核心状态…</p>
      {/if}

      {#if tab === 'plan'}
        <section class="card" data-ui="UI-P01" aria-label="多模态需求接入">
          <h2>需求接入</h2>
          <p class="hint">文字直接输入或粘贴；图片 / 文件可拖拽或选择，本壳只登记文件名，不解析内容。</p>
          <textarea rows="4" value={draft} oninput={onDraftInput} aria-label="需求文本" placeholder="例：办公楼需要 2 台 24 个千兆电口接入交换机"></textarea>
          <div class="dropzone" role="button" tabindex="0" ondragover={(e) => e.preventDefault()} ondrop={onDrop}>
            拖拽图片 / 文件到此，或
            <input type="file" multiple onchange={(e) => registerFiles(e.currentTarget.files)} aria-label="选择图片或文件" />
          </div>
          {#if attachments.length > 0}
            <ul class="chips">
              {#each attachments as name, i (i)}
                <li>{name}<button class="ghost" onclick={() => (attachments = attachments.filter((_, idx) => idx !== i))} aria-label="移除附件">×</button></li>
              {/each}
            </ul>
          {/if}
          <div class="actions">
            <button class="primary" onclick={handleFlowButton}>{flowStage === 0 ? '解析需求' : flowStage === 1 ? '完善需求' : '生成方案'}</button>
          </div>
          {#if previewError}
            <p class="message" role="alert">解析调用失败：{previewError}</p>
          {/if}
        </section>

        {#if preview}
          <section class="card" data-ui="UI-P02" aria-label="需求画像与结构化槽位">
            <h2>需求画像</h2>
            {#if preview.capacity_warning}
              <p class="warning">能力表提示：{preview.capacity_warning}</p>
            {/if}
            <div class="grid4">
              <article>
                <h3>意图</h3>
                <p>{statusLabel(preview.status)}</p>
              </article>
              <article>
                <h3>偏好</h3>
                <input bind:value={prefs} placeholder="中性偏好备注（仅随单展示）" aria-label="偏好" />
              </article>
              <article>
                <h3>附件</h3>
                <p>{attachments.length} 个（仅登记文件名）</p>
              </article>
              <article>
                <h3>结构化槽位</h3>
                <p>{preview.lines.length} 层</p>
              </article>
            </div>
            {#if preview.normalization_line}
              <p class="trace">{preview.normalization_line}</p>
            {/if}
            <pre class="human">{preview.human}</pre>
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
          </section>

          {#if showRefine}
          <section class="card" data-ui="UI-P04" aria-label="需求补填问题">
            <h2>完善需求 · 补足基本信息</h2>
            <p class="hint">问题由 core 提供，最多 {settings?.ask_max_questions ?? 3} 题；答不出可跳过，core 会按常见情况假设并在结果页标注可改。</p>
            {#if activeQuestions.length === 0}
              <p class="hint">暂无待补问题。</p>
            {:else}
              {#each activeQuestions as q (q.id)}
                <article class="line-card">
                  <p class="line-title">{q.text}</p>
                  <div class="chips">
                    {#each q.options as opt (opt)}
                      <button
                        class:active={answers[q.id] === opt}
                        onclick={() => (answers = { ...answers, [q.id]: opt })}
                      >{opt}</button>
                    {/each}
                    {#if answers[q.id]}
                      <span class="tag">已选：{answers[q.id]}</span>
                    {/if}
                  </div>
                </article>
              {/each}
            {/if}
            <div class="actions">
              <button onclick={() => (showRefine = false)}>取消</button>
              <button class="primary" onclick={saveRefine}>保存并重新评估</button>
            </div>
          </section>
          {/if}
        {/if}

        <section class="card" data-ui="UI-P03" aria-label="完备度与前置条件">
          <h2>完备度</h2>
          <progress value={progress} max="100"></progress>
          <p>{percent(progress)}</p>
          {#if !ready}
            <p class="warning">当前清单仅为预览：未满足前置条件（核心未解析出可用层或解析被拒），不能生成真实方案。</p>
          {/if}
          <div class="actions">
            <button class="primary" onclick={handleFlowButton} disabled={!ready || flowStage !== 2}>生成方案</button>
          </div>
          {#if planError}
            <p class="message" role="alert">方案生成失败：{planError}</p>
          {/if}
        </section>

        {#if plan}
          <section class="card" data-ui="UI-P04b" aria-label="假设与偏离提示">
            <h2>假设与提示</h2>
            {#if plan.parse_notes.length > 0}
              <p class="hint">解析提示：{plan.parse_notes.join('；')}</p>
            {/if}
            {#if plan.notices.length > 0}
              <ul>
                {#each plan.notices as n (n)}<li>{n}</li>{/each}
              </ul>
            {/if}
            {#if plan.questions.length > 0}
              <p class="warning">核心还有待补问题：{plan.questions.map((q) => q.text).join('；')}</p>
            {/if}
            {#if selectedTier}
              {#each selectedTier.rows as row (row.sku + row.layer)}
                {#if row.note}
                  <p class="hint">{row.layer} · {row.sku}：{row.note}{row.note.includes('假设') ? '（这是按常见情况假设的，可改）' : ''}</p>
                {/if}
              {/each}
            {/if}
          </section>

          <section class="card" data-ui="UI-P05" aria-label="三档价位选择器">
            <h2>三档方案</h2>
            <div class="chips">
              {#each plan.tiers as tier (tier.tier)}
                <button
                  class:active={activeTier === tier.tier}
                  onclick={() => { activeTier = tier.tier; exportPath = exportTargetName(tier.tier); }}
                >{tier.label} · 成本价合计 {money(tier.total_cost)}</button>
              {/each}
            </div>
            {#if selectedTier}
              <p class="hint">配置来源：{plan.config_source} · 候选数：{plan.candidates_count} · 可交付：{selectedTier.deliverable ? '是' : '否'}</p>
              {#if selectedTier.blockers.length > 0}
                <p class="warning">阻断：{selectedTier.blockers.join('；')}</p>
              {/if}
              {#if selectedTier.missing.length > 0}
                <p class="hint">缺口：{selectedTier.missing.join('；')}</p>
              {/if}
              {#if selectedTier.orphans.length > 0}
                <p class="hint">孤儿件：{selectedTier.orphans.join('；')}</p>
              {/if}
            {/if}
          </section>

          {#if selectedTier}
            <section class="card" data-ui="UI-P06" aria-label="配单结果与人工核对">
              <h2>配单结果与人工核对</h2>
              <p class="hint">未确认项导出时保留待复核标识；人工改型号后合计仍按 core 原结果展示，需重新校验。</p>
              <input bind:value={editQuery} placeholder="搜索产品库型号（型号 / 系列 / 描述）" aria-label="搜索产品库型号" />
              <table>
                <thead>
                  <tr><th>层</th><th>型号</th><th>数量</th><th>成本单价</th><th>操作</th></tr>
                </thead>
                <tbody>
                  {#each selectedTier.rows as row, index (row.layer + row.sku + index)}
                    {@const key = rowKey(selectedTier.tier, index)}
                    <tr>
                      <td>{row.layer}</td>
                      <td>
                        {row.sku}
                        {#if rowOverrides[key]}<span class="tag">人工改型 → {rowOverrides[key]}（待 core 复核）</span>{/if}
                        {#if confirmed[key]}<span class="tag">已确认</span>{/if}
                      </td>
                      <td>{row.qty}</td>
                      <td>{money(row.unit_cost)}</td>
                      <td class="ops">
                        <button onclick={() => toggleConfirm(selectedTier, row, index)}>{confirmed[key] ? '取消确认' : '确认'}</button>
                        <button onclick={() => (editingRow = editingRow?.key === key ? null : { key, sku: library?.skus?.[0]?.sku ?? row.sku })}>改型号</button>
                        {#if editingRow?.key === key}
                          <select bind:value={editingRow.sku} aria-label="选择替代型号">
                            {#each filterSkus(library?.skus ?? [], editQuery, '') as s (s.sku)}
                              <option value={s.sku}>{s.sku}</option>
                            {/each}
                          </select>
                          <button onclick={() => saveOverride(selectedTier, row, index)}>保存改型</button>
                        {/if}
                      </td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </section>

            <section class="card" data-ui="UI-P07" aria-label="合计">
              <h2>合计</h2>
              <dl>
                <div class="row"><dt>合计成本价</dt><dd>{money(selectedTier.total_cost)}</dd></div>
                <div class="row"><dt>合计数量</dt><dd>{selectedTier.total_qty}</dd></div>
              </dl>
            </section>

            <section class="card" data-ui="UI-P08" aria-label="导出 Excel">
              <h2>导出（对外报价 CSV）</h2>
              <p class="hint">由 core 对外白名单与守卫校验后原子落盘，本机审计追加记录；不含成本列。</p>
              <div class="actions">
                <input bind:value={exportPath} aria-label="导出路径" />
                <button class="primary" onclick={exportExternal}>导出当前档</button>
              </div>
              {#if exportMessage}
                <p class="message">{exportMessage}</p>
              {/if}
            </section>

            <section class="card" data-ui="UI-P09" aria-label="确认改型号与案例经验">
              <h2>人工确认与案例经验</h2>
              <div class="actions">
                <button onclick={() => addCaseExperience(selectedTier)}>加入案例经验</button>
              </div>
              <p class="hint">人工确认与修改均记入本机审计留痕；案例经验为可选，永不覆盖规则铁律。</p>
              {#if auditLog.length > 0}
                <ul class="audit">
                  {#each auditLog as entry, i (i)}
                    <li>{formatAudit(entry)}</li>
                  {/each}
                </ul>
              {/if}
            </section>
          {/if}
        {/if}
      {/if}

      {#if tab === 'library'}
        <section class="card" data-ui="UI-L01" aria-label="产品库表头筛选">
          <h2>产品库 · {LIBRARY_VIEWS.find((v) => v.id === libraryView)?.label ?? ''}</h2>
          {#if libraryError}
            <p class="message" role="alert">{libraryError}</p>
          {:else if !library?.available}
            <p class="message">{library?.note ?? '正在读取产品库…'}</p>
          {:else}
            <p class="hint">共 {library.total} 个型号 · 只读快照（{library.db_path}）</p>
          {/if}
          <div class="chips">
            {#each LIBRARY_VIEWS as v (v.id)}
              <button class:active={libraryView === v.id} onclick={() => (libraryView = v.id)}>{v.label}</button>
            {/each}
          </div>
        </section>

        {#if library?.available && libraryView === 'specs'}
          <section class="card" data-ui="UI-L02" aria-label="价格列显示">
            <h2>型号规格与报价</h2>
            <div class="actions">
              <input bind:value={skuQuery} placeholder="按表头筛选型号 / 系列 / 角色" aria-label="筛选产品库" />
              <select bind:value={roleFilter} aria-label="按角色筛选">
                <option value="">全部角色</option>
                {#each roles as r (r)}<option value={r}>{r}</option>{/each}
              </select>
              <label>单价来源
                <select value={priceSourceUnit} onchange={(e) => changePriceSource('unit', e)} aria-label="单价价格列来源">
                  {#each PRICE_SOURCES as src (src.id)}<option value={src.id}>{src.label}</option>{/each}
                </select>
              </label>
              <label>成本价来源
                <select value={priceSourceCost} onchange={(e) => changePriceSource('cost', e)} aria-label="成本价价格列来源">
                  {#each PRICE_SOURCES as src (src.id)}<option value={src.id}>{src.label}</option>{/each}
                </select>
              </label>
            </div>
            <table>
              <thead>
                <tr>
                  <th>型号</th><th>系列</th><th>角色</th>
                  <th>单价（{PRICE_SOURCES.find((x) => x.id === priceSourceUnit)?.label ?? ''}）</th>
                  <th>成本价（{PRICE_SOURCES.find((x) => x.id === priceSourceCost)?.label ?? ''}）</th>
                  <th>热卖</th><th>补录</th>
                </tr>
              </thead>
              <tbody>
                {#each filteredSkus as s (s.sku)}
                  <tr
                    onmouseenter={() => (hoverSku = s.sku)}
                    onmouseleave={() => (hoverSku = '')}
                    ondblclick={() => { modalSku = s; supplementInput = ''; supplementNote = ''; }}
                    data-ui="UI-L04"
                  >
                    <td>{s.sku}</td>
                    <td>{s.series}</td>
                    <td>{s.role}</td>
                    <td>{priceForSource(s, 'unit', priceSourceUnit) == null ? '—' : money(priceForSource(s, 'unit', priceSourceUnit))}</td>
                    <td>{priceForSource(s, 'cost', priceSourceCost) == null ? '—' : money(priceForSource(s, 'cost', priceSourceCost))}</td>
                    <td data-ui="UI-L06">{s.hot ? '★' : '☆'}</td>
                    <td data-ui="UI-L05">{hasManualEntry(s) ? '人工补录' : '—'}</td>
                  </tr>
                  {#if hoverSku === s.sku}
                    <tr class="param-row" data-ui="UI-L03">
                      <td colspan="8">
                        {#if s.params.length === 0}暂无参数{:else}
                          {s.params.slice(0, 8).map((p) => `${p.slot}：${p.value || '待补'}（${p.grade}）`).join(' · ')}
                        {/if}
                      </td>
                    </tr>
                  {/if}
                {/each}
              </tbody>
            </table>
          </section>
        {/if}

        {#if library?.available && libraryView === 'subs'}
          <section class="card" data-ui="UI-L08" aria-label="替代兼容图谱">
            <h2>替代兼容图谱</h2>
            <table>
              <thead><tr><th>原型号</th><th>替代型号</th><th>关系类型</th><th>差异说明</th><th>置信度</th><th>来源</th></tr></thead>
              <tbody>
                {#each library.substitutions as s (s.from_model + s.to_model + s.relation)}
                  <tr>
                    <td>{s.from_model}</td><td>{s.to_model}</td><td>{s.relation}</td>
                    <td>{s.scope} · {s.note}</td><td>{s.confidence}</td><td>{s.source}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </section>
        {/if}

        {#if library?.available && libraryView === 'cases'}
          <section class="card" data-ui="UI-L09" aria-label="案例三通道">
            <h2>规则与案例 · 案例三通道</h2>
            <table>
              <thead><tr><th>案例</th><th>场景</th><th>方案</th><th>通道</th><th>级别</th><th>来源</th><th>采纳</th></tr></thead>
              <tbody>
                {#each library.cases as c (c.case_id)}
                  <tr>
                    <td>{c.case_id}</td><td>{c.scene}</td><td>{c.solution}</td>
                    <td>{c.channel}</td><td>{c.level}</td><td>{c.source}</td><td>{c.adopted ? '是' : '否'}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </section>
          <section class="card" data-ui="UI-L10" aria-label="规则解析与版本">
            <h2>规则解析与版本状态</h2>
            {#if library.rules.length === 0}
              <p class="hint">暂无规则。</p>
            {:else}
              <table>
                <thead><tr><th>规则</th><th>原文</th><th>条件</th><th>偏好</th><th>状态</th><th>版本</th></tr></thead>
                <tbody>
                  {#each library.rules as r (r.rule_id)}
                    <tr>
                      <td>{r.rule_id}</td><td>{r.text}</td><td>{r.when_json}</td>
                      <td>{r.prefer}</td><td>{r.enabled ? '生效' : '停用'} · {r.status}</td><td>v{r.version}</td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            {/if}
          </section>
        {/if}

        {#if modalSku}
          <div class="modal-backdrop" role="dialog" aria-modal="true" aria-label="型号参数详情" data-ui="UI-M01">
            <div class="modal card">
              <div class="between">
                <h2>{modalSku.sku} · 型号参数详情</h2>
                <button onclick={() => (modalSku = null)}>关闭</button>
              </div>
              <p class="hint">参数 / 参数值 / 来源与校验（来自 core 只读快照与证据门禁）</p>
              <table>
                <thead><tr><th>槽位</th><th>参数值</th><th>原值</th><th>证据等级</th><th>已验证</th><th>人工补录</th><th>来源</th></tr></thead>
                <tbody>
                  {#each modalSku.params as p (p.slot)}
                    <tr>
                      <td>{p.slot}</td><td>{p.value || '待补'}</td><td>{p.raw}</td><td>{p.grade}</td>
                      <td>{p.verified ? '是' : '否'}</td><td>{p.manual_entry ? '是' : '否'}</td><td>{p.source_url ?? '—'}</td>
                    </tr>
                  {/each}
                </tbody>
              </table>
              <section class="line-card" data-ui="UI-M02" aria-label="官网补参面板">
                <div data-ui="UI-L07">
                <h3>单型号补参面板</h3>
                <p class="hint">待补项：{missingParams(modalSku).length} 个；官网补参由 core 数据底座抓取并留痕，人工补录证据等级固定 E1-s、无淘汰权。</p>
                {#if missingParams(modalSku).length > 0}
                  <p class="hint">{missingParams(modalSku).map((p) => p.slot).join('、')}</p>
                {/if}
                <div class="actions">
                  <input bind:value={supplementInput} placeholder="本机待补备注" aria-label="补参备注" />
                  <button onclick={() => registerSupplement(modalSku.sku)}>登记待补备注</button>
                </div>
                {#if supplementNote}
                  <p class="message">{supplementNote}</p>
                {/if}
                </div>
              </section>
            </div>
          </div>
        {/if}
      {/if}

      {#if tab === 'settings'}
        <section class="card" data-ui="UI-S01-note" aria-label="本机模型只读说明">
          <h2>本机模型（只读说明）</h2>
          <p>首版模型随包内置，本页不提供管理控件；模型版本与校验状态由核心只读返回。</p>
          <dl>
            <div class="row"><dt>模型版本</dt><dd>{settings?.model_version ?? '—'}</dd></div>
            <div class="row"><dt>完整性校验</dt><dd>{settings?.model_integrity_ok ? '通过' : '未通过'}</dd></div>
            <div class="row"><dt>允许切换模型</dt><dd>{settings?.model_switching_allowed ? '是' : '否'}</dd></div>
            <div class="row"><dt>说明</dt><dd>{settings?.model_management_ui ?? '—'}</dd></div>
          </dl>
        </section>

        <section class="card" data-ui="UI-S02" aria-label="云接口只读状态">
          <h2>云接口只读状态</h2>
          <p>接口保留 · 无 Token · 未启用（{settings?.cloud_status ?? '—'}）</p>
          <p class="hint">无开关、无凭据、无调用。</p>
        </section>

        <section class="card" data-ui="UI-S03-note" aria-label="云通道策略只读说明">
          <h2>云通道策略</h2>
          <p class="hint">云通道相关阈值由 config/ 承载，本页不展示调节控件。</p>
        </section>

        <section class="card" data-ui="UI-S04" aria-label="出机白名单">
          <h2>出机白名单（核心安全规则常驻展示）</h2>
          <p>网络出机：{settings?.network_egress_enabled ? '已启用' : '未启用'} · {settings?.egress_status ?? '—'}</p>
          <p class="hint">禁止出机字段：{settings?.egress_deny?.join('、') ?? '—'}</p>
          <p class="hint">脱敏字段：{settings?.egress_sanitize?.length ? settings.egress_sanitize.join('、') : '无'}</p>
          <p class="hint">白名单字段：{settings?.egress_allow?.length ? settings.egress_allow.join('、') : '空'}</p>
        </section>

        <section class="card" data-ui="UI-S05" aria-label="官网数据源域名清单">
          <h2>官网数据源域名配置项</h2>
          <p class="hint">域名由用户通过 SPEC_* 配置项动态提供，不写入代码或发布物。</p>
          <p>{settings?.domain_spec_keys?.join(' · ') ?? '—'}</p>
        </section>

        <section class="card" data-ui="UI-S06" aria-label="显示与动效降级开关">
          <h2>显示与动效</h2>
          <label><input type="checkbox" checked={transparency} onchange={toggleTransparency} /> 透明效果</label>
          <label><input type="checkbox" checked={motion} onchange={toggleMotion} /> 动效</label>
          <p class="hint">两个独立开关，本地生效并记忆。</p>
        </section>

        <section class="card" data-ui="UI-S07" aria-label="系统配置权重表">
          <h2>系统配置权重表（只读）</h2>
          <p class="hint">{settings?.weights_formula ?? '—'} · 来源 {settings?.weights_source ?? '—'} · 版本 {settings?.weights_version ?? '—'} · 决策 {settings?.weights_decided_by ?? '—'}</p>
          <table>
            <thead><tr><th>项</th><th>值</th><th>说明</th></tr></thead>
            <tbody>
              {#each settings?.weights_rows ?? [] as row (row.label)}
                <tr><td>{row.label}</td><td>{row.value}</td><td>—</td></tr>
              {/each}
              {#each settings?.tolerance_rows ?? [] as row (row.label)}
                <tr><td>容差 · {row.label}</td><td>{row.value}</td><td>—</td></tr>
              {/each}
              {#each settings?.evidence_rows ?? [] as row (row.label)}
                <tr><td>证据 · {row.label}</td><td>{row.value}</td><td>—</td></tr>
              {/each}
            </tbody>
          </table>
        </section>

        <section class="card" data-ui="UI-S08" aria-label="严格校验开关">
          <h2>严格校验</h2>
          <label><input type="checkbox" checked={strict} onchange={toggleStrict} /> 严格校验（校验失败禁止加载、回落内置最小模型并写审计）</label>
          <p class="hint">默认：{settings?.strict_validation_default ? '开启' : '关闭'}</p>
          {#if validateMessage}<p class="message">{validateMessage}</p>{/if}

          <div class="line-card" data-ui="UI-M03" aria-label="模型严格校验">
            <h3>模型校验（首版无网络获取、无凭据）</h3>
            <p class="hint">仅校验随包内置的本地模型；不触发网络获取，也不需要任何凭据。</p>
            <button onclick={runStrictValidation}>重新校验内置模型</button>
          </div>
        </section>

        <section class="card" aria-label="本机审计">
          <h2>本机审计留痕</h2>
          {#if auditLog.length === 0}<p class="hint">暂无操作记录。</p>{/if}
          <ul class="audit">
            {#each auditLog as entry, i (i)}<li>{formatAudit(entry)}</li>{/each}
          </ul>
        </section>
      {/if}
    </div>
  </div>
</main>

<style>
  @layer base {
    :root { color-scheme: light dark; }
    * { box-sizing: border-box; }
  }

  .app {
    display: grid;
    grid-template-columns: auto 1fr;
    min-height: 100vh;
    color: CanvasText;
    background: Canvas;
    font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", system-ui, sans-serif;
  }
  .app.reduce-motion * { transition: none; animation: none; }
  .app.no-transparency .card,
  .app.no-transparency .sidebar,
  .app.no-transparency .topbar { background: Canvas; backdrop-filter: none; }

  .sidebar {
    position: sticky;
    top: 0;
    height: 100vh;
    padding: 16px 12px;
    display: flex;
    flex-direction: column;
    gap: 12px;
    border-right: 1px solid color-mix(in srgb, CanvasText 12%, transparent);
    background: color-mix(in srgb, Canvas 92%, CanvasText 8%);
    overflow: visible;
  }
  .brand { display: flex; justify-content: space-between; align-items: center; gap: 8px; }
  .tabs { display: grid; gap: 6px; }
  .tabs button, .subitem, .group { text-align: left; }
  .tabs button.active, .subitem.active, .chips button.active { background: selecteditem; color: selecteditemtext; }
  .shortcut { float: right; opacity: 0.55; font-size: 0.75rem; }
  .accordion { display: grid; gap: 4px; }
  .subitem { padding-left: 18px; }
  .flyout {
    position: absolute;
    left: 64px;
    top: 160px;
    padding: 8px;
    display: grid;
    gap: 4px;
    background: Canvas;
    border: 1px solid color-mix(in srgb, CanvasText 20%, transparent);
    border-radius: 10px;
    box-shadow: 0 8px 24px color-mix(in srgb, black 18%, transparent);
  }
  .resize-handle { position: absolute; right: -3px; top: 0; width: 6px; height: 100%; cursor: col-resize; }
  .model-block { margin-top: auto; display: grid; gap: 4px; font-size: 0.82rem; }
  .model-block select { max-width: 100%; }

  .content-wrap { min-width: 0; }
  .topbar {
    position: sticky;
    top: 0;
    z-index: 5;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 20px;
    background: color-mix(in srgb, Canvas 88%, transparent);
    backdrop-filter: blur(12px);
    border-bottom: 1px solid color-mix(in srgb, CanvasText 10%, transparent);
  }
  .spacer { flex: 1; }
  .model-pill { font-size: 0.8rem; color: GrayText; }
  .settings-entry { position: relative; }
  .tooltip {
    display: none;
    position: absolute;
    top: 100%;
    right: 0;
    margin-top: 6px;
    padding: 4px 8px;
    white-space: nowrap;
    border-radius: 6px;
    background: Canvas;
    border: 1px solid color-mix(in srgb, CanvasText 20%, transparent);
    font-size: 0.78rem;
  }
  .settings-entry:hover .tooltip,
  .settings-entry:focus-visible .tooltip { display: block; }

  .content { padding: 20px; display: grid; gap: 18px; max-width: 1080px; }

  h1, h2, h3, p { margin: 0; }
  h2 { font-size: 1.05rem; }
  h3 { font-size: 0.92rem; }
  .eyebrow { color: GrayText; font-size: 0.82rem; }
  .hint { color: GrayText; font-size: 0.88rem; }
  .message { color: GrayText; }
  .warning { color: color-mix(in srgb, orange 70%, CanvasText); font-size: 0.9rem; }

  button {
    padding: 6px 12px;
    border: 1px solid color-mix(in srgb, CanvasText 22%, transparent);
    border-radius: 8px;
    background: ButtonFace;
    color: ButtonText;
    cursor: pointer;
  }
  button.primary { background: AccentColor; color: AccentColorText; border-color: transparent; }
  button.ghost { background: transparent; border-color: transparent; }
  button:disabled { opacity: 0.45; cursor: not-allowed; }

  input, select, textarea {
    font: inherit;
    padding: 7px 10px;
    border: 1px solid color-mix(in srgb, CanvasText 22%, transparent);
    border-radius: 8px;
    background: Canvas;
    color: CanvasText;
  }
  textarea { resize: vertical; width: 100%; }

  .card {
    padding: 18px;
    border: 1px solid color-mix(in srgb, CanvasText 14%, transparent);
    border-radius: 16px;
    background: color-mix(in srgb, Canvas 94%, CanvasText 6%);
    display: grid;
    gap: 12px;
  }
  .card.compact { padding: 12px 16px; }
  .grid4 { display: grid; grid-template-columns: repeat(auto-fit, minmax(160px, 1fr)); gap: 10px; }
  .grid4 article { padding: 10px; border-radius: 10px; background: color-mix(in srgb, Canvas 90%, CanvasText 10%); display: grid; gap: 4px; }
  .dropzone {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 10px;
    border: 1px dashed color-mix(in srgb, CanvasText 30%, transparent);
    border-radius: 10px;
    font-size: 0.9rem;
  }
  .chips { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; }
  .chips li, .tag {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 3px 8px;
    border-radius: 999px;
    font-size: 0.82rem;
    background: color-mix(in srgb, Canvas 84%, CanvasText 16%);
  }
  ul { margin: 0; padding-left: 18px; }
  .audit { font-size: 0.82rem; color: GrayText; }
  .line-card {
    padding: 12px;
    border-radius: 10px;
    background: color-mix(in srgb, Canvas 90%, CanvasText 10%);
    display: grid;
    gap: 4px;
  }
  .line-title { font-weight: 600; }
  .constraint { font-size: 0.85rem; }
  .trace, .human { margin: 0; white-space: pre-wrap; font-family: ui-monospace, "SF Mono", monospace; font-size: 0.82rem; }
  .actions { display: flex; flex-wrap: wrap; gap: 10px; align-items: center; }
  .between { display: flex; justify-content: space-between; align-items: center; gap: 12px; }

  dl { margin: 0; display: grid; gap: 8px; }
  .row { display: flex; justify-content: space-between; gap: 16px; align-items: baseline; }
  dt { color: GrayText; }
  dd { margin: 0; font-variant-numeric: tabular-nums; }

  progress { width: 100%; height: 10px; }
  table { width: 100%; border-collapse: collapse; font-size: 0.88rem; }
  th, td { text-align: left; padding: 7px 8px; border-bottom: 1px solid color-mix(in srgb, CanvasText 10%, transparent); vertical-align: top; }
  .ops { display: flex; flex-wrap: wrap; gap: 6px; }
  .param-row td { background: color-mix(in srgb, Canvas 88%, CanvasText 12%); font-size: 0.82rem; color: GrayText; }

  .modal-backdrop {
    position: fixed;
    inset: 0;
    z-index: 20;
    display: grid;
    place-items: center;
    padding: 24px;
    background: color-mix(in srgb, black 32%, transparent);
  }
  .modal { max-width: 860px; max-height: 86vh; overflow: auto; width: 100%; background: Canvas; }
</style>