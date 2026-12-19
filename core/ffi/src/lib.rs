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
    /// 端口能力表读不到时的降级提示（V112 观察 1：不再丢弃 `load_capacity` warning）。
    pub capacity_warning: Option<String>,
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
        capacity_warning: None,
    }
}

/// 双壳共享的文本需求解析预览：与 `parse_demand_text` 走同一套 core 规则 + 内置模型回退。
/// 不读库、不联网；端口能力表按 core 既有口径（`ICTWB_CAPACITY` / `.local/port-capacity.tsv`，
/// 读不到时按默认不剔人并保持与 CLI 相同行为），不写盘。
#[uniffi::export]
pub fn parse_demand_preview(text: String) -> DemandPreview {
    let (cap, warning) = ictwb_ingest::text_request::load_capacity(None);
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
            let mut preview = preview_from_value(status, human, normalization_line, &demand, None);
            preview.capacity_warning = warning;
            preview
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
            capacity_warning: warning,
        },
    }
}


/// 键值展示行（设置页只读展示 core 配置，不在 UI 重算）。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, serde::Serialize)]
pub struct ValueRow {
    pub label: String,
    pub value: String,
}

/// 补参问题（UI-P04：只展示 core 给出的问题与选项，最多 3 题）。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, serde::Serialize)]
pub struct AskQuestionView {
    pub id: String,
    pub text: String,
    pub options: Vec<String>,
    pub fills: Vec<String>,
}

/// 设置页 / 引擎信息只读快照（D-776）。
#[derive(Debug, Clone, PartialEq, uniffi::Record, serde::Serialize)]
pub struct SettingsSnapshot {
    pub product_name: String,
    pub core_version: String,
    /// 内置最小模型版本 / 哈希（来自 core 常量，不来自 UI 配置）。
    pub model_version: String,
    pub model_sha256: String,
    pub model_integrity_ok: bool,
    pub model_switching_allowed: bool,
    pub cloud_status: String,
    pub network_egress_enabled: bool,
    pub egress_status: String,
    pub egress_deny: Vec<String>,
    pub egress_sanitize: Vec<String>,
    pub egress_allow: Vec<String>,
    pub weights_source: String,
    pub weights_version: String,
    pub weights_formula: String,
    pub weights_decided_by: String,
    pub weights_rows: Vec<ValueRow>,
    pub tolerance_rows: Vec<ValueRow>,
    pub evidence_rows: Vec<ValueRow>,
    /// R-03：域名由用户经 SPEC_* 环境变量自行配置；这里只回显键名，不写死任何域名。
    pub domain_spec_keys: Vec<String>,
    pub ask_max_questions: u32,
    pub ask_questions: Vec<AskQuestionView>,
    pub model_management_ui: String,
    pub strict_validation_default: bool,
    pub notice: String,
}

