import { classLabel, slotLabel } from './workbench.js';

/**
 * 把 core 返回的解析预览字段映射成展示文案。只做字段到文案的映射，不做解析或选型判断。
 */
export function statusLabel(status) {
  if (status === 'parsed') return '已解析';
  if (status === 'normalized') return '归一化后解析';
  if (status === 'semantic') return '语义兜底后解析';
  if (status === 'clarify') return '需补充数量';
  if (status === 'refused') return '未解析';
  return status ?? '';
}

/**
 * @param {{ slot: string, comparator: string, value: string }} item
 * @returns {string}
 */
export function constraintLabel(item) {
  if (!item) return '';
  if (item.comparator === 'at_least') return `${slotLabel(item.slot)} ≥ ${item.value}`;
  if (item.comparator === 'at_most') return `${slotLabel(item.slot)} ≤ ${item.value}`;
  if (item.comparator === 'present') return `${slotLabel(item.slot)} 必须存在`;
  if (item.comparator === 'demand') return `${slotLabel(item.slot)} 期望 ${item.value}`;
  return `${slotLabel(item.slot)} ${item.comparator} ${item.value}`;
}

/**
 * @param {{ label: string, class: string, qty: number }} line
 * @returns {string}
 */
export function lineTitle(line) {
  if (!line) return '';
  const cls = line.class ? classLabel(line.class) : '—';
  return `${line.label} · ${cls} · ${line.qty} 台`;
}
