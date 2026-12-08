//! 规则择优层：**引擎负责淘汰，规则负责选谁**（D-417 / D-418）。
//!
//! 这一层只做一件事：拿引擎已经判过、已经排好序的**合规候选**，把规则指定的那个型号提到最前。
//! 它**不判定、不淘汰、不放宽硬约束**——被 `match::judge` 判死的候选根本不会出现在入参里，
//! 所以规则没有任何办法把一个不合规的型号救回来。这是分层的关键，不是礼貌说法。
//!
//! 三种不生效的情形都必须**说出来**，不许静默：
//! - 条件不匹配当前场景（`OutOfScope`）——规则与这单无关；
//! - 偏好型号不在合规集合（`NotInCandidates`）——被淘汰 / 不在库 / 未采购，结果页要标注「规则 R-xxx 无法执行」；
//! - 该档预算撑不住（`OverBudget`）——D-418 允许让，但要标注「为控预算偏离规则 R-xxx」；
//! - 多条规则命中且指向不同型号（`Conflict`）——不静默取其一，交用户裁决。

use std::collections::BTreeMap;

/// 一条自然语言规则解析出来的、可机检的条件。
///
/// `when` 是「槽位 → 允许值集合」的合取；空 `when` 表示无场景限定（任何单都命中）。
/// 槽位名取 `core/registry/slot-registry.yaml` 的 id，不写自由文本场景名（D-419）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preference {
    pub rule_id: String,
    pub when: Vec<(String, Vec<String>)>,
    pub prefer: String,
}

impl Preference {
    pub fn new(rule_id: &str, prefer: &str) -> Self {
        Self {
            rule_id: rule_id.to_string(),
            when: Vec::new(),
            prefer: prefer.to_string(),
        }
    }

    pub fn when(mut self, slot: &str, allowed: &[&str]) -> Self {
        self.when.push((
            slot.to_string(),
            allowed.iter().map(|s| s.to_string()).collect(),
        ));
        self
    }

    /// 这条规则是否适用于当前需求。任一槽位缺失即视为不适用（判不出就别硬套）。
    pub fn hits(&self, ctx: &BTreeMap<String, String>) -> bool {
        self.when.iter().all(|(slot, allowed)| {
            ctx.get(slot)
                .is_some_and(|v| allowed.iter().any(|a| a == v))
        })
    }
}

/// 规则为什么生效 / 为什么不生效。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    Hit,
    OutOfScope,
    NotInCandidates,
    OverBudget,
    Conflict { with: String },
}

impl Why {
    /// 结果页要显示给用户的那句话；`Hit` 不需要提示。
    pub fn notice(&self, rule_id: &str) -> Option<String> {
        match self {
            Why::Hit => None,
            Why::OutOfScope => None, // 与这单无关，不打扰用户
            Why::NotInCandidates => Some(format!("规则 {rule_id} 无法执行：指定型号不在可选范围内")),
            Why::OverBudget => Some(format!("为控预算偏离规则 {rule_id}")),
            Why::Conflict { with } => Some(format!("规则 {rule_id} 与 {with} 冲突，需人工裁决")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub rule_id: String,
    pub why: Why,
}

/// 按规则重排合规候选。`ordered` 是引擎排好的顺序，返回的列表只做**换位**，不增不减。
///
/// `over_budget` 由调用方（tier 层）判定：这一档里该型号是否明显超出预算。
/// 把预算判定留在外面，是因为「明显超出」的阈值是每档自己的、且走 D-117 另定（D-418）。
pub fn rank_with_budget<F>(
    ordered: &[String],
    prefs: &[Preference],
    ctx: &BTreeMap<String, String>,
    over_budget: F,
) -> (Vec<String>, Vec<Decision>)
where
    F: Fn(&str) -> bool,
{
    let mut log = Vec::new();
    let mut matched: Vec<&Preference> = Vec::new();
    for p in prefs {
        if p.hits(ctx) {
            matched.push(p);
        } else {
            log.push(Decision { rule_id: p.rule_id.clone(), why: Why::OutOfScope });
        }
    }

    if matched.is_empty() {
        return (ordered.to_vec(), log);
    }

    // 命中多条却指向不同型号：不挑一条了事，全部记冲突，维持引擎排序（D-417）
    let first = matched[0];
    if let Some(other) = matched
        .iter()
        .find(|p| p.prefer != first.prefer)
    {
        for p in &matched {
            log.push(Decision {
                rule_id: p.rule_id.clone(),
                why: Why::Conflict { with: other.rule_id.clone() },
            });
        }
        return (ordered.to_vec(), log);
    }

    // 多条规则指向同一型号：视为一致，记第一条为生效
    let winner = first;
    if !ordered.iter().any(|s| s == &winner.prefer) {
        log.push(Decision {
            rule_id: winner.rule_id.clone(),
            why: Why::NotInCandidates,
        });
        return (ordered.to_vec(), log);
    }
    if over_budget(&winner.prefer) {
        log.push(Decision { rule_id: winner.rule_id.clone(), why: Why::OverBudget });
        return (ordered.to_vec(), log);
    }

    let mut out = Vec::with_capacity(ordered.len());
    out.push(winner.prefer.clone());
    out.extend(ordered.iter().filter(|s| **s != winner.prefer).cloned());
    log.push(Decision { rule_id: winner.rule_id.clone(), why: Why::Hit });
    (out, log)
}

/// 不考虑预算的重排（单档评估、单元测试用）。
pub fn rank(
    ordered: &[String],
    prefs: &[Preference],
    ctx: &BTreeMap<String, String>,
) -> (Vec<String>, Vec<Decision>) {
    rank_with_budget(ordered, prefs, ctx, |_| false)
}