fn fmt_num(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 {
        format!("{v:.0}")
    } else {
        let s = format!("{v:.4}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn repo_root() -> Option<std::path::PathBuf> {
    ictwb_ingest::plan_preview::detect_repo_root().map(std::path::PathBuf::from)
}

fn find_file(rel: &str) -> Option<std::path::PathBuf> {
    if let Some(r) = repo_root() {
        let p = r.join(rel);
        if p.exists() {
            return Some(p);
        }
    }
    let p = std::path::PathBuf::from(rel);
    if p.exists() {
        return Some(p);
    }
    None
}

/// 跨绑定一致性探针：两侧绑定用同一输入调用，吐出 core 版本与确定性指纹。
/// 只返回版本 / 哈希 / 状态 / 档位数，不返回任何业务型号或价格明文。
#[uniffi::export]
pub fn cross_binding_probe(text: String) -> String {
    let out = ictwb_ingest::plan_preview::plan_preview(&text, None);
    let mut lines: Vec<ictwb_delivery::Line> = Vec::new();
    let mut tier_count = 0usize;
    if let Ok(preview) = &out {
        tier_count = preview.tiers.len();
        for tier in &preview.tiers {
            for row in &tier.rows {
                let grade = match row.grade.as_str() {
                    "E0" => ictwb_schema::Grade::E0,
                    "E1" => ictwb_schema::Grade::E1,
                    "E1-s" => ictwb_schema::Grade::E1s,
                    "E2" => ictwb_schema::Grade::E2,
                    _ => ictwb_schema::Grade::E3,
                };
                let probe_sku = format!("{}:{}", tier.tier, row.sku);
                let mut line = ictwb_delivery::Line::new(
                    &probe_sku,
                    row.qty,
                    0.0,
                    0.0,
                    grade,
                );
                line.layer = Some(tier.tier.clone());
                line.source = Some(row.layer.clone());
                lines.push(line);
            }
        }
    }
    let (status, plan_sha256) = match &out {
        Ok(preview) => (
            preview.status.clone(),
            ictwb_delivery::plan_fingerprint(&lines, &[]),
        ),
        Err(err) => (format!("error:{err}"), String::new()),
    };
    let payload = serde_json::json!({
        "core_version": env!("CARGO_PKG_VERSION"),
        "model_version": ictwb_model_minimal::MODEL_VERSION,
        "model_sha256": ictwb_model_minimal::MODEL_SHA256,
        "status": status,
        "tiers": tier_count,
        "plan_sha256": plan_sha256,
    });
    payload.to_string()
}

/// 设置页只读快照：模型 / 出机白名单 / 权重配置 / 补参问题全部由 core 真值给出。
#[uniffi::export]
pub fn settings_snapshot() -> SettingsSnapshot {
    let model = ictwb_model_minimal::BuiltinMinimalModel::new();
    let model_integrity_ok = ictwb_model_minimal::BuiltinMinimalModel::validate_embedded().is_ok();
    let policy = ictwb_egress::Policy::builtin();
    let cfg_path = find_file("config/weights.json").map(|p| p.to_string_lossy().to_string());
    let (cfg, cfg_src) = ictwb_scoring::Config::load(cfg_path.as_deref());
    let raw: Option<Value> = cfg_path
        .as_deref()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok());
    let formula = raw
        .as_ref()
        .and_then(|v| v.get("formula"))
        .and_then(Value::as_str)
        .unwrap_or("（读不到 formula 字段）")
        .to_string();
    let decided_by = raw
        .as_ref()
        .and_then(|v| v.get("decided_by"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let weights_rows = vec![
        ValueRow { label: "base".into(), value: fmt_num(cfg.weights.base) },
        ValueRow { label: "coverage".into(), value: fmt_num(cfg.weights.coverage) },
        ValueRow { label: "over_penalty".into(), value: fmt_num(cfg.weights.over_penalty) },
        ValueRow { label: "alt_cost".into(), value: fmt_num(cfg.weights.alt_cost) },
        ValueRow { label: "evidence".into(), value: fmt_num(cfg.weights.evidence) },
        ValueRow { label: "weak_match".into(), value: fmt_num(cfg.weights.weak_match) },
    ];
    let tolerance_rows = vec![
        ValueRow { label: "port_floor".into(), value: fmt_num(cfg.tolerance.port_floor) },
        ValueRow { label: "port_ratio".into(), value: fmt_num(cfg.tolerance.port_ratio) },
        ValueRow { label: "power_ratio".into(), value: fmt_num(cfg.tolerance.power_ratio) },
        ValueRow { label: "speed_ratio".into(), value: fmt_num(cfg.tolerance.speed_ratio) },
        ValueRow {
            label: "economy_cost_tolerance".into(),
            value: fmt_num(cfg.tolerance.economy_cost_tolerance),
        },
    ];
    let evidence_rows = vec![
        ValueRow { label: "E0".into(), value: fmt_num(cfg.evidence.e0) },
        ValueRow { label: "E1".into(), value: fmt_num(cfg.evidence.e1) },
        ValueRow { label: "E1-s".into(), value: fmt_num(cfg.evidence.e1s) },
        ValueRow { label: "E2".into(), value: fmt_num(cfg.evidence.e2) },
        ValueRow { label: "E3".into(), value: fmt_num(cfg.evidence.e3) },
    ];
    let mut domain_spec_keys: Vec<String> = std::env::vars()
        .filter(|(k, _)| k.starts_with("SPEC_"))
        .map(|(k, _)| k)
        .collect();
    domain_spec_keys.sort();
    let flow = ictwb_ingest::ask::AskFlow::builtin();
    let ask_questions = flow
        .questions
        .iter()
        .map(|q| AskQuestionView {
            id: q.id.clone(),
            text: q.text.clone(),
            options: q.options.iter().map(|o| o.label.clone()).collect(),
            fills: q.fills.clone(),
        })
        .collect();
    SettingsSnapshot {
        product_name: PRODUCT_NAME.to_string(),
        core_version: env!("CARGO_PKG_VERSION").to_string(),
        model_version: ictwb_model_minimal::MODEL_VERSION.to_string(),
        model_sha256: ictwb_model_minimal::MODEL_SHA256.to_string(),
        model_integrity_ok,
        model_switching_allowed: false,
        cloud_status: "接口保留 · 无 Token · 未启用（R-15）".to_string(),
        network_egress_enabled: false,
        egress_status: "pending · allow 为空 · 网络出机未启用".to_string(),
        egress_deny: policy.deny.into_iter().collect(),
        egress_sanitize: policy.sanitize_before_send.into_iter().collect(),
        egress_allow: policy.allow.into_iter().collect(),
        weights_source: cfg_src,
        weights_version: cfg.version.to_string(),
        weights_formula: formula,
        weights_decided_by: decided_by,
        weights_rows,
        tolerance_rows,
        evidence_rows,
        domain_spec_keys,
        ask_max_questions: flow.max_questions as u32,
        ask_questions,
        model_management_ui: "removed（D-242：首版模型随包，不提供下载/导入/卸载/切换控件）".to_string(),
        strict_validation_default: true,
        notice: format!("内置模型随包 {} 字节，离线、无网络、无凭据；模型管理控件按 D-242 不渲染。", model.embedded_bytes()),
    }
}

/// 产品库参数行（来自 `sku_param_live`）。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, serde::Serialize)]
pub struct LibraryParamView {
    pub slot: String,
    pub value: String,
    pub raw: String,
    pub grade: String,
    pub verified: bool,
    pub manual_entry: bool,
    pub source_url: Option<String>,
}

/// 官网规格页全部参数（只读展示，不参与选型）。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, serde::Serialize)]
pub struct OfficialParamView {
    pub seq: u32,
    pub category: String,
    pub name: String,
    pub value: String,
}

/// 产品库 SKU 行。
#[derive(Debug, Clone, PartialEq, uniffi::Record, serde::Serialize)]
pub struct LibrarySkuView {
    pub sku: String,
    pub series: String,
    pub role: String,
    pub price: f64,
    pub cost: Option<f64>,
    pub hot: bool,
    pub note: String,
    pub params: Vec<LibraryParamView>,
    pub official_param_count: u32,
}

/// 替代表行（L08）。
#[derive(Debug, Clone, PartialEq, uniffi::Record, serde::Serialize)]
pub struct SubstitutionView {
    pub from_model: String,
    pub to_model: String,
    pub relation: String,
    pub scope: String,
    pub note: String,
    pub confidence: f64,
    pub source: String,
    pub reviewed: bool,
}

/// 案例库行（L09，只读）。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, serde::Serialize)]
pub struct CaseView {
    pub case_id: String,
    pub scene: String,
    pub solution: String,
    pub channel: String,
    pub level: u32,
    pub source: String,
    pub adopted: bool,
    pub note: String,
}

/// 用户规则行（L10，只读）。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, serde::Serialize)]
pub struct RuleView {
    pub rule_id: String,
    pub text: String,
    pub when_json: String,
    pub prefer: String,
    pub enabled: bool,
    pub status: String,
    pub version: u32,
}

/// 产品库只读快照（本机 SQLite，`.local/ictwb.db` 或 `ICTWB_DB`）。
#[derive(Debug, Clone, PartialEq, uniffi::Record, serde::Serialize)]
pub struct LibrarySnapshot {
    pub available: bool,
    pub note: String,
    pub db_path: String,
    pub total: u32,
    pub skus: Vec<LibrarySkuView>,
    pub substitutions: Vec<SubstitutionView>,
    pub cases: Vec<CaseView>,
    pub rules: Vec<RuleView>,
}

fn db_file() -> String {
    if let Ok(p) = std::env::var("ICTWB_DB") {
        if !p.trim().is_empty() {
            return p;
        }
    }
    find_file(".local/ictwb.db")
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| ".local/ictwb.db".into())
}

/// 官网参数展示边库（只读展示表，不写主库 schema）。
fn official_db_file() -> Option<String> {
    if let Ok(p) = std::env::var("ICTWB_OFFICIAL_DB") {
        if !p.trim().is_empty() {
            return Some(p);
        }
    }
    find_file(".local/official-params.db").map(|p| p.to_string_lossy().to_string())
}

/// 产品库 / 替代表 / 案例库 / 规则库只读快照；库不存在或无数据时明确返回 available=false 与说明。
#[uniffi::export]
pub fn library_snapshot() -> LibrarySnapshot {
    let path = db_file();
    let empty = |note: String| LibrarySnapshot {
        available: false,
        note,
        db_path: path.clone(),
        total: 0,
        skus: Vec::new(),
        substitutions: Vec::new(),
        cases: Vec::new(),
        rules: Vec::new(),
    };
    let conn = match rusqlite::Connection::open_with_flags(
        &path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ) {
        Ok(c) => c,
        Err(e) => return empty(format!("读不到产品库 {path}：{e}（可用 ICTWB_DB 指定库路径）")),
    };
    let mut params_by_sku: std::collections::BTreeMap<String, Vec<LibraryParamView>> =
        std::collections::BTreeMap::new();
    if let Ok(mut st) = conn.prepare(
        "SELECT sku_model, COALESCE(slot_id,''), COALESCE(norm_value, COALESCE(param_value_raw,'')), \
         COALESCE(param_value_raw,''), COALESCE(evidence_grade,'E3'), COALESCE(verified,0), \
         COALESCE(manual_entry,0), NULLIF(source_url,'') \
         FROM sku_param_live ORDER BY sku_model, slot_id",
    ) {
        if let Ok(rows) = st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                LibraryParamView {
                    slot: r.get(1)?,
                    value: r.get(2)?,
                    raw: r.get(3)?,
                    grade: r.get(4)?,
                    verified: r.get::<_, i64>(5)? != 0,
                    manual_entry: r.get::<_, i64>(6)? != 0,
                    source_url: r.get(7)?,
                },
            ))
        }) {
            for row in rows.flatten() {
                params_by_sku.entry(row.0).or_default().push(row.1);
            }
        }
    }
    let mut official_counts: std::collections::BTreeMap<String, u32> =
        std::collections::BTreeMap::new();
    if let Some(op) = official_db_file() {
        if let Ok(oconn) = rusqlite::Connection::open_with_flags(
            &op,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        ) {
            if let Ok(mut st) = oconn.prepare(
                "SELECT sku_model, COUNT(*) FROM sku_official_param GROUP BY sku_model",
            ) {
                if let Ok(rows) = st.query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u32))
                }) {
                    for (sku, n) in rows.flatten() {
                        official_counts.insert(sku, n);
                    }
                }
            }
        }
    }
    let mut skus = Vec::new();
    if let Ok(mut st) = conn.prepare(
        "SELECT sku_id, COALESCE(series,''), COALESCE(role,'unknown'), COALESCE(price,0), cost, \
         COALESCE(hot,0), COALESCE(note,'') FROM sku ORDER BY sku_id",
    ) {
        if let Ok(rows) = st.query_map([], |r| {
            let sku: String = r.get(0)?;
            let params = params_by_sku.remove(&sku).unwrap_or_default();
            let official_param_count = official_counts.get(&sku).copied().unwrap_or(0);
            Ok(LibrarySkuView {
                sku,
                series: r.get(1)?,
                role: r.get(2)?,
                price: r.get(3)?,
                cost: r.get(4)?,
                hot: r.get::<_, i64>(5)? != 0,
                note: r.get(6)?,
                params,
                official_param_count,
            })
        }) {
            for row in rows.flatten() {
                skus.push(row);
            }
        }
    }
    let mut substitutions = Vec::new();
    if let Ok(mut st) = conn.prepare(
        "SELECT from_model, to_model, relation, COALESCE(scope,'ask'), COALESCE(note,''), \
         COALESCE(confidence,0), COALESCE(source,''), COALESCE(reviewed,0) \
         FROM substitution_graph ORDER BY from_model, to_model",
    ) {
        if let Ok(rows) = st.query_map([], |r| {
            Ok(SubstitutionView {
                from_model: r.get(0)?,
                to_model: r.get(1)?,
                relation: r.get(2)?,
                scope: r.get(3)?,
                note: r.get(4)?,
                confidence: r.get(5)?,
                source: r.get(6)?,
                reviewed: r.get::<_, i64>(7)? != 0,
            })
        }) {
            for row in rows.flatten() {
                substitutions.push(row);
            }
        }
    }
    let mut cases = Vec::new();
    if let Ok(mut st) = conn.prepare(
        "SELECT case_id, COALESCE(scene,''), COALESCE(solution,''), COALESCE(channel,'audit'), \
         COALESCE(level,0), COALESCE(source,''), COALESCE(adopted,0), COALESCE(note,'') \
         FROM case_lib ORDER BY case_id",
    ) {
        if let Ok(rows) = st.query_map([], |r| {
            Ok(CaseView {
                case_id: r.get(0)?,
                scene: r.get(1)?,
                solution: r.get(2)?,
                channel: r.get(3)?,
                level: r.get::<_, i64>(4)? as u32,
                source: r.get(5)?,
                adopted: r.get::<_, i64>(6)? != 0,
                note: r.get(7)?,
            })
        }) {
            for row in rows.flatten() {
                cases.push(row);
            }
        }
    }
    let mut rules = Vec::new();
    if let Ok(mut st) = conn.prepare(
        "SELECT rule_id, COALESCE(text,''), COALESCE(when_json,''), COALESCE(prefer,''), \
         COALESCE(enabled,0), COALESCE(status,''), COALESCE(version,0) FROM rule ORDER BY rule_id",
    ) {
        if let Ok(rows) = st.query_map([], |r| {
            Ok(RuleView {
                rule_id: r.get(0)?,
                text: r.get(1)?,
                when_json: r.get(2)?,
                prefer: r.get(3)?,
                enabled: r.get::<_, i64>(4)? != 0,
                status: r.get(5)?,
                version: r.get::<_, i64>(6)? as u32,
            })
        }) {
            for row in rows.flatten() {
                rules.push(row);
            }
        }
    }
    let total = skus.len() as u32;
    LibrarySnapshot {
        available: total > 0,
        note: if total > 0 {
            format!("本机库 {total} 个型号；参数只读展示（sku_param_live），替代表 {} 条、案例 {} 条、规则 {} 条。", substitutions.len(), cases.len(), rules.len())
        } else {
            format!("库 {path} 已打开但没有 SKU 行")
        },
        db_path: path,
        total,
        skus,
        substitutions,
        cases,
        rules,
    }
}

