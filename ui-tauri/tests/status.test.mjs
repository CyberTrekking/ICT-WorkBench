import test from 'node:test';
import assert from 'node:assert/strict';
import { statusRows } from '../src/lib/status.js';

test('statusRows maps real core fields without inventing values', () => {
  const rows = statusRows({
    product_name: 'ICT WorkBench',
    registered_slots: 37,
    judgeable_slots: 36,
    evidence_grades: ['E0', 'E1', 'E1-s', 'E2', 'E3'],
  });
  assert.deepEqual(rows, [
    { label: '已登记槽位', value: '37' },
    { label: '可判定槽位', value: '36' },
    { label: '证据等级', value: 'E0 · E1 · E1-s · E2 · E3' },
  ]);
});

test('statusRows returns no rows before core status arrives', () => {
  assert.deepEqual(statusRows(null), []);
});