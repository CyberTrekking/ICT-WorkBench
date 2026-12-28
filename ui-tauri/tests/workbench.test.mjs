import assert from 'node:assert/strict';
import test from 'node:test';
import {
  auditEntry,
  canRunPlan,
  completeness,
  exportTargetName,
  filterSkus,
  fuzzyFilterSkus,
  formatAudit,
  missingParams,
  money,
  readPriceSource,
  readFlag,
  statusLabel,
  roleLabel,
  relationLabel,
  scopeLabel,
  classLabel,
  slotLabel,
  tierLabel,
  writePriceSource,
  priceForSource,
  writeFlag,
  prefillRefinementPatch,
  canAddSkuCase,
  LOCAL_LLM_PROVIDERS,
  localLlmPreset,
  parseAssemblyItems,
  defaultChassisPsu,
} from '../src/lib/workbench.js';

function memoryStorage() {
  const map = new Map();
  return {
    getItem: (k) => (map.has(k) ? map.get(k) : null),
    setItem: (k, v) => map.set(k, String(v)),
  };
}

test('tierLabel / money / statusLabel 只做展示映射', () => {
  assert.equal(tierLabel('economy'), '经济');
  assert.equal(tierLabel('balanced'), '均衡');
  assert.equal(tierLabel('performance'), '性能');
  assert.equal(money(1234.5), '1234.50');
  assert.equal(money(null), '—');
  assert.equal(statusLabel('parsed'), '已解析');
  assert.equal(statusLabel('refused'), '未解析');
  assert.equal(roleLabel('finished'), '成品整机');
  assert.equal(roleLabel('accessory'), '配件');
  assert.equal(relationLabel('equivalent'), '等价');
  assert.equal(relationLabel('successor'), '升级 / 后继');
  assert.equal(scopeLabel('ask'), '仅做提示');
  assert.equal(classLabel('chassis'), '框式交换机');
  assert.equal(slotLabel('copper_gige_ports'), '千兆电口数');
  assert.equal(slotLabel('unknown_slot'), 'unknown_slot');
});

test('completeness 与 canRunPlan 只读 core 返回字段', () => {
  assert.equal(completeness(null, null), 0);
  assert.equal(completeness({ status: 'refused', lines: [] }, null), 0);
  assert.equal(completeness({ status: 'parsed', lines: [1] }, null), 60);
  assert.equal(completeness({ status: 'parsed', lines: [1] }, { tiers: [{ tier: 'economy' }] }), 100);
  assert.equal(canRunPlan({ status: 'refused', lines: [] }), false);
  assert.equal(canRunPlan({ status: 'parsed', lines: [{}] }), true);
});

test('filterSkus 按表头字段筛选且支持角色过滤', () => {
  const skus = [
    { sku: 'A-1', series: 'S1', role: 'finished', note: '' },
    { sku: 'B-2', series: 'S2', role: 'license', note: 'x' },
  ];
  assert.equal(filterSkus(skus, 'a-1', '').length, 1);
  assert.equal(filterSkus(skus, '', 'license')[0].sku, 'B-2');
  assert.equal(filterSkus(skus, 's2', 'finished').length, 0);
});

test('missingParams 列出空值槽位', () => {
  const sku = { params: [{ slot: 'a', value: '1' }, { slot: 'b', value: '' }] };
  assert.deepEqual(missingParams(sku).map((p) => p.slot), ['b']);
});

test('价格列来源切换与显示开关本地记忆生效', () => {
  const storage = memoryStorage();
  assert.equal(readPriceSource(storage, 'unit'), 'user');
  assert.equal(readPriceSource(storage, 'cost'), 'engineer');
  assert.equal(writePriceSource(storage, 'unit', 'normal'), 'normal');
  assert.equal(readPriceSource(storage, 'unit'), 'normal');
  assert.equal(writePriceSource(storage, 'unit', 'weird'), 'user');
  assert.equal(readPriceSource(storage, 'unit'), 'user');
  assert.equal(priceForSource({ price: 100, cost: 60 }, 'unit', 'user'), 100);
  assert.equal(priceForSource({ price: 100, cost: 60 }, 'unit', 'core'), null);
  assert.equal(priceForSource({ price: 100, cost: 60 }, 'cost', 'engineer'), 60);
  assert.equal(priceForSource({ price: 100, cost: 60 }, 'cost', 'core'), null);
  assert.equal(readFlag(storage, 'k', true), true);
  writeFlag(storage, 'k', false);
  assert.equal(readFlag(storage, 'k', true), false);
  assert.equal(readFlag(undefined, 'k', true), true);
});

test('导出文件名与审计文案', () => {
  assert.equal(exportTargetName('economy'), 'ictwb-economy-external.csv');
  const entry = auditEntry('人工确认', '经济 · 接入 · A-1 × 2');
  assert.match(formatAudit(entry), /人工确认 · 经济 · 接入 · A-1 × 2$/);
});