/// 替代关系写入结果（新增 / 归档 / 导入）。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, serde::Serialize)]
pub struct SubstitutionMutationView {
    pub ok: bool,
    pub message: String,
}

fn relation_code(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "equivalent" | "等价" | "同档" | "可互换" => Some("equivalent"),
        "successor" | "升级" | "后继" | "替代" => Some("successor"),
        "discontinued" | "停产" => Some("discontinued"),
        "foreign_brand" | "友商" | "外品牌" => Some("foreign_brand"),
        _ => None,
    }
}

fn scope_code(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "auto" | "自动" | "自动替换" => "auto",
        _ => "ask",
    }
}

fn insert_substitution_row(
    conn: &rusqlite::Connection,
    from_model: &str,
    to_model: &str,
    relation: &str,
    scope: &str,
    note: &str,
    confidence: f64,
    source: &str,
) -> Result<(), String> {
    let from_model = from_model.trim();
    let to_model = to_model.trim();
    if from_model.is_empty() || to_model.is_empty() {
        return Err("原型号与替代型号都不能为空".into());
    }
    if from_model == to_model {
        return Err("原型号与替代型号不能相同".into());
    }
    if !(0.0..=1.0).contains(&confidence) {
        return Err("置信度必须在 0 到 1 之间".into());
    }
    if relation != "discontinued" {
        let exists: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sku WHERE sku_id = ?1",
                [to_model],
                |r| r.get(0),
            )
            .map_err(|e| format!("查产品库失败：{e}"))?;
        if exists == 0 {
            return Err(format!("替代型号 {to_model} 不在产品库"));
        }
    }
    let source = if source.trim().is_empty() {
        "用户新增"
    } else {
        source.trim()
    };
    conn.execute(
        "INSERT INTO substitution_graph \
         (from_model, to_model, relation, scope, note, confidence, source, reviewed, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, strftime('%Y-%m-%d %H:%M:%S','now')) \
         ON CONFLICT(from_model, to_model) DO UPDATE SET \
         relation = excluded.relation, scope = excluded.scope, note = excluded.note, \
         confidence = excluded.confidence, source = excluded.source, reviewed = 0",
        rusqlite::params![
            from_model,
            to_model,
            relation,
            scope,
            note.trim(),
            confidence,
            source
        ],
    )
    .map_err(|e| format!("写入替代关系失败：{e}"))?;
    Ok(())
}

