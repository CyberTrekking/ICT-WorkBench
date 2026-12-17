import test from 'node:test';
import assert from 'node:assert/strict';
import { constraintLabel, lineTitle, statusLabel } from '../src/lib/preview.js';

test('statusLabel maps core status strings to display labels', () => {
  assert.equal(statusLabel('parsed'), '已解析');
  assert.equal(statusLabel('normalized'), '归一化后解析');
  assert.equal(statusLabel('refused'), '未解析');
  assert.equal(statusLabel(''), '');
});

test('constraintLabel maps core comparator fields without changing values', () => {
  assert.equal(
    constraintLabel({ slot: 'copper_gige_ports', comparator: 'at_least', value: '24' }),
    'copper_gige_ports ≥ 24',
  );
  assert.equal(
    constraintLabel({ slot: 'poe_port_w', comparator: 'at_most', value: '30' }),
    'poe_port_w ≤ 30',
  );
  assert.equal(
    constraintLabel({ slot: 'wifi', comparator: 'present', value: 'true' }),
    'wifi 必须存在',
  );
  assert.equal(
    constraintLabel({ slot: 'wifi_rate_mbps', comparator: 'demand', value: '1200' }),
    'wifi_rate_mbps 期望 1200',
  );
});

test('lineTitle maps a real core parse line for display', () => {
  assert.equal(
    lineTitle({ label: '有线接入', class: 'switch', qty: 2 }),
    '有线接入 · switch · 2 台',
  );
  assert.equal(lineTitle({ label: '未分类', class: '', qty: 1 }), '未分类 · — · 1 台');
});