test('fuzzyFilterSkus 支持子串、缩写模糊匹配并优先精确型号', () => {
  const skus = [
    { sku: 'NX-AP162(E)', series: 'EAP', role: 'finished', note: '放装 AP' },
    { sku: 'NX-AP162(G) V2', series: 'EAP', role: 'finished', note: '放装 AP' },
    { sku: 'NX-AP172(MG)', series: 'EAP', role: 'finished', note: '高密 AP' },
    { sku: 'NX-SW210GC-P', series: 'ES', role: 'finished', note: '接入交换机' },
    { sku: 'NX-AP162(E)-LIC', series: 'EAP', role: 'license', note: '授权' },
  ];
  assert.deepEqual(fuzzyFilterSkus(skus, 'ap162', '').map((s) => s.sku), ['NX-AP162(E)', 'NX-AP162(G) V2', 'NX-AP162(E)-LIC']);
  assert.equal(fuzzyFilterSkus(skus, 'ap 162', 'finished').length, 2);
  assert.equal(fuzzyFilterSkus(skus, 'ap162e', 'finished')[0].sku, 'NX-AP162(E)');
  assert.equal(fuzzyFilterSkus(skus, 'nx172mg', 'finished')[0].sku, 'NX-AP172(MG)');
  assert.equal(fuzzyFilterSkus(skus, 'sw210', 'finished')[0].sku, 'NX-SW210GC-P');
  assert.equal(fuzzyFilterSkus(skus, '不存在的型号xyz', '').length, 0);
});

test('prefillRefinementPatch 清空旧覆盖并应用新 prefill（外部重解析并生成方案）', () => {
  const patch = prefillRefinementPatch(
    { scene: '酒店 / 公寓', scopes: ['无线覆盖'], panel_rooms: '12', camera_count: '' },
    { answers: { q_place: '旧场景', q_other: '保留' }, wiredPoints: '', indoorZones: '', outdoorZones: '' },
  );
  assert.deepEqual(patch.confirmed, {});
  assert.deepEqual(patch.rowOverrides, {});
  assert.deepEqual(patch.partOverridePayloads, {});
  assert.deepEqual(patch.excludedAutoLayers, []);
  assert.equal(patch.answers.q_place, '酒店 / 公寓');
  assert.equal(patch.answers.q_other, '保留');
  assert.equal(patch.cameraCount, '');
  assert.equal(patch.panelRooms, '12');
  assert.deepEqual(patch.scopes, ['无线覆盖']);
  const noPrefill = prefillRefinementPatch({ scene: '', scopes: [], panel_rooms: '', camera_count: '' }, {});
  assert.deepEqual(noPrefill, { confirmed: {}, rowOverrides: {}, partOverridePayloads: {}, excludedAutoLayers: [] });
  const cameraOnly = prefillRefinementPatch({ scene: '', scopes: [], panel_rooms: '', camera_count: '8' }, { answers: {} });
  assert.equal(cameraOnly.cameraCount, '8');
  assert.deepEqual(cameraOnly.scopes, ['监控网']);
});

test('canAddSkuCase 只允许已改型号或已有覆盖的清单加入案例', () => {
  assert.equal(canAddSkuCase('OLD', 'OLD', false), false);
  assert.equal(canAddSkuCase('OLD', 'OLD', true), true);
  assert.equal(canAddSkuCase('NEW', 'OLD', false), true);
  assert.equal(canAddSkuCase('', 'OLD', false), false);
});

test('本机大模型预设覆盖主流本机方案且显示状态可区分', () => {
  assert.deepEqual(LOCAL_LLM_PROVIDERS.map((p) => p.id), ['ollama', 'lmstudio', 'llamacpp', 'vllm', 'custom']);
  assert.equal(localLlmPreset('ollama').label, 'Ollama');
  assert.equal(localLlmPreset('unknown').id, 'ollama');
  assert.equal(localLlmPreset('lmstudio', [{ id: 'ollama', label: 'Ollama' }, { id: 'lmstudio', label: 'LM Studio', base_url: 'preset-url' }]).base_url, 'preset-url');
  assert.equal(statusLabel('local_llm'), '本机大模型解析');
});

test('defaultChassisPsu 默认选第一个可选电源而不是不配', () => {
  const psus = [{ sku: 'MODEL-0566', label: 'MODEL-0566' }, { sku: 'MODEL-0570' }];
  assert.equal(defaultChassisPsu(psus, ''), 'MODEL-0566');
  assert.equal(defaultChassisPsu(psus, 'MODEL-0570'), 'MODEL-0570');
  assert.equal(defaultChassisPsu(psus, 'OLD-PSU'), 'MODEL-0566');
  assert.equal(defaultChassisPsu([], ''), '');
});

test('parseAssemblyItems 兼容人工改子件后的带标签装配说明', () => {
  const auto = parseAssemblyItems('组合型整机：MODEL-0533×1 + MODEL-0119×2 + MODEL-0566×1；板卡 2 块');
  const manual = parseAssemblyItems('组合型整机：机箱 MODEL-0533 + 引擎 MODEL-0138 + 板卡 MODEL-0119×2 + 电源 MODEL-0566×1（人工改子件）');
  assert.deepEqual(auto, [['MODEL-0533', 1], ['MODEL-0119', 2], ['MODEL-0566', 1]]);
  assert.deepEqual(manual, [['MODEL-0533', 1], ['MODEL-0138', 1], ['MODEL-0119', 2], ['MODEL-0566', 1]]);
});
