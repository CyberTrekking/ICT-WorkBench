/// 与 Rust `DemandItem` 逐字段对应（serde 默认 snake_case，Tauri invoke 传 JSON）。
export interface Slot {
  slot_id: string;
  value: string;
  source: string;
}

export interface Attachment {
  file_name: string;
  mime: string;
  size: number;
}

export interface DemandItem {
  id: string;
  text: string;
  slots: Slot[];
  attachments: Attachment[];
}

/** 契约要求的小写字面量（sku-roles.yaml::role_enum）。 */
export type SkuRole =
  | 'finished'
  | 'accessory'
  | 'license'
  | 'subassembly'
  | 'bundle'
  | 'cable'
  | 'unknown';

/** 契约错误码（error-codes.yaml::required_codes）。 */
export type ErrorCode = 'E0' | 'E1' | 'E1s' | 'E2' | 'E3' | 'E_NO_HEAD_TABLE';

export type EvidenceGrade = 'E0' | 'E1' | 'E1s' | 'E2' | 'E3';