fn csv_fields(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cur.push('"');
                let _ = chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => {
                out.push(cur.trim().to_string());
                cur.clear();
            }
            _ => cur.push(c),
        }
    }
    out.push(cur.trim().to_string());
    out
}

/// 新增 / 覆盖一条替代关系（写入本机库 `.local/ictwb.db`，只写替代表）。
/// 读取某型号的官网全部参数（原样展示，不进入选型 / 证据门禁）。表不存在时返回空。
#[uniffi::export]
pub fn official_params(sku: String) -> Vec<OfficialParamView> {
    let Some(path) = official_db_file() else {
        return Vec::new();
    };
    let conn = match rusqlite::Connection::open_with_flags(
        &path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ) {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    let Ok(mut st) = conn.prepare(
        "SELECT seq, COALESCE(category,''), COALESCE(param_name,''), COALESCE(param_value,'') \
         FROM sku_official_param WHERE sku_model = ?1 ORDER BY seq",
    ) else {
        return out;
    };
    if let Ok(rows) = st.query_map([&sku], |r| {
        Ok(OfficialParamView {
            seq: r.get::<_, i64>(0)? as u32,
            category: r.get(1)?,
            name: r.get(2)?,
            value: r.get(3)?,
        })
    }) {
        out.extend(rows.flatten());
    }
    out
}

#[uniffi::export]
pub fn add_substitution(
    from_model: String,
    to_model: String,
    relation: String,
    scope: String,
    note: String,
    confidence: f64,
    source: String,
) -> SubstitutionMutationView {
    let Some(relation) = relation_code(&relation) else {
        return SubstitutionMutationView {
            ok: false,
            message: "关系类型只能是等价 / 升级 / 停产 / 友商".into(),
        };
    };
    let scope = scope_code(&scope);
    let path = db_file();
    let conn = match rusqlite::Connection::open(&path) {
        Ok(c) => c,
        Err(e) => {
            return SubstitutionMutationView {
                ok: false,
                message: format!("打不开产品库 {path}：{e}"),
            }
        }
    };
    match insert_substitution_row(
        &conn,
        &from_model,
        &to_model,
        relation,
        scope,
        &note,
        confidence,
        &source,
    ) {
        Ok(()) => SubstitutionMutationView {
            ok: true,
            message: format!("已保存：{from_model} → {to_model}"),
        },
        Err(message) => SubstitutionMutationView { ok: false, message },
    }
}

/// 归档（删除）一条替代关系。
#[uniffi::export]
pub fn archive_substitution(from_model: String, to_model: String) -> SubstitutionMutationView {
    let path = db_file();
    let conn = match rusqlite::Connection::open(&path) {
        Ok(c) => c,
        Err(e) => {
            return SubstitutionMutationView {
                ok: false,
                message: format!("打不开产品库 {path}：{e}"),
            }
        }
    };
    match conn.execute(
        "DELETE FROM substitution_graph WHERE from_model = ?1 AND to_model = ?2",
        rusqlite::params![from_model.trim(), to_model.trim()],
    ) {
        Ok(n) if n > 0 => SubstitutionMutationView {
            ok: true,
            message: format!("已归档：{from_model} → {to_model}"),
        },
        Ok(_) => SubstitutionMutationView {
            ok: false,
            message: "未找到这条替代关系".into(),
        },
        Err(e) => SubstitutionMutationView {
            ok: false,
            message: format!("归档失败：{e}"),
        },
    }
}

/// 批量导入替代关系 CSV（表头：原型号,替代型号,关系类型,适用范围,差异说明,置信度,来源）。
#[uniffi::export]
pub fn import_substitutions_csv(csv: String) -> SubstitutionMutationView {
    let path = db_file();
    let conn = match rusqlite::Connection::open(&path) {
        Ok(c) => c,
        Err(e) => {
            return SubstitutionMutationView {
                ok: false,
                message: format!("打不开产品库 {path}：{e}"),
            }
        }
    };
    let mut ok_count = 0usize;
    let mut errors: Vec<String> = Vec::new();
    for (idx, line) in csv.lines().enumerate() {
        let trimmed = line.trim().trim_start_matches('\u{feff}');
        if trimmed.is_empty() {
            continue;
        }
        let fields = csv_fields(trimmed);
        if idx == 0 && fields.first().map(|s| s.contains("原型号")).unwrap_or(false) {
            continue;
        }
        if fields.len() < 2 {
            errors.push(format!("第 {} 行字段不足", idx + 1));
            continue;
        }
        let from_model = &fields[0];
        let to_model = &fields[1];
        let relation_raw = fields.get(2).map(String::as_str).unwrap_or("equivalent");
        let Some(relation) = relation_code(relation_raw) else {
            errors.push(format!("第 {} 行关系类型不认识：{relation_raw}", idx + 1));
            continue;
        };
        let scope = scope_code(fields.get(3).map(String::as_str).unwrap_or("ask"));
        let note = fields.get(4).map(String::as_str).unwrap_or("");
        let confidence = fields
            .get(5)
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.parse::<f64>().unwrap_or(f64::NAN))
            .unwrap_or(0.8);
        if confidence.is_nan() {
            errors.push(format!("第 {} 行置信度不是数字", idx + 1));
            continue;
        }
        let source = fields.get(6).map(String::as_str).unwrap_or("");
        match insert_substitution_row(
            &conn,
            from_model,
            to_model,
            relation,
            scope,
            note,
            confidence,
            source,
        ) {
            Ok(()) => ok_count += 1,
            Err(e) => errors.push(format!("第 {} 行：{e}", idx + 1)),
        }
    }
    if ok_count == 0 && errors.is_empty() {
        return SubstitutionMutationView {
            ok: false,
            message: "CSV 里没有可导入的行".into(),
        };
    }
    let mut message = format!("已导入 {ok_count} 条");
    if !errors.is_empty() {
        message.push_str(&format!("，跳过 {} 条：{}", errors.len(), errors.join("；")));
    }
    SubstitutionMutationView {
        ok: ok_count > 0,
        message,
    }
}

