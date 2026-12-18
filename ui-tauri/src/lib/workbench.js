/**
 * 展示层辅助函数：只做排版、筛选显示、本地记忆读写；不解析需求、不选型、不打分。
 */
export const PRICE_SOURCE_KEYS = {
  unit: 'ictwb.library.priceSource.unit',
  cost: 'ictwb.library.priceSource.cost',
};
export const TRANSPARENCY_KEY = 'ictwb.display.transparency';
export const MOTION_KEY = 'ictwb.display.motion';

export const TABS = [
  { id: 'plan', label: '出方案', key: '⌘1' },
  { id: 'library', label: '产品库', key: '⌘2' },
  { id: 'settings', label: '设置', key: '⌘3' },
];

export const LIBRARY_VIEWS = [
  { id: 'specs', label: '型号规格与报价' },
  { id: 'subs', label: '替代兼容图谱' },
  { id: 'cases', label: '规则与案例' },
];

export function tierLabel(key) {
  if (key === 'economy') return '经济';
  if (key === 'balanced') return '均衡';
  if (key === 'performance') return '性能';
  return key ?? '';
}

export function money(value) {
  if (typeof value !== 'number' || Number.isNaN(value)) return '—';
  return value.toFixed(2);
}

export function percent(value) {
  const n = Math.max(0, Math.min(100, Number(value) || 0));
  return `${Math.round(n)}%`;
}

export function completeness(demandPreview, plan) {
  if (plan) return plan.tiers.length > 0 ? 100 : 0;
  if (!demandPreview) return 0;
  if (demandPreview.status === 'refused') return 0;
  return demandPreview.lines.length > 0 ? 60 : 0;
}

export function canRunPlan(demandPreview) {
  return Boolean(demandPreview && demandPreview.status !== 'refused' && demandPreview.lines.length > 0);
}

export function statusLabel(status) {
  if (status === 'parsed') return '已解析';
  if (status === 'normalized') return '归一化后解析';
  if (status === 'refused') return '未解析';
  if (status === 'error') return '调用失败';
  return status ?? '';
}

export function filterSkus(skus, query, role) {
  const q = String(query ?? '').trim().toLowerCase();
  return (skus ?? []).filter((s) => {
    if (role && s.role !== role) return false;
    if (!q) return true;
    return [s.sku, s.series, s.role, s.note]
      .filter(Boolean)
      .some((field) => String(field).toLowerCase().includes(q));
  });
}

export function rolesOf(skus) {
  return [...new Set((skus ?? []).map((s) => s.role).filter(Boolean))];
}

export function missingParams(sku) {
  return (sku?.params ?? []).filter((p) => !String(p.value ?? '').trim());
}

export function hasManualEntry(sku) {
  return (sku?.params ?? []).some((p) => p.manual_entry);
}

export const PRICE_SOURCES = [
  { id: 'user', label: '用户参考价' },
  { id: 'core', label: '核心分销渠道参考价' },
  { id: 'normal', label: '普通渠道参考价' },
  { id: 'engineer', label: '工程商参考价' },
];

export function defaultPriceSource(slot) {
  return slot === 'cost' ? 'engineer' : 'user';
}

export function readPriceSource(storage, slot) {
  const def = defaultPriceSource(slot);
  try {
    const v = storage?.getItem(PRICE_SOURCE_KEYS[slot]);
    return PRICE_SOURCES.some((s) => s.id === v) ? v : def;
  } catch {
    return def;
  }
}

export function writePriceSource(storage, slot, value) {
  const v = PRICE_SOURCES.some((s) => s.id === value) ? value : defaultPriceSource(slot);
  try {
    storage?.setItem(PRICE_SOURCE_KEYS[slot], v);
  } catch {
    /* 本地记忆不可用时本次会话仍生效 */
  }
  return v;
}

export function priceForSource(sku, slot, sourceId) {
  if (slot === 'unit') return sourceId === 'user' ? sku?.price ?? null : null;
  return sourceId === 'engineer' || sourceId === 'normal' ? sku?.cost ?? null : null;
}

export function readFlag(storage, key, fallback = true) {
  try {
    const raw = storage?.getItem(key);
    if (raw === '0') return false;
    if (raw === '1') return true;
  } catch {
    /* 忽略 */
  }
  return fallback;
}

export function writeFlag(storage, key, value) {
  try {
    storage?.setItem(key, value ? '1' : '0');
  } catch {
    /* 忽略 */
  }
  return Boolean(value);
}

export function exportTargetName(tierKey) {
  return `ictwb-${tierKey}-external.csv`;
}

export function auditEntry(action, detail) {
  return {
    at: new Date().toISOString(),
    action,
    detail,
  };
}

export function formatAudit(entry) {
  return `${entry.at} · ${entry.action} · ${entry.detail}`;
}