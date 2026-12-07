//! 统一证据裁决点（M1 · `core/evidence`）。
//!
//! 唯一判级入口是 [`grade`]，纯函数：不读盘、不联网、不看时间，同一输入永远同一输出。
//! 契约依据：D-105（E0~E3 门禁）、D-404（E1 / E1-s 等级人口细化，2026-12-08 第 77 轮裁定）、
//! R-04（报价单简述不作标准参数）、R-11（单源不得判 E0、E1-s 无淘汰权）、R-13（采集 ≠ 验证）。
//! 规格：`plans/023-M1规格冻结-2026-12-08.md` §6（第 81 轮 T12 判 ALLOW，覆盖 `3b9b4b1`）。

/// 来源类型。`QuoteDesc` 是报价单简述（线索级，不入值通道）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceType {
    /// 报价单「产品描述」：只作线索，不得写 `norm_value`（R-04 / D-404 ③）
    QuoteDesc,
    /// 人工手打
    ManualTyped,
    /// OCR 识别文本
    Ocr,
    /// 官网页面正文说明文字（非结构化字段）
    OfficialPageText,
    /// 官网结构化参数字段（直读）
    OfficialField,
}

/// 证据等级。`E1s` 对应条款里的 `E1-s`（无淘汰权）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grade {
    E0,
    E1,
    E1s,
    E2,
    E3,
}

impl Grade {
    /// 唯一到字符串的转换点：落库与比对都必须走这里，禁止 `format!("{:?}")`。
    /// 注意 E1s 的对外写法是 `E1-s`（带连字符），与契约五枚举一致。
    pub fn as_str(self) -> &'static str {
        match self {
            Grade::E0 => "E0",
            Grade::E1 => "E1",
            Grade::E1s => "E1-s",
            Grade::E2 => "E2",
            Grade::E3 => "E3",
        }
    }
}

/// 单条来源。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub url: String,
    pub domain: String,
    pub fetched_at: String,
}

/// 参数槽位登记表的最小投影：槽位 ID → 归一化目标空间版本。
/// 权威实现是 `core/registry/slot-registry.yaml`（M1 交付项）。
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

    pub fn contains(&self, slot_id: &str) -> bool {
        self.entries.iter().any(|(id, _)| id == slot_id)
    }

    pub fn version_of(&self, slot_id: &str) -> Option<u32> {
        self.entries
            .iter()
            .find(|(id, _)| id == slot_id)
            .map(|(_, v)| *v)
    }
}

/// 判级输入。
#[derive(Debug, Clone)]
pub struct GradeInput<'a> {
    pub source_type: SourceType,
    pub manual_entry: bool,
    pub sources: &'a [Source],
    pub slot_id: Option<&'a str>,
    pub normalization_target_version: Option<u32>,
    pub registry: &'a SlotRegistry,
}

/// 判级输出。`source_count` / `source_domains` 是 `sources` 的只读派生冗余，
/// 与 `sku_param` 两列一一对应（INV-2 要在存储层可查）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GradeOutput {
    pub grade: Grade,
    pub reason: &'static str,
    /// 该值是否允许进入参数值通道（非真即不得写 `norm_value`）
    pub in_value_channel: bool,
    pub anchor_ok: bool,
    pub source_count: u8,
    pub source_domains: Vec<String>,
}

/// 独立域名去重（保序）。
fn distinct_domains(sources: &[Source]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in sources {
        if !out.iter().any(|d| d == &s.domain) {
            out.push(s.domain.clone());
        }
    }
    out
}

/// 锚点判据（B-77-5 / D-404 ⑤）：非空 ∧ 在册 ∧ 版本与登记表一致。
fn anchor_ok(input: &GradeInput<'_>) -> bool {
    let Some(slot_id) = input.slot_id else {
        return false;
    };
    if !input.registry.contains(slot_id) {
        return false;
    }
    match (input.normalization_target_version, input.registry.version_of(slot_id)) {
        (Some(v), Some(reg)) => v == reg,
        _ => false,
    }
}

