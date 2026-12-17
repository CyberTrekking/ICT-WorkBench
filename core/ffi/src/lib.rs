//! 双 UI 壳的只读 FFI 入口（M5）。
//!
//! 该 crate 只把 core 已经算好的只读结果交给 UI 壳，不承载业务规则；
//! Swift 走 UniFFI，Tauri 命令层走 serde JSON，二者调用同一组 core 函数。
//! 枚举不跨 FFI 传序号，统一用契约字符串（见 contracts/type-mapping.yaml 的跨语言 spike 结论）。

use serde_json::Value;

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

/// 一条结构化槽位约束（来自 core 解析出的需求 JSON；字段只做展示映射）。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, serde::Serialize)]
pub struct DemandConstraint {
    pub slot: String,
    /// 比较方式契约字符串：`at_least` / `at_most` / `present` / `demand`。
    pub comparator: String,
    /// 数值或布尔值的展示文本（由 core 产出的 JSON 字段直接格式化）。
    pub value: String,
}

/// 解析出来的一层需求。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, serde::Serialize)]
pub struct DemandLinePreview {
    pub label: String,
    pub class: String,
    pub qty: u32,
    pub hard: Vec<DemandConstraint>,
    pub expect: Vec<DemandConstraint>,
    pub port_basis: Option<String>,
}

/// 文本需求解析预览：与 `parse_demand_text` 同一实现（规则先跑，必要时内置最小模型归一化）。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, serde::Serialize)]
pub struct DemandPreview {
    /// `parsed`（规则直接解析）/ `normalized`（经模型归一化后解析）/ `refused`（按核心口径拒答）。
    pub status: String,
    /// core 生成给客户看的核对清单（UI 原样展示，不改写）。
    pub human: String,
    /// 发生归一化/回退时的可观测摘要行（来自 core，UI 原样展示）。
    pub normalization_line: Option<String>,
    pub lines: Vec<DemandLinePreview>,
    pub parse_notes: Vec<String>,
    pub out_of_scope: Vec<String>,
    pub beyond_capacity: Vec<String>,
    pub error: Option<String>,
}

fn number_text(v: &Value) -> String {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else if let Some(f) = n.as_f64() {
                if f.fract() == 0.0 {
                    format!("{f:.0}")
                } else {
                    f.to_string()
                }
            } else {
                n.to_string()
            }
        }
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        other => other.to_string(),
    }
}

fn hard_constraint(item: &Value) -> DemandConstraint {
    let slot = item
        .get("slot")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let (comparator, value) = if let Some(v) = item.get("at_least") {
        ("at_least", number_text(v))
    } else if let Some(v) = item.get("at_most") {
        ("at_most", number_text(v))
    } else if item.get("present").and_then(Value::as_bool).unwrap_or(false) {
        ("present", "true".to_string())
    } else {
        ("unknown", String::new())
    };
    DemandConstraint {
        slot,
        comparator: comparator.to_string(),
        value,
    }
}

fn expect_constraint(item: &Value) -> DemandConstraint {
    DemandConstraint {
        slot: item
            .get("slot")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        comparator: "demand".to_string(),
        value: item.get("demand").map(number_text).unwrap_or_default(),
    }
}

