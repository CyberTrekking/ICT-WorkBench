//! 双 UI 壳的只读 FFI 入口（M5 第一项）。
//!
//! 该 crate 只把 core 已经算好的只读状态交给 UI 壳，不承载业务规则；
//! Swift 走 UniFFI，Tauri 命令层走 serde JSON，二者调用同一个 `engine_status()`。
//! 枚举不跨 FFI 传序号，统一用契约字符串（见 contracts/type-mapping.yaml 的跨语言 spike 结论）。

uniffi::setup_scaffolding!();

/// 产品名是壳展示的固定标识，不是业务数据。
pub const PRODUCT_NAME: &str = "ICT WorkBench";

/// 只读核心状态。字段全部由 core 常量/函数计算，不含任何演示值。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, serde::Serialize)]
pub struct EngineStatus {
    pub product_name: String,
    /// `core/match` 已登记的能力槽位数。
    pub registered_slots: u32,
    /// 其中真正有判定权的槽位数（排除 `rule_only` / 未登记）。
    pub judgeable_slots: u32,
    /// 证据等级契约字面量（来自 `core/schema::GRADE_LABELS`）。
    pub evidence_grades: Vec<String>,
}

/// 双壳共享的只读查询：只读 core 常量与白名单，不读库、不联网、不写盘。
#[uniffi::export]
pub fn engine_status() -> EngineStatus {
    let registered = ictwb_match::REGISTERED_SLOTS;
    let judgeable = registered
        .iter()
        .filter(|slot| ictwb_match::slot_judgeable(slot))
        .count();
    EngineStatus {
        product_name: PRODUCT_NAME.to_string(),
        registered_slots: registered.len() as u32,
        judgeable_slots: judgeable as u32,
        evidence_grades: ictwb_schema::GRADE_LABELS
            .iter()
            .map(|grade| (*grade).to_string())
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_status_reads_real_core_constants() {
        let status = engine_status();
        assert_eq!(status.product_name, PRODUCT_NAME);
        assert_eq!(
            status.registered_slots as usize,
            ictwb_match::REGISTERED_SLOTS.len()
        );
        assert!(status.registered_slots > 0);
        assert!(status.judgeable_slots <= status.registered_slots);
        assert_eq!(
            status.evidence_grades,
            vec!["E0", "E1", "E1-s", "E2", "E3"]
                .into_iter()
                .map(String::from)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn engine_status_is_stable_across_calls() {
        assert_eq!(engine_status(), engine_status());
    }
}