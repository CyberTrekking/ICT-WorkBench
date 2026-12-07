//! 数据底座结构体与不变量（M1 · `core/schema`）。
//!
//! 字段对照物：`contracts/sku-param-fields.yaml`（M1 交付，状态 pending）。
//! 不变量依据：规格 §3（`plans/023-M1规格冻结-2026-12-08.md`，第 81 轮 ALLOW）。
//! 本 crate 只定义结构与校验，不做任何匹配 / 打分（R-01 / R-02）。

use std::collections::BTreeSet;

/// SKU 角色（R-06：`unknown` 不得参与推荐）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Finished,
    Accessory,
    License,
    Subassembly,
    Bundle,
    Cable,
    Unknown,
}

impl Role {
    pub fn is_recommendable(self) -> bool {
        !matches!(self, Role::Unknown)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Role::Finished => "finished",
            Role::Accessory => "accessory",
            Role::License => "license",
            Role::Subassembly => "subassembly",
            Role::Bundle => "bundle",
            Role::Cable => "cable",
            Role::Unknown => "unknown",
        }
    }
}

/// 组合关系（D-231 七类）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relation {
    Requires,
    FitsChassis,
    OpticalModuleFor,
    LicenseFor,
    PowerFor,
    Optional,
    EngineFor,
}

/// 证据等级（与 `core/evidence` 对齐；此处只存标签，不重写判级）。
pub const GRADE_LABELS: [&str; 5] = ["E0", "E1", "E1-s", "E2", "E3"];

/// 报价单版本。
#[derive(Debug, Clone)]
pub struct QuoteFile {
    pub sha256: String,
    pub version: u32,
    pub superseded_by: Option<String>,
}

impl QuoteFile {
    /// 被新版取代的报价单不得参与导入。
    pub fn importable(&self) -> bool {
        self.superseded_by.is_none()
    }
}

/// SKU 主数据。
#[derive(Debug, Clone)]
pub struct Sku {
    pub model: String,
    pub role: Role,
    pub price: Option<f64>,
    pub cost: Option<f64>,
    pub desc: Option<String>,
}

/// 参数行。`source_count` = **独立域名数**（不是采集条数，R-13 要区分的正是这两者）；
/// `source_domains` 是域名列表。两者都是 `sources` 的只读派生冗余。
#[derive(Debug, Clone)]
pub struct SkuParam {
    pub sku_model: String,
    pub slot_id: Option<String>,
    pub normalization_target_version: Option<u32>,
    pub param_value_raw: Option<String>,
    pub norm_value: Option<String>,
    pub source_url: Option<String>,
    pub source_type: String,
    pub verified: bool,
    pub manual_entry: bool,
    pub evidence_grade: String,
    pub source_count: u8,
    pub source_domains: Vec<String>,
}

/// 受控字段注册项。
#[derive(Debug, Clone)]
pub struct ParamField {
    pub field_id: String,
    pub target_space_version: u32,
    pub nullable: bool,
}

/// 组合边。
#[derive(Debug, Clone)]
pub struct Composition {
    pub parent: String,
    pub child: String,
    pub relation: Relation,
    pub evidence_grade: String,
}

/// 兼容规则。
#[derive(Debug, Clone)]
pub struct CompatRule {
    pub left: String,
    pub right: String,
    pub verdict: String,
    pub evidence_grade: String,
}

/// 不变量违例。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    pub code: &'static str,
    pub detail: String,
}

fn v(code: &'static str, detail: impl Into<String>) -> Violation {
    Violation { code, detail: detail.into() }
}

/// 槽位登记表（与 `core/evidence::SlotRegistry` 同义；此处只做键值投影，不重写判级）。
#[derive(Debug, Default, Clone)]
pub struct SlotRegistry {
    entries: Vec<(String, u32)>,
}

impl SlotRegistry {
    pub fn new() -> Self {
        Self { entries: Vec::new() }
    }

    pub fn with(mut self, slot_id: &str, version: u32) -> Self {
        self.entries.push((slot_id.to_string(), version));
        self
    }

    pub fn version_of(&self, slot_id: &str) -> Option<u32> {
        self.entries
            .iter()
            .find(|(id, _)| id == slot_id)
            .map(|(_, v)| *v)
    }
}

/// 锚点判据（D-404 ⑤）：非空 ∧ 在册 ∧ 版本与登记表一致。**只判非空是错的**（B-82-1）。
pub fn anchor_ok(param: &SkuParam, registry: &SlotRegistry) -> bool {
    let Some(slot_id) = param.slot_id.as_deref() else {
        return false;
    };
    match (param.normalization_target_version, registry.version_of(slot_id)) {
        (Some(v), Some(reg)) => v == reg,
        _ => false,
    }
}

/// INV-1：`manual_entry ∧ anchor_ok ⇒ E1s`；`manual_entry ∧ ¬anchor_ok ⇒ E3`。
pub fn check_inv1(param: &SkuParam, registry: &SlotRegistry) -> Option<Violation> {
    if !param.manual_entry {
        return None;
    }
    let anchor = anchor_ok(param, registry);
    let expected = if anchor { "E1-s" } else { "E3" };
    if param.evidence_grade != expected {
        return Some(v(
            "INV-1",
            format!(
                "manual_entry=true 且 anchor_ok={anchor} 时等级应为 {expected}，实际 {}",
                param.evidence_grade
            ),
        ));
    }
    None
}

