//! 三档的护栏（D-020 / D-418 / R-09）。重点是两件：三档真的不一样、不许改打分系数。

use ictwb_consistency::Severity;
use ictwb_tier::{check_distinct, rank, signature, compare, Pick, Row, Tier};

fn picks() -> Vec<Pick> {
    vec![
        // 贵但富余大、分略高
        Pick::new("SKU-EXP", 118.0, 5000.0, 1000.0, Some(2.5)),
        // 便宜但刚好够
        Pick::new("SKU-CHEAP", 112.0, 2000.0, 400.0, Some(1.0)),
        // 中间
        Pick::new("SKU-MID", 115.0, 3200.0, 640.0, Some(1.6)),
    ]
}

#[test]
fn economy_goes_cheapest_first() {
    let r = rank(Tier::Economy, &picks());
    assert_eq!(r[0].sku, "SKU-CHEAP", "经济档先看价");
    assert_eq!(r[2].sku, "SKU-EXP");
}

#[test]
fn economy_picks_lower_cost_when_price_disagrees() {
    // D-522：报价低但成本高 vs 报价高但成本低 —— 经济档必须选成本低的那个。
    // 案例 3 实测这组数字：5,945/1,442 与 6,400/1,216，按报价挑会让公司多花 3,616。
    let ps = vec![
        Pick::new("SKU-CHEAP-PRICE", 116.0, 5945.0, 1442.0, Some(1.0)),
        Pick::new("SKU-CHEAP-COST", 114.0, 6400.0, 1216.0, Some(1.0)),
    ];
    assert_eq!(rank(Tier::Economy, &ps)[0].sku, "SKU-CHEAP-COST", "经济档按成本挑，不按报价");

    // D-535：成本相同时报价也**不再是次键**——改看综合分，同分按型号名兜底。
    // 原来这里断言「报价低的 B 在前」，那正是 round 187 判为残留的那条 then(price)。
    let ps2 = vec![
        Pick::new("SKU-A", 110.0, 7000.0, 1000.0, Some(1.0)),
        Pick::new("SKU-B", 110.0, 6000.0, 1000.0, Some(1.0)),
    ];
    assert_eq!(
        rank(Tier::Economy, &ps2)[0].sku,
        "SKU-A",
        "同成本同分按型号名兜底；报价低的 B 不许因为报价上位"
    );
}

#[test]
fn balanced_goes_by_score() {
    let r = rank(Tier::Balanced, &picks());
    assert_eq!(r[0].sku, "SKU-EXP", "均衡档看 D-103 综合分");
}

#[test]
fn performance_goes_by_headroom() {
    let r = rank(Tier::Performance, &picks());
    assert_eq!(r[0].sku, "SKU-EXP", "性能档先看富余度 2.5");
    assert_eq!(r[1].sku, "SKU-MID", "其次 1.6");
    assert_eq!(r[2].sku, "SKU-CHEAP", "刚好够的排最后");
}

#[test]
fn three_tiers_actually_differ() {
    // 这组数据让三档头名各不相同，证明「三档不是同一清单」
    let ps = vec![
        Pick::new("SKU-A", 130.0, 9000.0, 1800.0, Some(1.2)),
        Pick::new("SKU-B", 120.0, 3000.0, 600.0, Some(3.0)),
        Pick::new("SKU-C", 125.0, 6000.0, 1200.0, Some(1.0)),
    ];
    assert_eq!(rank(Tier::Economy, &ps)[0].sku, "SKU-B");
    assert_eq!(rank(Tier::Balanced, &ps)[0].sku, "SKU-A");
    assert_eq!(rank(Tier::Performance, &ps)[0].sku, "SKU-B");
}