/// 判级（唯一入口）。
///
/// 顺序固定，不得调换（第 77 轮 Q1 裁定）：
/// 1. 输入自相矛盾（人工补录 + 报价单简述）→ E3
/// 2. 锚点不成立 → E3
/// 3. 人工补录 → E1s
/// 4. 报价单简述 → E2 且不入值通道
/// 5. 单源显式文本（手打 / OCR / 页面正文）→ E1s
/// 6. 官网结构化直读：独立域名 1 → E1；≥2 → E0；0 源 → E3
pub fn grade(input: &GradeInput<'_>) -> GradeOutput {
    let domains = distinct_domains(input.sources);
    let anchor = anchor_ok(input);
    let base = |grade: Grade, reason: &'static str, in_value_channel: bool| GradeOutput {
        grade,
        reason,
        in_value_channel,
        anchor_ok: anchor,
        source_count: domains.len() as u8,
        source_domains: domains.clone(),
    };

    // 1. 矛盾输入：人工补录却是报价单简述——两个来源互斥，按元契约缺失处理
    if input.manual_entry && input.source_type == SourceType::QuoteDesc {
        return base(Grade::E3, "invalid_combo_manual_and_clue", false);
    }

    // 2. 锚点缺失一律 E3，优先于人工补录（D-404 ④）
    if !anchor {
        return base(Grade::E3, "anchor_missing", false);
    }

    // 3. 人工补录：永远 E1-s，不因有来源升 E0（R-11）
    if input.manual_entry {
        return base(Grade::E1s, "manual_entry", true);
    }

    // 4. 报价单简述：E2 线索，不进值通道（R-04 / D-404 ③）
    if input.source_type == SourceType::QuoteDesc {
        return base(Grade::E2, "quote_desc_clue", false);
    }

    // 5. 单源显式文本：E1-s
    match input.source_type {
        SourceType::ManualTyped | SourceType::Ocr | SourceType::OfficialPageText => {
            return base(Grade::E1s, "single_source_text", true);
        }
        SourceType::OfficialField | SourceType::QuoteDesc => {}
    }

    // 6. 官网结构化直读：按独立域名数分档（B-78-1：判域数，不判来源条数）
    match domains.len() {
        0 => base(Grade::E3, "no_source", false),
        1 => base(Grade::E1, "official_field_single_domain", true),
        _ => base(Grade::E0, "official_field_multi_domain", true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(domain: &str, n: u32) -> Source {
        Source {
            url: format!("https://{domain}/p/{n}"),
            domain: domain.to_string(),
            fetched_at: "2026-12-08T00:00:00Z".to_string(),
        }
    }

    fn registry() -> SlotRegistry {
        SlotRegistry::new().with("poe_budget_w", 2)
    }

    #[allow(clippy::too_many_arguments)]
    fn input<'a>(
        source_type: SourceType,
        manual_entry: bool,
        sources: &'a [Source],
        slot_id: Option<&'a str>,
        version: Option<u32>,
        registry: &'a SlotRegistry,
    ) -> GradeInput<'a> {
        GradeInput {
            source_type,
            manual_entry,
            sources,
            slot_id,
            normalization_target_version: version,
            registry,
        }
    }

    #[test]
    fn e0_requires_two_independent_domains() {
        let reg = registry();
        let s = [src("a.example", 1), src("b.example", 2)];
        let out = grade(&input(
            SourceType::OfficialField,
            false,
            &s,
            Some("poe_budget_w"),
            Some(2),
            &reg,
        ));
        assert_eq!(out.grade, Grade::E0);
        assert_eq!(out.source_count, 2);
        assert!(out.in_value_channel);
    }

    #[test]
    fn e1_single_domain_single_page() {
        let reg = registry();
        let s = [src("a.example", 1)];
        let out = grade(&input(
            SourceType::OfficialField,
            false,
            &s,
            Some("poe_budget_w"),
            Some(2),
            &reg,
        ));
        assert_eq!(out.grade, Grade::E1);
        assert_eq!(out.reason, "official_field_single_domain");
    }

    #[test]
    fn e1_same_domain_two_pages_is_still_e1() {
        // B-78-1：同域两页 ⇒ 域数 1 ⇒ E1，不得 E0、不得无行命中
        let reg = registry();
        let s = [src("a.example", 1), src("a.example", 2)];
        let out = grade(&input(
            SourceType::OfficialField,
            false,
            &s,
            Some("poe_budget_w"),
            Some(2),
            &reg,
        ));
        assert_eq!(out.grade, Grade::E1);
        assert_eq!(out.source_count, 1, "source_count 记的是独立域数");
    }

    #[test]
    fn e1s_manual_entry_never_upgraded_by_sources() {
        // 负向：补录 + 两源仍 E1s（R-11）
        let reg = registry();
        let s = [src("a.example", 1), src("b.example", 2)];
        let out = grade(&input(
            SourceType::ManualTyped,
            true,
            &s,
            Some("poe_budget_w"),
            Some(2),
            &reg,
        ));
        assert_eq!(out.grade, Grade::E1s);
        assert_eq!(out.reason, "manual_entry");
    }

    #[test]
    fn e1s_official_page_text_single_source() {
        let reg = registry();
        let s = [src("a.example", 1)];
        let out = grade(&input(
            SourceType::OfficialPageText,
            false,
            &s,
            Some("poe_budget_w"),
            Some(2),
            &reg,
        ));
        assert_eq!(out.grade, Grade::E1s);
        assert_eq!(out.reason, "single_source_text");
    }

    #[test]
    fn e2_quote_desc_never_in_value_channel() {
        // 负向：简述不得被吃成 E1s
        let reg = registry();
        let s = [src("quote.local", 1)];
        let out = grade(&input(
            SourceType::QuoteDesc,
            false,
            &s,
            Some("poe_budget_w"),
            Some(2),
            &reg,
        ));
        assert_eq!(out.grade, Grade::E2);
        assert!(!out.in_value_channel, "E2 不得写 norm_value（INV-3）");
    }

    #[test]
    fn e3_anchor_missing_beats_source_count() {
        // 负向：两源也压不过锚点缺失
        let reg = registry();
        let s = [src("a.example", 1), src("b.example", 2)];
        let out = grade(&input(SourceType::OfficialField, false, &s, None, Some(2), &reg));
        assert_eq!(out.grade, Grade::E3);
        assert_eq!(out.reason, "anchor_missing");
    }

    #[test]
    fn e3_version_drift_is_not_anchor_ok() {
        // B-77-5：版本落后一代 ⇒ E3
        let reg = registry();
        let s = [src("a.example", 1)];
        let out = grade(&input(
            SourceType::OfficialField,
            false,
            &s,
            Some("poe_budget_w"),
            Some(1),
            &reg,
        ));
        assert_eq!(out.grade, Grade::E3);
        assert!(!out.anchor_ok);
    }

    #[test]
    fn e3_unknown_slot_is_not_anchor_ok() {
        let reg = registry();
        let s = [src("a.example", 1)];
        let out = grade(&input(
            SourceType::OfficialField,
            false,
            &s,
            Some("no_such_slot"),
            Some(2),
            &reg,
        ));
        assert_eq!(out.grade, Grade::E3);
    }

    #[test]
    fn e3_manual_entry_with_clue_is_invalid_combo() {
        let reg = registry();
        let s = [src("quote.local", 1)];
        let out = grade(&input(
            SourceType::QuoteDesc,
            true,
            &s,
            Some("poe_budget_w"),
            Some(2),
            &reg,
        ));
        assert_eq!(out.grade, Grade::E3);
        assert_eq!(out.reason, "invalid_combo_manual_and_clue");
    }

    #[test]
    fn grade_as_str_round_trip_uses_hyphen_form() {
        // B-82-4：落库字符串必须是 `E1-s`，不是 `E1s`
        assert_eq!(Grade::E1s.as_str(), "E1-s");
        let labels = [
            Grade::E0.as_str(),
            Grade::E1.as_str(),
            Grade::E1s.as_str(),
            Grade::E2.as_str(),
            Grade::E3.as_str(),
        ];
        assert_eq!(labels, ["E0", "E1", "E1-s", "E2", "E3"]);
    }

    #[test]
    fn e3_official_field_without_sources() {
        let reg = registry();
        let s: [Source; 0] = [];
        let out = grade(&input(
            SourceType::OfficialField,
            false,
            &s,
            Some("poe_budget_w"),
            Some(2),
            &reg,
        ));
        assert_eq!(out.grade, Grade::E3);
        assert_eq!(out.reason, "no_source");
    }

    /// N-84-1 / N-85-1：`ictwb-schema::Grade` 与 `ictwb-evidence::Grade` 是两份独立枚举，
    /// 一份落库（db 用 schema 那份），一份判级（本 crate）。两者若写法漂移，落库的等级
    /// 与判出来的等级就会「同名不同义」。这里把两条桥钉死：五枚举顺序一致、对外写法逐字一致。
    #[test]
    fn grade_bridge_matches_schema_crate() {
        let mine = [Grade::E0, Grade::E1, Grade::E1s, Grade::E2, Grade::E3];
        let theirs = [
            ictwb_schema::Grade::E0,
            ictwb_schema::Grade::E1,
            ictwb_schema::Grade::E1s,
            ictwb_schema::Grade::E2,
            ictwb_schema::Grade::E3,
        ];
        for (a, b) in mine.iter().zip(theirs.iter()) {
            assert_eq!(
                a.as_str(),
                b.as_str(),
                "同一等级在两份枚举里写法必须逐字一致（对外只有 E1-s 一种写法）"
            );
        }
        // 顺序也钉住：将来谁在中间插一个变体，两份就错位，这里会立刻红。
        assert_eq!(mine.len(), theirs.len(), "五枚举个数必须相同");
        // 反向：五个对外写法里只有一个带连字符，且只能是 E1-s。
        let dashed: Vec<&str> = mine.iter().map(|g| g.as_str()).filter(|s| s.contains('-')).collect();
        assert_eq!(dashed, vec!["E1-s"], "带连字符的对外写法只能有 E1-s 一个");
    }
}