/// 机框可选子件（只读展示行，来自 `sku` + `composition_edge`）。
#[derive(Debug, Clone, PartialEq, uniffi::Record, serde::Serialize)]
pub struct PartOptionView {
    pub sku: String,
    pub series: String,
    pub role: String,
    pub price: f64,
    pub cost: Option<f64>,
    pub note: String,
}

/// 机框子件选择器数据（机箱 / 引擎 / 板卡 / 电源），只读库，不写盘、不联网。
#[derive(Debug, Clone, PartialEq, uniffi::Record, serde::Serialize)]
pub struct ChassisPartsView {
    pub available: bool,
    pub note: String,
    /// 库内可装配的机箱（`fits_chassis` 边指向的整机角色端）。
    pub chassis: Vec<PartOptionView>,
    /// 该机箱可配的独立主控引擎（`engine_for` 边对端）。
    pub engines: Vec<PartOptionView>,
    /// 该机箱可配的业务板卡（`fits_chassis` 边对端）。
    pub boards: Vec<PartOptionView>,
    /// 该机箱可配的电源（`requires` / `power_for` 且 `part_kind='psu'` 对端）。
    pub psus: Vec<PartOptionView>,
}

fn part_options(
    conn: &rusqlite::Connection,
    skus: &[String],
) -> Vec<PartOptionView> {
    let mut out = Vec::new();
    for sku in skus {
        let row = conn.query_row(
            "SELECT sku_id, COALESCE(series,''), COALESCE(role,'unknown'), COALESCE(price,0), cost, COALESCE(note,'') \
             FROM sku WHERE sku_id = ?1",
            rusqlite::params![sku],
            |r| {
                Ok(PartOptionView {
                    sku: r.get(0)?,
                    series: r.get(1)?,
                    role: r.get(2)?,
                    price: r.get(3)?,
                    cost: r.get(4)?,
                    note: r.get(5)?,
                })
            },
        );
        if let Ok(o) = row {
            out.push(o);
        } else {
            // 边指向库内不存在的 sku：按最小字段给出，避免选择器缺项。
            out.push(PartOptionView {
                sku: sku.clone(),
                series: String::new(),
                role: "unknown".into(),
                price: 0.0,
                cost: None,
                note: String::new(),
            });
        }
    }
    out
}

/// 机框子件选择器：给定机箱型号返回可选的引擎 / 板卡 / 电源，并始终带出全部可装配机箱。
#[uniffi::export]
pub fn chassis_parts(chassis: String) -> ChassisPartsView {
    let path = db_file();
    let empty = |note: String| ChassisPartsView {
        available: false,
        note,
        chassis: Vec::new(),
        engines: Vec::new(),
        boards: Vec::new(),
        psus: Vec::new(),
    };
    let conn = match rusqlite::Connection::open_with_flags(
        &path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ) {
        Ok(c) => c,
        Err(e) => return empty(format!("读不到产品库 {path}：{e}")),
    };
    let mut edges: Vec<(String, String, String, String)> = Vec::new();
    if let Ok(mut st) = conn.prepare(
        "SELECT parent_sku, child_sku, relation, COALESCE(part_kind,'') FROM composition_edge",
    ) {
        if let Ok(rows) = st.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        }) {
            edges.extend(rows.flatten());
        }
    }
    let mut chassis_set: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for (parent, child, relation, _) in &edges {
        if relation == "fits_chassis" {
            chassis_set.insert(child.clone());
            let _ = parent;
        }
    }
    let chassis_list: Vec<String> = chassis_set.into_iter().collect();
    let mut engines: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut boards: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut psus: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let peers = |ch: &str, rel: &str, psu_only: bool| -> Vec<String> {
        let mut v = Vec::new();
        for (parent, child, relation, kind) in &edges {
            if relation != rel {
                continue;
            }
            if psu_only && kind != "psu" {
                continue;
            }
            if parent == ch {
                v.push(child.clone());
            } else if child == ch {
                v.push(parent.clone());
            }
        }
        v
    };
    if !chassis.is_empty() {
        for b in peers(&chassis, "fits_chassis", false) {
            // 机箱自己可能出现在反向边里；排除机箱自身。
            if b != chassis && !chassis_list.contains(&b) {
                boards.insert(b);
            }
        }
        for e in peers(&chassis, "engine_for", false) {
            engines.insert(e);
        }
        for p in peers(&chassis, "requires", true) {
            psus.insert(p);
        }
        for p in peers(&chassis, "power_for", true) {
            psus.insert(p);
        }
    }
    let chassis_opts = part_options(&conn, &chassis_list);
    let engines_opts = part_options(&conn, &engines.into_iter().collect::<Vec<_>>());
    let boards_opts = part_options(&conn, &boards.into_iter().collect::<Vec<_>>());
    let psus_opts = part_options(&conn, &psus.into_iter().collect::<Vec<_>>());
    let available = !chassis_opts.is_empty();
    ChassisPartsView {
        available,
        note: if available {
            format!(
                "机箱 {} 个 · 当前机箱可配引擎 {} / 板卡 {} / 电源 {}（只读，来自组合关系）",
                chassis_opts.len(),
                engines_opts.len(),
                boards_opts.len(),
                psus_opts.len()
            )
        } else {
            format!("库 {path} 没有可装配机框的组合关系")
        },
        chassis: chassis_opts,
        engines: engines_opts,
        boards: boards_opts,
        psus: psus_opts,
    }
}

/// 方案预览行（只读）。
#[derive(Debug, Clone, PartialEq, uniffi::Record, serde::Serialize)]
pub struct PlanRowView {
    pub layer: String,
    pub sku: String,
    pub qty: u32,
    pub unit_price: f64,
    pub unit_cost: f64,
    pub grade: String,
    pub score: f64,
    pub note: String,
    pub assembly: String,
    pub subtotal_price: f64,
    pub subtotal_cost: f64,
    /// 引擎自动补的层（网关 / 无线控制器 / 完善需求推导），结果页据此出删除入口。
    pub auto_added: bool,
    /// 去掉自动补层括号说明后的层名（标签显示用）。
    pub layer_title: String,
    /// 自动补层的说明文字（结果页第二行醒目展示）。
    pub auto_note: String,
    /// 删层回传 core 的原始层 key。
    pub layer_key: String,
}

/// 方案预览档位（经济 / 均衡 / 性能）。
#[derive(Debug, Clone, PartialEq, uniffi::Record, serde::Serialize)]
pub struct PlanTierView {
    pub tier: String,
    pub label: String,
    pub deliverable: bool,
    pub rows: Vec<PlanRowView>,
    pub missing: Vec<String>,
    pub orphans: Vec<String>,
    pub blockers: Vec<String>,
    pub total_price: f64,
    pub total_cost: f64,
    pub total_qty: u32,
}

