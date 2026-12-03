//! Tauri 端的核心逻辑（不依赖 tauri，便于单测与快速编译）。
//! 类型定义与 `spikes/uniffi-swift/src/lib.rs` 逐字一致——spike 阶段允许复制，
//! M5 接线时两处都替换为真实 core。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slot {
    pub slot_id: String,
    pub value: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub file_name: String,
    pub mime: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemandItem {
    pub id: String,
    pub text: String,
    pub slots: Vec<Slot>,
    pub attachments: Vec<Attachment>,
}

/// 单一文案素材：中文 + ASCII + emoji，三端逐字相同。
pub const TEXT_UNIT: &str = "需求场景 接入层 24 口千兆 + 无线覆盖 800 平方米 🚀";

fn make_item(i: u32) -> DemandItem {
    let repeats = (i % 7 + 3) as usize;
    let text = format!("{}#{}：", TEXT_UNIT, i).repeat(repeats);

    let slots = (0..1 + (i % 4))
        .map(|j| Slot {
            slot_id: format!("slot-{}", j),
            value: format!("v-{}-{}", i, j),
            source: "spike".to_string(),
        })
        .collect();

    let attachments = (0..i % 2)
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

pub fn generate_demands(count: u32) -> Vec<DemandItem> {
    (0..count).map(make_item).collect()
}

pub fn echo_demands(items: Vec<DemandItem>) -> Vec<DemandItem> {
    items
}

/// FNV-1a 64，与 Rust(uniffi) / Swift / TS 四处实现完全一致。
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_of_200_items_is_at_least_100kb() {
        let bytes = serde_json::to_vec(&generate_demands(200)).unwrap();
        assert!(bytes.len() >= 102_400, "仅 {} 字节", bytes.len());
    }

    #[test]
    fn known_vectors_match_other_languages() {
        assert_eq!(checksum(generate_demands(3)), "9214d2dcb76e0f57");
        assert_eq!(checksum(generate_demands(200)), "cd976587c3260af8");
    }

    #[test]
    fn echo_round_trips() {
        let items = generate_demands(200);
        assert_eq!(items, echo_demands(items.clone()));
    }

    #[test]
    fn utf8_preserved() {
        let items = generate_demands(3);
        assert!(items[0].text.contains('🚀'));
        assert!(items[0].text.contains("接入层"));
    }
}