#[test]
fn missing_headroom_is_not_treated_as_zero() {
    // 拿不到富余度 = 无信息。它必须排在「已知」之后，且不能被当成 0：
    // 若当 0，它会和 headroom=0 并列，转而按型号名分先后——这里正是用这点来分辨。
    let unknown = Pick::new("SKU-A", 120.0, 3000.0, 600.0, None);
    let zero = Pick::new("SKU-Z", 120.0, 3000.0, 600.0, Some(0.0));
    let known = Pick::new("SKU-LOW", 120.0, 3000.0, 600.0, Some(1.0));

    let r = rank(Tier::Performance, &vec![unknown.clone(), zero.clone(), known.clone()]);
    assert_eq!(r[0].sku, "SKU-LOW", "富余最大的先");
    assert_eq!(r[1].sku, "SKU-Z", "已知但勉强够的次之");
    assert_eq!(r[2].sku, "SKU-A", "无信息排最后（若当 0 会按名字排到 0 前面）");
}

#[test]
fn identical_tiers_are_blocked() {
    let rows = vec![Row::new("SKU-A", 1), Row::new("SKU-B", 2)];
    let f = check_distinct(&[
        (Tier::Economy, rows.clone()),
        (Tier::Balanced, rows.clone()),
        (Tier::Performance, vec![Row::new("SKU-C", 3)]),
    ]);
    assert_eq!(f.len(), 1, "两档同单报一次");
    assert_eq!(f[0].code, "TIER_IDENTICAL");
    assert_eq!(f[0].severity, Severity::Block, "R-09 是红线，必须拦");
    assert!(f[0].detail.contains("经济") && f[0].detail.contains("均衡"));
}

#[test]
fn different_order_same_content_is_still_identical() {
    // 签名与行顺序无关：只是把行换个位置，仍算同单
    let a = vec![Row::new("SKU-A", 1), Row::new("SKU-B", 2)];
    let b = vec![Row::new("SKU-B", 2), Row::new("SKU-A", 1)];
    assert_eq!(signature(&a), signature(&b));
    let f = check_distinct(&[(Tier::Economy, a), (Tier::Balanced, b)]);
    assert_eq!(f.len(), 1);
}

#[test]
fn quantity_difference_breaks_the_tie() {
    let f = check_distinct(&[
        (Tier::Economy, vec![Row::new("SKU-A", 1)]),
        (Tier::Balanced, vec![Row::new("SKU-A", 2)]),
    ]);
    assert!(f.is_empty(), "数量不同就是不同方案，不许误报");
}

#[test]
fn empty_tier_does_not_trigger() {
    // 空档由别的判定负责（缺口清单），不在这里当同单
    let f = check_distinct(&[
        (Tier::Economy, vec![Row::new("SKU-A", 1)]),
        (Tier::Balanced, vec![]),
    ]);
    assert!(f.is_empty());
}

#[test]
fn ranking_is_stable_on_ties() {
    let a = Pick::new("SKU-Z", 120.0, 3000.0, 600.0, Some(1.0));
    let b = Pick::new("SKU-A", 120.0, 3000.0, 600.0, Some(1.0));
    assert_eq!(compare(Tier::Balanced, &a, &b), std::cmp::Ordering::Greater, "同分按型号名兜底");
    let r = rank(Tier::Balanced, &vec![a, b]);
    assert_eq!(r[0].sku, "SKU-A", "排序必须可复现");
}

#[test]
fn performance_tier_caps_headroom_at_three_times() {
    // 8 口需求：50 倍富余的超大机器不该赢过 1.5 倍富余的合适机型（D-433）
    let oversized = Pick::new("HUGE", 90.0, 10670.0, 2134.0, Some(50.0));
    let fit = Pick::new("FIT", 124.0, 280.0, 56.0, Some(1.5));
    let order = rank(Tier::Performance, &[oversized, fit]);
    assert_eq!(order[0].sku, "FIT", "封顶后比综合分，合适的胜出");
}

#[test]
fn performance_tier_still_prefers_more_headroom_below_cap() {
    let a = Pick::new("A", 120.0, 300.0, 60.0, Some(1.2));
    let b = Pick::new("B", 124.0, 300.0, 60.0, Some(2.0));
    let order = rank(Tier::Performance, &[a, b]);
    assert_eq!(order[0].sku, "B", "封顶之内富余越多越靠前，哪怕分略低");
}
