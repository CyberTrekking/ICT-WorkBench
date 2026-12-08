//! 组合项聚合（3.6.3 / D-112 / R-06）。
//!
//! 组合型整机（机箱 + 引擎 + 板卡 + 电源）在方案里**必须是单行**：
//! 客户看到的是「一台机箱」，不是「一个空箱子加四块板」。子件价格不逐项可见，
//! 但**子件参数仍要参与校验**——所以聚合只影响展示，不能把子件从校验的输入里删掉。
//!
//! 另一半职责是反向的：子件在方案里、但它的父整机一个都不在，就是孤儿
//! （客户拿着电源却没有机箱）。这里按 `part_kind` 分型出码，取的是
//! `contracts/composition-graph.yaml` 的 `code_by_part_kind`，不从 relation 反推。

use std::collections::BTreeMap;

use ictwb_consistency::{Finding, Severity};

/// 子件类型。取值与 `composition-graph.yaml` 的 `part_kind` 枚举一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PartKind {
    Psu,
    Board,
    Engine,
    Module,
    License,
    Other,
}

impl PartKind {
    /// 孤儿码的分型映射（契约 `code_by_part_kind`）。
    pub fn orphan_code(self) -> &'static str {
        match self {
            PartKind::Psu => "ORPHAN_PSU",
            PartKind::Board => "ORPHAN_BOARD",
            PartKind::Engine => "ORPHAN_ENGINE",
            // module / license / other 一律走兜底码
            _ => "ORPHAN_COMPONENT",
        }
    }
}

/// 一条组合边：子件 --relation--> 父整机。
#[derive(Debug, Clone, PartialEq)]
pub struct Edge {
    pub parent: String,
    pub child: String,
    pub part_kind: PartKind,
}

impl Edge {
    pub fn new(parent: &str, child: &str, kind: PartKind) -> Self {
        Self { parent: parent.into(), child: child.into(), part_kind: kind }
    }
}

/// 方案里的一行（只关心型号与数量，价格在 delivery 层）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub sku: String,
    pub qty: u32,
}

impl Row {
    pub fn new(sku: &str, qty: u32) -> Self {
        Self { sku: sku.into(), qty }
    }
}

/// 聚合后的一行：机头 + 折进去的子件。
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub head: String,
    pub qty: u32,
    pub parts: Vec<(String, u32, PartKind)>,
}

impl Group {
    pub fn is_bundle(&self) -> bool {
        !self.parts.is_empty()
    }
}

/// 聚合结果：折叠后的行 + 孤儿结论。
#[derive(Debug, Clone, PartialEq)]
pub struct Aggregation {
    pub groups: Vec<Group>,
    pub findings: Vec<Finding>,
}

/// 把方案行按组合边折叠。
///
/// 规则（3.6.3）：
/// - 子件与其父整机**都在**方案里 → 折进父行，子件不再单独出现；
/// - 子件在、它的**任何候选父**都不在 → 孤儿，按 `part_kind` 出码；
/// - 父在、没配齐子件 → 这里**不报**（缺必要子件归 `MISSING_REQUIRED_CHILD`，
///   由组合校验负责，两个方向不能混成一个判定）。
pub fn aggregate(rows: &[Row], edges: &[Edge]) -> Aggregation {
    let present: BTreeMap<&str, u32> = rows.iter().map(|r| (r.sku.as_str(), r.qty)).collect();

    // child → 它全部的候选父（同 kind 的边合并）
    let mut parents_of: BTreeMap<&str, Vec<(&str, PartKind)>> = BTreeMap::new();
    for e in edges {
        parents_of
            .entry(e.child.as_str())
            .or_default()
            .push((e.parent.as_str(), e.part_kind));
    }

    let mut findings = Vec::new();
    let mut folded: BTreeMap<&str, Vec<(String, u32, PartKind)>> = BTreeMap::new();
    let mut consumed: Vec<&str> = Vec::new();

    for r in rows {
        let Some(cands) = parents_of.get(r.sku.as_str()) else {
            continue; // 不是任何边的子件 → 普通行
        };
        // 只看「父也在方案里」的那些候选；按契约，任一父在即不算孤儿
        let live: Vec<&(&str, PartKind)> = cands.iter().filter(|(p, _)| present.contains_key(p)).collect();
        if live.is_empty() {
            let kind = cands.iter().map(|(_, k)| *k).min().unwrap_or(PartKind::Other);
            findings.push(Finding {
                code: kind.orphan_code(),
                severity: Severity::Block,
                detail: format!(
                    "{} 在方案中，但它可配的整机（{}）一个都不在方案里",
                    r.sku,
                    cands.iter().map(|(p, _)| *p).collect::<Vec<_>>().join(" / ")
                ),
            });
            continue;
        }
        let (parent, kind) = *live[0];
        folded.entry(parent).or_default().push((r.sku.clone(), r.qty, kind));
        consumed.push(r.sku.as_str());
    }

    let mut groups = Vec::with_capacity(rows.len());
    for r in rows {
        if consumed.contains(&r.sku.as_str()) {
            continue; // 已折进父行，不再单列
        }
        let parts = folded.remove(r.sku.as_str()).unwrap_or_default();
        groups.push(Group { head: r.sku.clone(), qty: r.qty, parts });
    }

    Aggregation { groups, findings }
}

/// 任一孤儿即拦（R-06：子件不得单独当成品交付）。
pub fn passes(a: &Aggregation) -> bool {
    !a.findings.iter().any(|f| f.severity == Severity::Block)
}