/// 方案预览（文本需求 → core 三档方案只读结果）。
#[derive(Debug, Clone, PartialEq, uniffi::Record, serde::Serialize)]
pub struct PlanPreviewView {
    pub status: String,
    pub human: String,
    pub normalization_line: Option<String>,
    pub error: Option<String>,
    pub parse_notes: Vec<String>,
    pub out_of_scope: Vec<String>,
    pub beyond_capacity: Vec<String>,
    pub config_source: String,
    pub candidates_count: u32,
    pub notices: Vec<String>,
    pub questions: Vec<AskQuestionView>,
    pub tiers: Vec<PlanTierView>,
}

/// 把指定档位的核心结果按对外白名单导出为 CSV（D-770 守卫校验后原子落盘，本机审计 append-only）。
#[uniffi::export]
pub fn export_plan_csv(text: String, tier_key: String, path: String) -> String {
    export_plan_csv_impl(&text, &tier_key, &path, &[], &[], "")
}

/// D-823：带外网宽带补充的导出入口；与 `plan_preview_with_broadband` 用同一套 gateway 选型结果，
/// 避免方案页与导出件出两套网关配置。
#[uniffi::export]
pub fn export_plan_csv_with_broadband(
    text: String,
    tier_key: String,
    path: String,
    broadband_rates: Vec<String>,
    leased_rates: Vec<String>,
) -> String {
    export_plan_csv_impl(&text, &tier_key, &path, &broadband_rates, &leased_rates, "")
}

/// D-825：带完善需求 JSON 的导出入口；与 `plan_preview_with_refinement` 同一套需求落点，
/// 保证页面上补齐的场景网络需求 / 终端规模等也进入导出方案。
#[uniffi::export]
pub fn export_plan_csv_with_refinement(
    text: String,
    tier_key: String,
    path: String,
    broadband_rates: Vec<String>,
    leased_rates: Vec<String>,
    refinement_json: String,
) -> String {
    export_plan_csv_impl(&text, &tier_key, &path, &broadband_rates, &leased_rates, &refinement_json)
}

fn export_plan_csv_impl(
    text: &str,
    tier_key: &str,
    path: &str,
    broadband_rates: &[String],
    leased_rates: &[String],
    refinement_json: &str,
) -> String {
    match export_plan_csv_inner(text, tier_key, path, broadband_rates, leased_rates, refinement_json) {
        Ok(p) => serde_json::json!({"ok": true, "path": p}).to_string(),
        Err(e) => serde_json::json!({"ok": false, "error": e}).to_string(),
    }
}

fn export_plan_csv_inner(
    text: &str,
    tier_key: &str,
    path: &str,
    broadband_rates: &[String],
    leased_rates: &[String],
    refinement_json: &str,
) -> Result<String, String> {
    let out = ictwb_ingest::plan_preview::plan_preview_with_refinement(
        text,
        broadband_rates,
        leased_rates,
        refinement_json,
        None,
    )
    .map_err(|e| format!("核心解析失败：{e}"))?;
    let tier = out
        .tiers
        .iter()
        .find(|t| t.tier == tier_key)
        .ok_or_else(|| format!("没有这一档：{tier_key}"))?;
    if !tier.deliverable || tier.rows.is_empty() {
        return Err("这一档没有可交付行（缺口阻断），不能导出".into());
    }
    let lines: Vec<ictwb_delivery::Line> = tier
        .rows
        .iter()
        .map(|r| {
            let grade = match r.grade.as_str() {
                "E0" => ictwb_schema::Grade::E0,
                "E1" => ictwb_schema::Grade::E1,
                "E1-s" | "E1s" => ictwb_schema::Grade::E1s,
                "E2" => ictwb_schema::Grade::E2,
                _ => ictwb_schema::Grade::E3,
            };
            let mut line = ictwb_delivery::Line::new(&r.sku, r.qty, r.unit_price, r.unit_cost, grade);
            line.layer = Some(r.layer.clone());
            if r.note.contains("偏离") {
                line.conformity = ictwb_delivery::Conformity::Deviated;
                line.deviation_note = r.note.clone();
            } else {
                line.conformity = ictwb_delivery::Conformity::Satisfied;
            }
            line
        })
        .collect();
    let rows = ictwb_delivery::export_rows_for(&lines, &[], true, ictwb_delivery::ExportView::External)
        .map_err(|e| format!("对外导出守卫未通过：{e:?}"))?;
    ictwb_delivery::validate_external_rows(&rows)?;
    let csv = ictwb_delivery::rows_to_csv(&rows);
    let written = ictwb_delivery::write_export_file(path, &csv);
    let root = ictwb_ingest::plan_preview::detect_repo_root()
        .unwrap_or_else(|| ".".to_string());
    let audit = std::path::Path::new(&root).join(".local").join("export-audit.jsonl");
    let rec = ictwb_delivery::ExportAuditRecord {
        tier: tier_key.to_string(),
        view: ictwb_delivery::ExportView::External,
        fingerprint_kind: ictwb_delivery::FINGERPRINT_KIND_PLAN.to_string(),
        fingerprint: ictwb_delivery::plan_fingerprint(&lines, &[]),
        success: written.is_ok(),
        reason: match &written {
            Ok(()) => "ui-export-plan-preview".to_string(),
            Err(e) => format!("写入失败：{e}"),
        },
    };
    let _ = ictwb_delivery::append_export_audit(audit.to_string_lossy().as_ref(), &rec);
    written.map_err(|e| format!("写入失败：{e}"))?;
    Ok(path.to_string())
}

fn plan_preview_view(
    res: Result<ictwb_ingest::plan_preview::PlanPreviewOutcome, String>,
) -> PlanPreviewView {
    match res {
        Ok(out) => PlanPreviewView {
            status: out.status,
            human: out.human,
            normalization_line: out.normalization_line,
            error: out.error,
            parse_notes: out.parse_notes,
            out_of_scope: out.out_of_scope,
            beyond_capacity: out.beyond_capacity,
            config_source: out.config_source,
            candidates_count: out.candidates_count,
            notices: out.notices,
            questions: out
                .questions
                .into_iter()
                .map(|q| AskQuestionView {
                    id: q.id,
                    text: q.text,
                    options: q.options,
                    fills: q.fills,
                })
                .collect(),
            tiers: out
                .tiers
                .into_iter()
                .map(|t| PlanTierView {
                    tier: t.tier,
                    label: t.label,
                    deliverable: t.deliverable,
                    rows: t
                        .rows
                        .into_iter()
                        .map(|r| PlanRowView {
                            layer: r.layer,
                            sku: r.sku,
                            qty: r.qty,
                            unit_price: r.unit_price,
                            unit_cost: r.unit_cost,
                            grade: r.grade,
                            score: r.score,
                            note: r.note,
                            assembly: r.assembly,
                            subtotal_price: r.subtotal_price,
                            subtotal_cost: r.subtotal_cost,
                            auto_added: r.auto_added,
                            layer_title: r.layer_title,
                            auto_note: r.auto_note,
                            layer_key: r.layer_key,
                        })
                        .collect(),
                    missing: t.missing,
                    orphans: t.orphans,
                    blockers: t.blockers,
                    total_price: t.total_price,
                    total_cost: t.total_cost,
                    total_qty: t.total_qty,
                })
                .collect(),
        },
        Err(e) => PlanPreviewView {
            status: "error".into(),
            human: String::new(),
            normalization_line: None,
            error: Some(e),
            parse_notes: Vec::new(),
            out_of_scope: Vec::new(),
            beyond_capacity: Vec::new(),
            config_source: String::new(),
            candidates_count: 0,
            notices: Vec::new(),
            questions: Vec::new(),
            tiers: Vec::new(),
        },
    }
}

