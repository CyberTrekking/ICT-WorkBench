import type { DemandItem } from './types';

/** 与 Rust `TEXT_UNIT` 逐字相同（含 emoji，用于验证 UTF-8）。 */
export const TEXT_UNIT = '需求场景 接入层 24 口千兆 + 无线覆盖 800 平方米 🚀';

function makeItem(i: number): DemandItem {
  const repeats = (i % 7) + 3;
  const text = `${TEXT_UNIT}#${i}：`.repeat(repeats);

  const slotCount = 1 + (i % 4);
  const slots = Array.from({ length: slotCount }, (_, j) => ({
    slot_id: `slot-${j}`,
    value: `v-${i}-${j}`,
    source: 'spike',
  }));

  const attachmentCount = i % 2;
  const attachments = Array.from({ length: attachmentCount }, () => ({
    file_name: `附件-${i}.pdf`,
    mime: 'application/pdf',
    size: i * 137,
  }));

  return {
    id: `item-${String(i).padStart(5, '0')}`,
    text,
    slots,
    attachments,
  };
}

/** 确定性生成，与 Rust `generate_demands` 逐字节等价。 */
export function generateDemands(count: number): DemandItem[] {
  return Array.from({ length: count }, (_, i) => makeItem(i));
}