/// INV-2：`E0 ⇒ 独立域名 ≥2`。
pub fn check_inv2(param: &SkuParam) -> Option<Violation> {
    if param.evidence_grade != "E0" {
        return None;
    }
    let uniq: BTreeSet<&String> = param.source_domains.iter().collect();
    if uniq.len() < 2 || param.source_count < 2 {
        return Some(v(
            "INV-2",
            format!(
                "E0 需 ≥2 独立域名，实际 source_count={} 域名数={}",
                param.source_count,
                uniq.len()
            ),
        ));
    }
    None
}

/// INV-3：`E2 ⇒ norm_value` 必须为空（报价单简述不入值通道）。
pub fn check_inv3(param: &SkuParam) -> Option<Violation> {
    if param.evidence_grade != "E2" {
        return None;
    }
    if param.norm_value.is_some() {
        return Some(v("INV-3", "E2 线索级参数不得写 norm_value".to_string()));
    }
    None
}

/// 全部不变量（DB 层启动断言复用）。
pub fn check_all(params: &[SkuParam], registry: &SlotRegistry) -> Vec<Violation> {
    let mut out = Vec::new();
    for p in params {
        out.extend(check_inv1(p, registry));
        out.extend(check_inv2(p));
        out.extend(check_inv3(p));
        if !GRADE_LABELS.contains(&p.evidence_grade.as_str()) {
            out.push(v(
                "GRADE-ENUM",
                format!("{} 的等级 {} 不在五枚举内", p.sku_model, p.evidence_grade),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry() -> SlotRegistry {
        SlotRegistry::new().with("poe_budget_w", 2)
    }

    fn base() -> SkuParam {
        SkuParam {
            sku_model: "M-1".into(),
            slot_id: Some("poe_budget_w".into()),
            normalization_target_version: Some(2),
            param_value_raw: Some("370W".into()),
            norm_value: Some("370".into()),
            source_url: Some("https://a.example/p/1".into()),
            source_type: "official_field".into(),
            verified: true,
            manual_entry: false,
            evidence_grade: "E1".into(),
            source_count: 1,
            source_domains: vec!["a.example".into()],
        }
    }

    #[test]
    fn inv1_manual_with_anchor_must_be_e1s() {
        let mut p = base();
        p.manual_entry = true;
        p.evidence_grade = "E1".into();
        assert_eq!(check_inv1(&p, &registry()).unwrap().code, "INV-1");
        p.evidence_grade = "E1-s".into();
        assert!(check_inv1(&p, &registry()).is_none());
    }

    #[test]
    fn inv1_manual_without_anchor_must_be_e3() {
        let mut p = base();
        p.manual_entry = true;
        p.slot_id = None;
        p.evidence_grade = "E1-s".into();
        assert_eq!(check_inv1(&p, &registry()).unwrap().code, "INV-1");
        p.evidence_grade = "E3".into();
        assert!(check_inv1(&p, &registry()).is_none());
    }

    #[test]
    fn inv2_e0_needs_two_domains() {
        let mut p = base();
        p.evidence_grade = "E0".into();
        assert_eq!(check_inv2(&p).unwrap().code, "INV-2");
        p.source_count = 2;
        p.source_domains = vec!["a.example".into(), "b.example".into()];
        assert!(check_inv2(&p).is_none());
    }

    #[test]
    fn inv3_e2_must_not_have_norm_value() {
        let mut p = base();
        p.evidence_grade = "E2".into();
        assert_eq!(check_inv3(&p).unwrap().code, "INV-3");
        p.norm_value = None;
        assert!(check_inv3(&p).is_none());
    }

    #[test]
    fn unknown_role_is_not_recommendable() {
        assert!(!Role::Unknown.is_recommendable());
        assert!(Role::Finished.is_recommendable());
    }

    #[test]
    fn superseded_quote_is_not_importable() {
        let q = QuoteFile {
            sha256: "x".into(),
            version: 1,
            superseded_by: Some("y".into()),
        };
        assert!(!q.importable());
    }

    #[test]
    fn inv1_slot_not_in_registry_must_be_e3() {
        // B-82-1 反向漏放：槽不在册 + 版本随便写，若判 E1-s 通过即为漏放
        let mut p = base();
        p.manual_entry = true;
        p.slot_id = Some("ghost_slot".into());
        p.normalization_target_version = Some(9);
        p.evidence_grade = "E1-s".into();
        assert_eq!(check_inv1(&p, &registry()).unwrap().code, "INV-1");
        p.evidence_grade = "E3".into();
        assert!(check_inv1(&p, &registry()).is_none());
    }

    #[test]
    fn inv1_version_mismatch_must_be_e3() {
        let mut p = base();
        p.manual_entry = true;
        p.normalization_target_version = Some(1);
        p.evidence_grade = "E1-s".into();
        assert_eq!(check_inv1(&p, &registry()).unwrap().code, "INV-1");
        p.evidence_grade = "E3".into();
        assert!(check_inv1(&p, &registry()).is_none());
    }

    #[test]
    fn inv1_legal_e1s_not_flagged() {
        let mut p = base();
        p.manual_entry = true;
        p.evidence_grade = "E1-s".into();
        assert!(check_inv1(&p, &registry()).is_none());
    }

    #[test]
    fn grade_enum_guard_catches_typo() {
        let mut p = base();
        p.evidence_grade = "E1s".into();
        let out = check_all(&[p], &registry());
        assert!(out.iter().any(|x| x.code == "GRADE-ENUM"));
    }
}
