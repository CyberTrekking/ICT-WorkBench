//! 跨语言边界 spike：把 `contracts/type-mapping.yaml` 冻结的四个类型 + 三个函数
//! 用最小代码跑通 UniFFI→Swift 与 Tauri→Svelte，证明 ≥100 KB 载荷可逐字往返。
//!
//! 本 crate 与 `core/` 无关（M0 阶段 R-27 禁止写 core 业务逻辑）；类型定义是契约的
//! 逐字复制，M5 接线时由真实 core 替换。

uniffi::setup_scaffolding!();

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
pub struct Slot {
    pub slot_id: String,
    pub value: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
pub struct Attachment {
    pub file_name: String,
    pub mime: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
pub struct DemandItem {
    pub id: String,
    pub text: String,
    pub slots: Vec<Slot>,
    pub attachments: Vec<Attachment>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
pub enum SkuRole {
    Finished,
    Accessory,
    License,
    Subassembly,
    Bundle,
    Cable,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
pub enum ErrorCode {
    E0,
    E1,
    E1S,
    E2,
    E3,
    ENoHeadTable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
pub enum EvidenceGrade {
    E0,
    E1,
    E1S,
    E2,
    E3,
}

/// 单条文案素材：中文 + ASCII + emoji 混合，用于验证 UTF-8 不被改写。
pub const TEXT_UNIT: &str = "需求场景 接入层 24 口千兆 + 无线覆盖 800 平方米 🚀";

/// 确定性填充：第 i 条的每个字段都由 i 唯一决定。
fn make_item(i: u32) -> DemandItem {
    let repeats = (i % 7 + 3) as usize;
    let text = format!("{}#{}：", TEXT_UNIT, i).repeat(repeats);

    let slot_count = 1 + (i % 4);
    let slots = (0..slot_count)
        .map(|j| Slot {
            slot_id: format!("slot-{}", j),
            value: format!("v-{}-{}", i, j),
            source: "spike".to_string(),
        })
        .collect();

    let attachment_count = i % 2;
    let attachments = (0..attachment_count)
        .map(|_| Attachment {
            file_name: format!("附件-{}.pdf", i),
            mime: "application/pdf".to_string(),
            size: (i as u64) * 137,
        })
        .collect();

    DemandItem {
        id: format!("item-{:05}", i),
        text,
        slots,
        attachments,
    }
}

/// 生成 count 条 DemandItem（确定性）。
#[uniffi::export]
pub fn generate_demands(count: u32) -> Vec<DemandItem> {
    (0..count).map(make_item).collect()
}

/// 原样返回入参，用于往返验证。
#[uniffi::export]
pub fn echo_demands(items: Vec<DemandItem>) -> Vec<DemandItem> {
    items
}

/// FNV-1a 64：逐条按 `id|text|slotCount|attachmentCount\n` 的 UTF-8 字节累加。
/// 三端（Rust / Swift / TS）必须实现完全一致。
#[uniffi::export]
pub fn checksum(items: Vec<DemandItem>) -> String {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;

    let mut hash = OFFSET;
    for item in items {
        let line = format!(
            "{}|{}|{}|{}\n",
            item.id,
            item.text,
            item.slots.len(),
            item.attachments.len()
        );
        for byte in line.as_bytes() {
            hash ^= *byte as u64;
            hash = hash.wrapping_mul(PRIME);
        }
    }
    format!("{:016x}", hash)
}


impl SkuRole {
    /// 契约字符串码：与 sku-roles.yaml::role_enum 逐字一致（小写）。
    pub fn code(self) -> &'static str {
        match self {
            SkuRole::Finished => "finished",
            SkuRole::Accessory => "accessory",
            SkuRole::License => "license",
            SkuRole::Subassembly => "subassembly",
            SkuRole::Bundle => "bundle",
            SkuRole::Cable => "cable",
            SkuRole::Unknown => "unknown",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "finished" => Some(SkuRole::Finished),
            "accessory" => Some(SkuRole::Accessory),
            "license" => Some(SkuRole::License),
            "subassembly" => Some(SkuRole::Subassembly),
            "bundle" => Some(SkuRole::Bundle),
            "cable" => Some(SkuRole::Cable),
            "unknown" => Some(SkuRole::Unknown),
            _ => None,
        }
    }
}

impl ErrorCode {
    /// 契约字符串码：与 error-codes.yaml::required_codes 逐字一致。
    pub fn code(self) -> &'static str {
        match self {
            ErrorCode::E0 => "E0",
            ErrorCode::E1 => "E1",
            ErrorCode::E1S => "E1s",
            ErrorCode::E2 => "E2",
            ErrorCode::E3 => "E3",
            ErrorCode::ENoHeadTable => "E_NO_HEAD_TABLE",
        }
    }
}

/// 枚举**不直接跨 FFI**：uniffi 0.33 生成的枚举按序号 Lower/Lift，违反契约
/// 「禁用数值序号」。跨边界统一走字符串码，两端各自声明契约要求的 String enum。
#[uniffi::export]
pub fn sku_role_codes() -> Vec<String> {
    [
        SkuRole::Finished,
        SkuRole::Accessory,
        SkuRole::License,
        SkuRole::Subassembly,
        SkuRole::Bundle,
        SkuRole::Cable,
        SkuRole::Unknown,
    ]
    .iter()
    .map(|role| role.code().to_string())
    .collect()
}

#[uniffi::export]
pub fn error_code_codes() -> Vec<String> {
    [
        ErrorCode::E0,
        ErrorCode::E1,
        ErrorCode::E1S,
        ErrorCode::E2,
        ErrorCode::E3,
        ErrorCode::ENoHeadTable,
    ]
    .iter()
    .map(|code| code.code().to_string())
    .collect()
}

#[uniffi::export]
pub fn sku_role_code(role: SkuRole) -> String {
    role.code().to_string()
}

#[uniffi::export]
pub fn error_code_code(code: ErrorCode) -> String {
    code.code().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_of_200_items_is_at_least_100kb() {
        let items = generate_demands(200);
        let bytes = serde_json::to_vec(&items).expect("serialize");
        assert!(
            bytes.len() >= 102_400,
            "200 条序列化仅 {} 字节，未达 100 KB",
            bytes.len()
        );
    }

    #[test]
    fn echo_round_trips_byte_for_byte() {
        let items = generate_demands(200);
        let echoed = echo_demands(items.clone());
        assert_eq!(items, echoed);
        assert_eq!(
            serde_json::to_vec(&items).unwrap(),
            serde_json::to_vec(&echoed).unwrap()
        );
    }

    #[test]
    fn utf8_text_preserved() {
        let items = generate_demands(3);
        assert!(items[0].text.contains('🚀'));
        assert!(items[0].text.contains("接入层"));
        assert_eq!(items[0].text, make_item(0).text);
    }

    #[test]
    fn codes_match_contract_values() {
        assert_eq!(
            sku_role_codes(),
            vec![
                "finished", "accessory", "license", "subassembly", "bundle", "cable", "unknown"
            ]
        );
        assert_eq!(
            error_code_codes(),
            vec!["E0", "E1", "E1s", "E2", "E3", "E_NO_HEAD_TABLE"]
        );
        for role in [
            SkuRole::Finished,
            SkuRole::Accessory,
            SkuRole::License,
            SkuRole::Subassembly,
            SkuRole::Bundle,
            SkuRole::Cable,
            SkuRole::Unknown,
        ] {
            assert_eq!(SkuRole::from_code(role.code()), Some(role));
        }
    }

    #[test]
    fn known_vector_is_stable() {
        // 三端共用同一期望值：任何一端算法写错都会红。
        assert_eq!(checksum(generate_demands(3)), KNOWN_CHECKSUM_3);
    }

    #[test]
    fn known_vector_of_200_is_stable() {
        assert_eq!(checksum(generate_demands(200)), KNOWN_CHECKSUM_200);
    }

    const KNOWN_CHECKSUM_3: &str = "9214d2dcb76e0f57";
    const KNOWN_CHECKSUM_200: &str = "cd976587c3260af8";
}
