import type { DemandItem } from './types';

const OFFSET = 0xcbf29ce484222325n;
const PRIME = 0x100000001b3n;
const MASK = 0xffffffffffffffffn;

/**
 * FNV-1a 64：逐条按 `id|text|slotCount|attachmentCount\n` 的 UTF-8 字节累加。
 * 必须用 BigInt——Number 只能精确到 2^53，会把 64 位哈希算错。
 */
export function checksum(items: DemandItem[]): string {
  const encoder = new TextEncoder();
  let hash = OFFSET;

  for (const item of items) {
    const line = `${item.id}|${item.text}|${item.slots.length}|${item.attachments.length}\n`;
    for (const byte of encoder.encode(line)) {
      hash ^= BigInt(byte);
      hash = (hash * PRIME) & MASK;
    }
  }

  return hash.toString(16).padStart(16, '0');
}
