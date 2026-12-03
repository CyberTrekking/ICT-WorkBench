import { describe, expect, it } from 'vitest';
import { checksum } from './checksum';
import { generateDemands, TEXT_UNIT } from './generate';
import type { ErrorCode, SkuRole } from './types';

/** 与 Rust / Swift 共用的已知向量：任何一端算法写错都会红。 */
const KNOWN_3 = '9214d2dcb76e0f57';
const KNOWN_200 = 'cd976587c3260af8';

describe('Tauri → Svelte 边界', () => {
  it('200 条载荷序列化后 ≥ 102400 字节', () => {
    const items = generateDemands(200);
    const bytes = Buffer.byteLength(JSON.stringify(items), 'utf8');
    expect(bytes).toBeGreaterThanOrEqual(102_400);
    console.log(`SPIKE_BYTES_TS=${bytes}`);
  });

  it('校验和与 Rust / Swift 逐字相等（200 条与 3 条）', () => {
    expect(checksum(generateDemands(3))).toBe(KNOWN_3);
    expect(checksum(generateDemands(200))).toBe(KNOWN_200);
  });

  it('中文与 emoji 往返后逐字相等', () => {
    const items = generateDemands(3);
    const roundTripped = JSON.parse(JSON.stringify(items));
    expect(roundTripped).toEqual(items);
    expect(roundTripped[0].text).toBe(items[0].text);
    expect(roundTripped[0].text.includes('🚀')).toBe(true);
    expect(roundTripped[0].text.includes(TEXT_UNIT)).toBe(true);
  });

  it('枚举字面量与契约一致（非数值序号）', () => {
    const roles: SkuRole[] = [
      'finished',
      'accessory',
      'license',
      'subassembly',
      'bundle',
      'cable',
      'unknown',
    ];
    const codes: ErrorCode[] = ['E0', 'E1', 'E1s', 'E2', 'E3', 'E_NO_HEAD_TABLE'];
    expect(roles).toHaveLength(7);
    expect(codes).toEqual(['E0', 'E1', 'E1s', 'E2', 'E3', 'E_NO_HEAD_TABLE']);
  });
});