fn string_array(obj: &Value, key: &str) -> Vec<String> {
    obj.get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn line_preview(item: &Value) -> DemandLinePreview {
    let hard = item
        .get("hard")
        .and_then(Value::as_array)
        .map(|items| items.iter().map(hard_constraint).collect())
        .unwrap_or_default();
    let expect = item
        .get("expect")
        .and_then(Value::as_array)
        .map(|items| items.iter().map(expect_constraint).collect())
        .unwrap_or_default();
    DemandLinePreview {
        label: item
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        class: item
            .get("class")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        qty: item.get("qty").and_then(Value::as_u64).unwrap_or(1) as u32,
        hard,
        expect,
        port_basis: item
            .get("port_basis")
            .and_then(Value::as_str)
            .map(ToString::to_string),
    }
}

fn preview_from_value(
    status: &str,
    human: String,
    normalization_line: Option<String>,
    demand: &Value,
    error: Option<String>,
) -> DemandPreview {
    let lines = demand
        .get("lines")
        .and_then(Value::as_array)
        .map(|items| items.iter().map(line_preview).collect())
        .unwrap_or_default();
    DemandPreview {
        status: status.to_string(),
        human,
        normalization_line,
        lines,
        parse_notes: string_array(demand, "parse_notes"),
        out_of_scope: string_array(demand, "out_of_scope"),
        beyond_capacity: string_array(demand, "beyond_capacity"),
        error,
    }
}

/// 双壳共享的文本需求解析预览：与 `parse_demand_text` 走同一套 core 规则 + 内置模型回退。
/// 不读库、不联网；端口能力表按 core 既有口径（`ICTWB_CAPACITY` / `.local/port-capacity.tsv`，
/// 读不到时按默认不剔人并保持与 CLI 相同行为），不写盘。
#[uniffi::export]
pub fn parse_demand_preview(text: String) -> DemandPreview {
    let (cap, _warning) = ictwb_ingest::text_request::load_capacity(None);
    match ictwb_ingest::text_request::parse_text(&text, &cap) {
        ictwb_ingest::text_request::TextParseOutcome::Parsed {
            human,
            demand,
            normalization_line,
        } => {
            let status = if normalization_line.is_some() {
                "normalized"
            } else {
                "parsed"
            };
            preview_from_value(status, human, normalization_line, &demand, None)
        }
        ictwb_ingest::text_request::TextParseOutcome::Refused {
            human,
            normalization_line,
            error,
        } => DemandPreview {
            status: "refused".to_string(),
            human,
            normalization_line,
            lines: Vec::new(),
            parse_notes: Vec::new(),
            out_of_scope: Vec::new(),
            beyond_capacity: Vec::new(),
            error: Some(error),
        },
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

    #[test]
    fn parse_demand_preview_uses_real_core_rule_parser() {
        let preview = parse_demand_preview("办公楼需要2台24个千兆电口接入交换机".to_string());
        assert_eq!(preview.status, "parsed");
        assert!(preview.normalization_line.is_none());
        assert!(preview.error.is_none());
        assert!(preview.human.contains("按层清单"));
        assert_eq!(preview.lines.len(), 1);
        let line = &preview.lines[0];
        assert_eq!(line.class, "switch");
        assert_eq!(line.qty, 2);
        assert_eq!(line.hard.len(), 1);
        assert_eq!(line.hard[0].slot, "copper_gige_ports");
        assert_eq!(line.hard[0].comparator, "at_least");
        assert_eq!(line.hard[0].value, "24");
    }

    #[test]
    fn parse_demand_preview_uses_builtin_normalizer_and_reports_trace() {
        let preview = parse_demand_preview(
            "麻烦帮忙办公楼需要两台廿四个网线插口接入交换器，谢谢".to_string(),
        );
        assert_eq!(preview.status, "normalized");
        let trace = preview.normalization_line.as_deref().unwrap_or_default();
        assert!(trace.contains("结果=已采用"));
        assert!(trace.contains("rule_result=reparsed_ok"));
        assert_eq!(preview.lines.len(), 1);
        assert_eq!(preview.lines[0].qty, 2);
        assert_eq!(preview.lines[0].hard[0].slot, "copper_ports");
        assert_eq!(preview.lines[0].hard[0].value, "24");
    }

    #[test]
    fn parse_demand_preview_refuses_without_inventing_lines() {
        let preview = parse_demand_preview("交换机6台".to_string());
        assert_eq!(preview.status, "refused");
        assert!(preview.lines.is_empty());
        assert!(preview.error.as_deref().is_some_and(|e| !e.is_empty()));
        let trace = preview.normalization_line.as_deref().unwrap_or_default();
        assert!(trace.contains("结果=回退"));
    }
}
