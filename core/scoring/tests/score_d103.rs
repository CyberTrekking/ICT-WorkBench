//! D-103 打分公式的护栏：系数不许漂、容差不许错、缺值不许当 0、总分必须可解释。
//!
//! 用中性占位型号（R-03），不写任何真实型号。

use ictwb_schema::Grade;
use ictwb_scoring::*;

fn cfg() -> Config {
    Config::builtin().expect("内置权重表必须可解析")
}

fn supply(pairs: &[(&str, f64)]) -> Supply {
    pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
}

fn input<'a>(expect: &'a [Expectation], sup: &'a Supply) -> Input<'a> {
    Input {
        expect,
        supply: sup,
        grade: Grade::E1,
        alt_cost: 0.0,
        weak_match: 0.0,
    }
}

/// D-103 六项系数逐字一致。**售价项已彻底删除，不是置 0**（D-542）：
/// 用户口径「售价只做展示、辅助使用，所有涉及价格估算、对比的全部以成本价」。
/// 留一个恒为 0 的项等于留后门——有人调回非 0 就悄悄复活，故整项移除。
#[test]
fn coefficients_match_d103_verbatim() {
    let c = cfg();
    assert_eq!(c.weights.base, 100.0);
    assert_eq!(c.weights.coverage, 20.0);
    assert_eq!(c.weights.over_penalty, 30.0);
    assert_eq!(c.weights.alt_cost, 15.0);
    assert_eq!(c.weights.evidence, 5.0);
    assert_eq!(c.weights.weak_match, 3.0);
}

#[test]
fn tolerances_match_d103_verbatim() {
    let c = cfg();
    // 端口：max(4, 0.2×需求)
    assert_eq!(c.tolerance_of("copper_ports", 10.0), 4.0, "0.2×10=2 < 4，取下限 4");
    assert_eq!(c.tolerance_of("copper_ports", 100.0), 20.0);
    // PoE 功率与 AC 带机量：0.3×需求
    assert!((c.tolerance_of("poe_budget_w", 100.0) - 30.0).abs() < 1e-9);
    assert!((c.tolerance_of("need_ac", 10.0) - 3.0).abs() < 1e-9);
    // 速率：0，不允许越级
    assert_eq!(c.tolerance_of("uplink_speed", 10.0), 0.0);
}

#[test]
fn exact_fit_is_not_over_provision() {
    // 7.2：供给 = 需求是精准匹配，零过配
    let e = [Expectation::new("copper_ports", 24.0)];
    let s = supply(&[("copper_ports", 24.0)]);
    let r = score(&input(&e, &s), &cfg());
    assert!(r.over.is_empty(), "供给等于需求不得计过配");
    assert!(r.unmet.is_empty());
    // D-542：公式里没有售价项，分只由能力与证据决定
    assert_eq!(r.total, 100.0 + 20.0 + 5.0 * 0.85, "base + coverage + evidence");
}

#[test]
fn over_counts_only_after_tolerance() {
    // 需求 10 口，容差 max(4, 2)=4；供给 14 → 恰好不超；供给 15 → 超 1
    let e = [Expectation::new("copper_ports", 10.0)];
    let ok = score(&input(&e, &supply(&[("copper_ports", 14.0)])), &cfg());
    assert!(ok.over.is_empty(), "落在容差内不算过配");
    let bad = score(&input(&e, &supply(&[("copper_ports", 15.0)])), &cfg());
    assert_eq!(bad.over.len(), 1);
    assert!((bad.over[0].1 - 1.0).abs() < 1e-9);
    assert!(bad.total < ok.total, "过配必须扣分");
}

#[test]
fn speed_overclock_is_always_punished() {
    // 速率容差 0：需求 1G 给 10G 就是过配（不允许越级）
    let e = [Expectation::new("uplink_speed", 1.0)];
    let r = score(&input(&e, &supply(&[("uplink_speed", 10.0)])), &cfg());
    assert_eq!(r.over.len(), 1);
    assert!(r.over[0].1 > 0.0);
}

#[test]
fn missing_supply_is_unmet_not_zero() {
    let e = [Expectation::new("fiber_ports", 2.0)];
    let s = supply(&[]);
    let r = score(&input(&e, &s), &cfg());
    assert_eq!(r.unmet, vec!["fiber_ports".to_string()]);
    // D-538 之后价格项为 0，不能再拿「总分 < 100」当证据；改成与同条件满足项比：
    // 缺供给必须比不缺的前面少拿 coverage 那一份。
    let full = score(&input(&e, &supply(&[("fiber_ports", 2.0)])), &cfg());
    assert!(r.total < full.total, "未满足要扣 coverage：{} vs {}", r.total, full.total);
}

#[test]
fn total_equals_sum_of_terms() {
    let e = [Expectation::new("copper_ports", 24.0), Expectation::new("poe", 12.0)];
    let s = supply(&[("copper_ports", 30.0), ("poe", 24.0)]);
    let r = score(&input(&e, &s), &cfg());
    let sum: f64 = r.terms.iter().map(|t| t.contribution).sum();
    assert!((sum - r.total).abs() < 1e-9, "可解释性：分项之和必须等于总分");
    // D-542：售价项已删除，剩 base / coverage / over_penalty / alt_cost / evidence / weak_match 六项
    assert_eq!(r.terms.len(), 6, "六项一个不少");
    assert!(
        r.terms.iter().all(|t| t.name != "price_norm"),
        "售价不得出现在分项里——它不是能力也不是证据"
    );
}

#[test]
fn evidence_grade_affects_order_not_verdict() {
    let e = [Expectation::new("copper_ports", 24.0)];
    let s = supply(&[("copper_ports", 24.0)]);
    let hi = score(&Input { grade: Grade::E0, ..input(&e, &s) }, &cfg());
    let lo = score(&Input { grade: Grade::E3, ..input(&e, &s) }, &cfg());
    assert!(hi.total > lo.total, "证据强的排前面");
    assert_eq!(hi.unmet.len(), lo.unmet.len(), "但证据不改变是否满足");
}

#[test]
fn bad_config_is_rejected_not_silently_defaulted() {
    assert!(Config::from_json("{}").is_err());
    assert!(Config::from_json(r#"{"weights":{"base":100}}"#).is_err());
}

#[test]
fn star_only_breaks_exact_ties() {
    let s1 = supply(&[("copper_ports", 24.0)]);
    let e = [Expectation::new("copper_ports", 24.0)];
    let r = score(&input(&e, &s1), &cfg());
    let a = ("SKU-A".to_string(), r.clone(), false);
    let b = ("SKU-B".to_string(), r.clone(), true);
    let mut same = vec![a.clone(), b.clone()];
    same.sort_by(order);
    assert_eq!(same[0].0, "SKU-B", "同分时星标排前");

    // 分高哪怕没星也赢：星标只做 tie-break，永远救不了低分（R-24）
    let higher = Score { total: r.total + 1.0, ..r.clone() };
    let c = ("SKU-C".to_string(), higher, false);
    let mut mixed = vec![a.clone(), c.clone()];
    mixed.sort_by(order);
    assert_eq!(mixed[0].0, "SKU-C", "分高就赢，星标救不了");
}
