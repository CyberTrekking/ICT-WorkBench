//! 槽位 → 官网参数字段的映射（D-420）。
//!
//! 为什么要有这一层：判定要按「槽位」取值（电口数、PoE 预算……），而官网给的是
//! 一堆自由标题（「整机最大PoE输出功率」「单口最大PoE输出功率」……）。两者之间的
//! 对应关系原先硬编码在 `FIELD_RULES`（3 条），现在外置成 `config/slot-field-map.json`，
//! 可增删、可复核、可被探针脚本（`scripts/audit_slot_coverage.py`）统计覆盖率。
//!
//! 与 `param_field` 的关系，避免误解：
//! - `param_field` 回答「**有哪些字段**」（835 条采集目标，D-410）；
//! - 本模块回答「**哪些字段归哪个槽位**」（约 140 条参与判定）；
//! - 两者不是替代关系。剩下的 690+ 字段只作参数详情展示，不进判定。
//!
//! 匹配语义与旧 `field_matches` **逐字一致**：先判排除、再判包含。这个顺序不能换——
//! 换掉就会把「单口 30W」当成整机预算，判出「81 台都不满足 370W」的假淘汰。

use serde_json::Value;

/// 配置内嵌在二进制里（改配置要重编），运行时可用 [`SlotFieldMap::from_json`] 覆盖。
const BUILTIN: &str = include_str!("../../../config/slot-field-map.json");

/// 一个槽位的取数规则。
#[derive(Debug, Clone, PartialEq)]
pub struct SlotRule {
    pub slot: String,
    /// `count` / `watts` / `enum` / `bool`
    pub value_kind: String,
    /// `sum` / `max` / `first`
    pub aggregate: String,
    /// 有总计字段时优先取它，避免与分项重复相加
    pub prefer: Vec<String>,
    pub include: Vec<String>,
    /// 命中即否决，**优先于 include**
    pub exclude: Vec<String>,
    /// 取到的是标准名而非瓦数，须经 `normalize::poe_standards` 换算
    pub from_standard: bool,
    /// `value_kind = "has"` 时的关键词表：原文里出现任一即判真（D-543）。
    /// 用于「上联口 = 1 x 2.5G SC分光口」这类**靠原文关键字定性质**的槽位，
    /// 布尔解析只认「支持/不支持」，认不出「分光」这种物理介质名。
    pub has: Vec<String>,
    /// 值的过滤词（D-552）：标题命中还不够，**原文值**里必须含其中之一才算。
    /// 用于「上联口」这类同名不同义的标题——OLT 写 `2 x 10G SFP+ 全光口`，
    /// AP 写 `1 x 千兆SC分光口`、`1000Mbps`，标题完全一样，只能靠值区分。
    pub val_include: Vec<String>,
    pub note: String,
}

#[derive(Debug, Clone)]
pub struct SlotFieldMap {
    pub version: u64,
    pub slots: Vec<SlotRule>,
}

impl SlotFieldMap {
    /// 内置配置（随包）。
    pub fn builtin() -> Result<Self, String> {
        Self::from_json(BUILTIN)
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        let v: Value = serde_json::from_str(text).map_err(|e| format!("配置不是合法 JSON: {e}"))?;
        let version = v.get("version").and_then(Value::as_u64).unwrap_or(0);
        let obj = v
            .get("slots")
            .and_then(Value::as_object)
            .ok_or_else(|| "配置缺少 slots 对象".to_string())?;

        let mut slots = Vec::with_capacity(obj.len());
        for (name, rule) in obj {
            slots.push(SlotRule {
                slot: name.clone(),
                value_kind: str_field(rule, "value_kind")?,
                aggregate: str_field(rule, "aggregate")?,
                prefer: str_list(rule, "prefer"),
                include: str_list(rule, "include"),
                exclude: str_list(rule, "exclude"),
                from_standard: rule
                    .get("from_standard")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                has: str_list(rule, "has"),
                val_include: str_list(rule, "val_include"),
                note: rule
                    .get("note")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            });
        }
        if slots.is_empty() {
            return Err("slots 为空".to_string());
        }
        Ok(Self { version, slots })
    }

    pub fn rule_for(&self, slot: &str) -> Option<&SlotRule> {
        self.slots.iter().find(|r| r.slot == slot)
    }

    /// 标题是否命中某槽位。**先判排除、再判包含**——顺序不可换。
    pub fn matches(&self, slot: &str, title: &str) -> bool {
        self.rule_for(slot)
            .map(|r| rule_matches(r, title))
            .unwrap_or(false)
    }
}

/// 单条规则匹配。公开出来，方便调用方在不持有整张表时复用同一语义。
pub fn rule_matches(rule: &SlotRule, title: &str) -> bool {
    if rule.exclude.iter().any(|x| title.contains(x.as_str())) {
        return false;
    }
    rule.include.iter().any(|x| title.contains(x.as_str()))
}

fn str_field(v: &Value, key: &str) -> Result<String, String> {
    v.get(key)
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .ok_or_else(|| format!("规则缺少字符串字段 `{key}`"))
}

fn str_list(v: &Value, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default()
}
