import assert from 'node:assert/strict';
import test from 'node:test';
import {
  auditEntry,
  canRunPlan,
  completeness,
  exportTargetName,
  filterSkus,
  formatAudit,
  missingParams,
  money,
  readPriceSource,
  readFlag,
  statusLabel,
  tierLabel,
  writePriceSource,
  priceForSource,
  writeFlag,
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