#[uniffi::export]
pub fn plan_preview(text: String) -> PlanPreviewView {
    plan_preview_view(ictwb_ingest::plan_preview::plan_preview(&text, None))
}

/// D-823：带外网宽带逐条速率（Mbps 字符串）的三档预览；总带宽会落成出口网关端口速率硬门槛。
#[uniffi::export]
pub fn plan_preview_with_broadband(
    text: String,
    broadband_rates: Vec<String>,
    leased_rates: Vec<String>,
) -> PlanPreviewView {
    plan_preview_view(ictwb_ingest::plan_preview::plan_preview_with_wan(
        &text,
        &broadband_rates,
        &leased_rates,
        None,
    ))
}

/// D-825：带完善需求 JSON（场景 / 规模 / 覆盖面积 / 场景网络需求等）的三档预览。
#[uniffi::export]
pub fn plan_preview_with_refinement(
    text: String,
    broadband_rates: Vec<String>,
    leased_rates: Vec<String>,
    refinement_json: String,
) -> PlanPreviewView {
    plan_preview_view(ictwb_ingest::plan_preview::plan_preview_with_refinement(
        &text,
        &broadband_rates,
        &leased_rates,
        &refinement_json,
        None,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn substitution_helpers_parse_aliases_and_csv_fields() {
        assert_eq!(relation_code("等价"), Some("equivalent"));
        assert_eq!(relation_code("successor"), Some("successor"));
        assert_eq!(relation_code("乱写"), None);
        assert_eq!(scope_code("自动"), "auto");
        assert_eq!(scope_code("问一下"), "ask");
        assert_eq!(
            csv_fields("A,B,等价,ask,\"高 26 元, 可换\",0.9,用户"),
            vec!["A", "B", "等价", "ask", "高 26 元, 可换", "0.9", "用户"]
        );
    }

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
    fn settings_snapshot_reads_real_core_config() {
        let s = settings_snapshot();
        assert_eq!(s.product_name, PRODUCT_NAME);
        assert_eq!(s.model_version, ictwb_model_minimal::MODEL_VERSION);
        assert_eq!(s.model_sha256, ictwb_model_minimal::MODEL_SHA256);
        assert!(s.model_integrity_ok);
        assert!(!s.model_switching_allowed);
        assert!(!s.network_egress_enabled);
        assert!(s.egress_allow.is_empty());
        assert!(s.egress_deny.iter().any(|x| x == "ocr_text"));
        assert!(s.weights_formula.contains("coverage"));
        assert!(!s.weights_formula.contains("price"));
        assert_eq!(s.ask_max_questions, 3);
        assert!(!s.ask_questions.is_empty());
        assert!(s.model_management_ui.contains("removed"));
    }

    #[test]
    fn library_snapshot_reads_local_readonly_db() {
        let lib = library_snapshot();
        assert!(lib.available, "note={}", lib.note);
        assert_eq!(lib.total as usize, lib.skus.len());
        assert!(lib.total > 0);
        let with_params = lib.skus.iter().filter(|s| !s.params.is_empty()).count();
        assert!(with_params > 0);
        assert!(lib.skus.iter().all(|s| !s.role.is_empty()));
    }

    #[test]
    fn chassis_parts_reads_composition_edges() {
        let all = chassis_parts(String::new());
        assert!(all.available, "note={}", all.note);
        assert!(!all.chassis.is_empty());
        let first = all.chassis[0].sku.clone();
        let one = chassis_parts(first.clone());
        assert!(one.available);
        assert!(!one.chassis.is_empty());
        assert_eq!(one.chassis.len(), all.chassis.len());
        assert!(!one.boards.is_empty(), "机箱 {first} 应至少有一块可配板卡");
        assert!(!one.psus.is_empty(), "机箱 {first} 应至少有一个可配电源");
    }

    #[test]
    fn export_plan_csv_writes_valid_external_rows_and_audit() {
        let path = std::env::temp_dir().join(format!(
            "ictwb-export-{}.csv",
            std::process::id()
        ));
        let p = path.to_string_lossy().to_string();
        let _ = std::fs::remove_file(&path);
        let out = export_plan_csv(
            "办公楼需要2台24个千兆电口接入交换机".into(),
            "economy".into(),
            p.clone(),
        );
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["ok"], true, "{out}");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("层,型号,数量,单价"));
        assert!(!text.contains("成本"));
        let _ = std::fs::remove_file(&path);
        let bad = export_plan_csv(
            "办公楼需要2台24个千兆电口接入交换机".into(),
            "none".into(),
            p,
        );
        let v: serde_json::Value = serde_json::from_str(&bad).unwrap();
        assert_eq!(v["ok"], false);
    }

    #[test]
    fn plan_preview_runs_core_tiers() {
        let out = plan_preview("办公楼需要2台24个千兆电口接入交换机".to_string());
        println!("status={} tiers={} error={:?} notices={} human={}", out.status, out.tiers.len(), out.error, out.notices.len(), out.human);
        for t in &out.tiers {
            println!("tier {} deliverable={} rows={} total={} missing={:?} blockers={:?}", t.tier, t.deliverable, t.rows.len(), t.total_price, t.missing, t.blockers);
            for r in &t.rows { println!("  {} | {} x{} | {}", r.layer, r.sku, r.qty, r.unit_price); }
        }
        assert_eq!(out.status, "parsed");
        assert!(out.error.is_none());
        assert!(!out.human.is_empty());
        assert!(!out.tiers.is_empty());
        assert!(out.tiers.iter().any(|t| !t.rows.is_empty()));
    }

    #[test]
    fn plan_preview_with_broadband_feeds_gateway_speed() {
        let out = plan_preview_with_broadband(
            "办公楼需要2台24个千兆电口接入交换机".to_string(),
            vec!["1000".to_string(), "1000".to_string()],
            Vec::new(),
        );
        assert_eq!(out.status, "parsed", "{:?}", out.error);
        assert!(
            out.notices.iter().any(|n| n.contains("外网宽带合计 2000 Mbps") && n.contains("2.5G 口")),
            "外网宽带应落成网关 2.5G 门槛：{:?}",
            out.notices
        );
        let balanced = out.tiers.iter().find(|t| t.tier == "balanced").expect("均衡档");
        assert!(
            balanced.rows.iter().any(|r| r.layer.contains("出口网关")),
            "有外网宽带时应补出出口网关：{:?}",
            balanced.rows.iter().map(|r| r.layer.as_str()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn auto_added_rows_expose_note_and_can_be_deleted_through_core() {
        let text = "办公楼需要2台24个千兆电口接入交换机".to_string();
        let refi = serde_json::json!({"scopes": ["有线网"], "wired_points": "100"}).to_string();
        let base = plan_preview_with_refinement(text.clone(), Vec::new(), Vec::new(), refi.clone());
        assert_eq!(base.status, "parsed", "{:?}", base.error);
        let gw = base
            .tiers
            .iter()
            .flat_map(|t| t.rows.iter())
            .find(|r| r.auto_added && r.layer_key.contains("出口网关"))
            .expect("整网应自动补出口网关");
        assert_eq!(gw.layer_title, "出口网关");
        assert!(gw.auto_note.contains("按整网常规补的") && gw.auto_note.contains("不需要可删"));
        assert!(!gw.layer_title.contains("按整网常规补的"), "说明文字应移出层名标签");

        let mut payload: serde_json::Value = serde_json::from_str(&refi).unwrap();
        payload["excluded_layers"] = serde_json::json!([gw.layer_key]);
        let out = plan_preview_with_refinement(text.clone(), Vec::new(), Vec::new(), payload.to_string());
        assert_eq!(out.status, "parsed", "{:?}", out.error);
        assert!(
            out.tiers.iter().all(|t| !t.rows.iter().any(|r| r.layer_key.contains("出口网关"))),
            "被删的自动补层不应再出现在任何档：{:?}",
            out.tiers.iter().map(|t| t.rows.iter().map(|r| r.layer.as_str()).collect::<Vec<_>>()).collect::<Vec<_>>()
        );
        let base_bal = base.tiers.iter().find(|t| t.tier == "balanced").unwrap();
        let out_bal = out.tiers.iter().find(|t| t.tier == "balanced").unwrap();
        assert!(out_bal.total_cost < base_bal.total_cost, "删除自动补网关后合计应由 core 重算变小");
        assert!(!out.notices.iter().any(|n| n.contains("方案里补了出口网关")), "删掉后不应再有补网关提示");

        let refi2 = serde_json::json!({
            "scopes": ["有线网"],
            "wired_points": "100",
            "excluded_layers": ["有线接入交换机（按完善需求补的）"]
        })
        .to_string();
        let refined = plan_preview_with_refinement(text, Vec::new(), Vec::new(), refi2);
        assert!(
            refined.tiers.iter().all(|t| !t.rows.iter().any(|r| r.layer_key.contains("有线接入交换机（按完善需求补的）"))),
            "完善需求推导出来的自动补层也应能被删掉"
        );
    }

    #[test]
    fn plan_preview_with_refinement_lands_scene_network_inputs() {
        let refi = serde_json::json!({
            "scene": "办公室",
            "answers": {"q_place": "办公室", "q_mgmt": "要统一管"},
            "terminals": "200",
            "area": "1500",
            "wireless_tier": "多层（含汇聚）",
            "brand": "中性方案推荐",
            "scopes": ["有线网", "监控网", "无线覆盖"],
            "wired_points": "100",
            "camera_count": "12",
            "panel_rooms": "10",
            "indoor_people": "80",
            "indoor_area": "300",
            "outdoor_people": "20",
            "outdoor_area": "100"
        })
        .to_string();
        let out = plan_preview_with_refinement(
            "办公楼需要2台24个千兆电口接入交换机".to_string(),
            Vec::new(),
            Vec::new(),
            refi,
        );
        assert_eq!(out.status, "parsed", "{:?}", out.error);
        for needle in [
            "有线网 100 个点位",
            "补 5 台接入交换机",
            "监控网 12 个摄像头",
            "补 2 台",
            "单间数 10 间",
            "室内开放区域",
            "补 3 台吸顶 AP",
            "室外开放区域",
            "补 1 台室外 AP",
            "无线覆盖共 14 台 AP",
            "补 1 台无线 PoE 接入交换机",
            "多层（含汇聚）",
            "补 1 台汇聚交换机",
            "终端规模 200 个",
            "覆盖面积 1500 ㎡",
            "统一管理",
            "品牌中性",
        ] {
            assert!(
                out.notices.iter().any(|n| n.contains(needle)),
                "缺提示「{needle}」：{:#?}",
                out.notices
            );
        }
        let balanced = out.tiers.iter().find(|t| t.tier == "balanced").expect("均衡档");
        for needle in [
            "有线接入交换机（按完善需求补的）",
            "监控 PoE 接入交换机（按完善需求补的）",
            "面板 AP（按完善需求单间数补的）",
            "室内开放区域 AP（按完善需求补的）",
            "室外开放区域 AP（按完善需求补的）",
            "无线 PoE 接入交换机（按完善需求补的）",
            "汇聚交换机（按完善需求无线层级补的）",
            "无线控制器（按整网常规补的）",
        ] {
            assert!(
                balanced.rows.iter().any(|r| r.layer.contains(needle)),
                "方案缺层「{needle}」：{:#?}",
                balanced.rows.iter().map(|r| r.layer.as_str()).collect::<Vec<_>>()
            );
        }
        // 面板 / 吸顶 / 室外三种 AP 必须选到形态匹配的机型，不能三行同一个型号。
        let ap_skus: Vec<&str> = balanced
            .rows
            .iter()
            .filter(|r| r.layer.contains("AP（按完善需求"))
            .map(|r| r.sku.as_str())
            .collect();
        assert_eq!(ap_skus.len(), 3, "三种 AP 行应各有一行：{ap_skus:?}");
        let mut uniq = ap_skus.clone();
        uniq.sort();
        uniq.dedup();
        assert_eq!(uniq.len(), 3, "面板/吸顶/室外 AP 选了重复型号：{ap_skus:?}");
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

#[cfg(test)]
mod cross_binding_tests {
    use super::*;

    #[test]
    fn cross_binding_probe_is_deterministic_and_neutral() {
        let a = cross_binding_probe("办公楼需要2台24个千兆电口接入交换机".to_string());
        let b = cross_binding_probe("办公楼需要2台24个千兆电口接入交换机".to_string());
        assert_eq!(a, b);
        let v: serde_json::Value = serde_json::from_str(&a).expect("probe json");
        assert_eq!(v["status"], "parsed");
        assert_eq!(v["tiers"], 3);
        assert_eq!(v["model_version"], ictwb_model_minimal::MODEL_VERSION);
        assert_eq!(v["model_sha256"], ictwb_model_minimal::MODEL_SHA256);
        assert!(!v["plan_sha256"].as_str().unwrap_or("").is_empty());
        // 探针不外泄业务型号 / 价格明文
        assert!(!a.contains("MODEL-"));
        assert!(!a.contains("元"));
    }
}
