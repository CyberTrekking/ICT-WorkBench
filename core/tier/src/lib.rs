//! 三档方案（D-020 / D-418 / R-09）。**共享同一合规集合，只换排序目标**。
//!
//! 一条硬边界先说清楚：本模块**不改 D-103 的打分系数**。
//! D-020 说三档差异在「目标函数预设（成本权重 / 覆盖度 / 性能余量 / 冗余度）」，
//! 但 D-103 的系数是定死的决策值，改它要走 D-117。所以这里的做法是：
//! **Score 公式照旧，三档各用一套排序键**——经济看价、性能看富余、均衡看综合分。
//! 这样三档确实是三套独立取舍，又没人在夜里偷偷改了打分系数。
//!
//! 另一个不能松的点（R-09 / `TIER_IDENTICAL`）：三档若给出完全相同的型号 + 数量，
//! 就是「同一清单换价格」，必须拦下——这是明确写进错误码表的行为。

use ictwb_consistency::{Finding, Severity};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tier {
    Economy,
    Balanced,
    Performance,
}

impl Tier {
    pub fn all() -> [Tier; 3] {
        [Tier::Economy, Tier::Balanced, Tier::Performance]
    }

    pub fn key(self) -> &'static str {
        match self {
            Tier::Economy => "economy",
            Tier::Balanced => "balanced",
            Tier::Performance => "performance",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Tier::Economy => "经济",
            Tier::Balanced => "均衡",
            Tier::Performance => "性能",
        }
    }
}

/// 一个候选在三档排序里需要的全部事实。
/// `headroom` = 能力富余度（供给/需求的最小值，1.0 表示刚好够），由上层从需求与供给算好传进来。
#[derive(Debug, Clone, PartialEq)]
pub struct Pick {
    pub sku: String,
    /// D-103 综合分
    pub score: f64,
    /// 单价（合计）：客户看到的报价
    pub price: f64,
    /// 成本（合计）：工程商/渠道价。D-522 起经济档按它排序（用户口径：成本价是唯一计价口径）
    pub cost: f64,
    /// 能力富余度；拿不到就是 `None`，按「无信息」处理，不按 0
    pub headroom: Option<f64>,
}

impl Pick {
    pub fn new(sku: &str, score: f64, price: f64, cost: f64, headroom: Option<f64>) -> Self {
        Self { sku: sku.into(), score, price, cost, headroom }
    }
}

/// 性能档富余度的封顶倍数（D-433）。超过它的富余不再加钱。
pub const HEADROOM_CAP: f64 = 1.5;

/// 三档各自的排序键。**这是执行层选择**（D-020 只说「目标函数预设」没给算式）：
/// - 经济：先看**成本**（D-522，用户口径「成本价是唯一计价口径」），同成本再看报价、再看综合分；
///   案例 3 实测：按报价挑，选到单价 5,945 / 成本 1,442 的机型，人工挑的是 6,400 / 1,216，
///   报价省 7,280 但成本多花 3,616——经济档要的是公司少花钱，不是报价看着低。
/// - 均衡：看综合分；
/// - 性能：先看富余度（越宽裕越靠前），同富余再看综合分；富余度缺失排在同分之后。
///
/// **性能档的富余度封顶 1.5 倍**（D-433）：不封顶的话「8 口需求配 48 口」会因为富余 6 倍
/// 压过一切，变成「越贵越大越推荐」——那不是性能档，是清库存。
/// 1.5 倍以内仍按实际富余排（1.2x 优于 1.0x）；超过 1.5 倍一律视作「同档富余」，改比综合分——性能档要的是「多 50% 余量」，不是「越大越贵越好」。
pub fn compare(tier: Tier, a: &Pick, b: &Pick) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let by_score = b.score.partial_cmp(&a.score).unwrap_or(Ordering::Equal);
    let ord = match tier {
        Tier::Economy => a
            .cost
            .partial_cmp(&b.cost)
            .unwrap_or(Ordering::Equal)
            .then_with(|| a.price.partial_cmp(&b.price).unwrap_or(Ordering::Equal))
            .then(by_score),
        Tier::Balanced => by_score,
        Tier::Performance => match (a.headroom, b.headroom) {
            (Some(x), Some(y)) => y
                .min(HEADROOM_CAP)
                .partial_cmp(&x.min(HEADROOM_CAP))
                .unwrap_or(Ordering::Equal)
                .then(by_score),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => by_score,
        },
    };
    // 最后按型号名兜底，保证排序稳定可复现
    ord.then_with(|| a.sku.cmp(&b.sku))
}

/// 排好一档。
pub fn rank(tier: Tier, picks: &[Pick]) -> Vec<Pick> {
    let mut v = picks.to_vec();
    v.sort_by(|a, b| compare(tier, a, b));
    v
}

/// 方案行：型号 + 数量。签名用于判「三档同单」。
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

/// 型号 + 数量的规范化签名（按型号名排序后拼接），与行顺序无关。
pub fn signature(rows: &[Row]) -> String {
    let mut v: Vec<String> = rows.iter().map(|r| format!("{}×{}", r.sku, r.qty)).collect();
    v.sort();
    v.join("|")
}

/// 三档同单检测：任两档签名相同 → `TIER_IDENTICAL`（R-09 禁止「同一清单换价格」）。
pub fn check_distinct(tiers: &[(Tier, Vec<Row>)]) -> Vec<Finding> {
    let mut out = Vec::new();
    for i in 0..tiers.len() {
        for j in (i + 1)..tiers.len() {
            let (ta, ra) = &tiers[i];
            let (tb, rb) = &tiers[j];
            if ra.is_empty() || rb.is_empty() {
                continue; // 空档由别的判定负责，不在这里报同单
            }
            if signature(ra) == signature(rb) {
                out.push(Finding {
                    code: "TIER_IDENTICAL",
                    severity: Severity::Block,
                    detail: format!(
                        "{}档与{}档型号与数量完全相同，属「同一清单换价格」（R-09）",
                        ta.label(),
                        tb.label()
                    ),
                });
            }
        }
    }
    out
}
