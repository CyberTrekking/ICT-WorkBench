//! D-417 / D-418 的护栏：引擎淘汰、规则选谁；规则不得改判定，也不得静默失效。
//!
//! 全部用中性占位型号（R-03），不写任何真实品牌型号。

use std::collections::BTreeMap;

use ictwb_match::prefer::{rank, rank_with_budget, Preference, Why};

fn ctx(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn v(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// 用户当场举的例子：别墅场景两个都合规、引擎排序 A 胜出，但规则说别墅用 B。
#[test]
fn rule_picks_inside_compliant_set_and_keeps_the_rest() {
    let ordered = v(&["SKU-A", "SKU-B", "SKU-C"]);
    let prefs = [Preference::new("R-001", "SKU-B").when("scene", &["residential"])];
    let (out, log) = rank(&ordered, &prefs, &ctx(&[("scene", "residential")]));

    assert_eq!(out, v(&["SKU-B", "SKU-A", "SKU-C"]), "B 置顶，A 退居第二但保留");
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].why, Why::Hit);
    assert_eq!(log[0].why.notice("R-001"), None, "生效不打扰用户");
}

#[test]
fn rule_cannot_revive_a_rejected_candidate() {
    // 被 judge 判死的型号压根进不了 candidates，规则只能报「无法执行」
    let ordered = v(&["SKU-A", "SKU-C"]);
    let prefs = [Preference::new("R-002", "SKU-REJECTED").when("scene", &["residential"])];
    let (out, log) = rank(&ordered, &prefs, &ctx(&[("scene", "residential")]));

    assert_eq!(out, ordered, "列表不许因为规则而变动");
    assert_eq!(log[0].why, Why::NotInCandidates);
    let msg = log[0].why.notice("R-002").unwrap();
    assert!(msg.contains("无法执行") && msg.contains("R-002"));
}

#[test]
fn rule_for_another_scene_stays_silent() {
    let ordered = v(&["SKU-A", "SKU-B"]);
    let prefs = [Preference::new("R-003", "SKU-B").when("scene", &["residential"])];
    let (out, log) = rank(&ordered, &prefs, &ctx(&[("scene", "office")]));

    assert_eq!(out, ordered);
    assert_eq!(log[0].why, Why::OutOfScope);
    assert_eq!(log[0].why.notice("R-003"), None, "不适用时不打扰用户");
}

#[test]
fn missing_scene_does_not_guess() {
    let ordered = v(&["SKU-A", "SKU-B"]);
    let prefs = [Preference::new("R-004", "SKU-B").when("scene", &["residential"])];
    let (_, log) = rank(&ordered, &prefs, &ctx(&[]));
    assert_eq!(log[0].why, Why::OutOfScope, "判不出场景就不套规则（D-415）");
}

#[test]
fn budget_can_veto_in_one_tier_only() {
    let ordered = v(&["SKU-A", "SKU-B"]);
    let prefs = [Preference::new("R-005", "SKU-B")];
    let c = ctx(&[]);

    // 经济档：B 太贵 → 让，标注「为控预算偏离」
    let (eco, log) = rank_with_budget(&ordered, &prefs, &c, |s| s == "SKU-B");
    assert_eq!(eco, ordered);
    assert_eq!(log[0].why, Why::OverBudget);
    assert!(log[0].why.notice("R-005").unwrap().contains("为控预算偏离"));

    // 性能档：预算不管 → 仍然顶 B（D-418 三档各自判定）
    let (perf, log2) = rank_with_budget(&ordered, &prefs, &c, |_| false);
    assert_eq!(perf, v(&["SKU-B", "SKU-A"]));
    assert_eq!(log2[0].why, Why::Hit);
}

#[test]
fn conflicting_rules_go_to_human_instead_of_picking_one() {
    let ordered = v(&["SKU-A", "SKU-B", "SKU-C"]);
    let prefs = [
        Preference::new("R-006", "SKU-B"),
        Preference::new("R-007", "SKU-C"),
    ];
    let (out, log) = rank(&ordered, &prefs, &ctx(&[]));

    assert_eq!(out, ordered, "冲突时不许擅自换序");
    assert!(log.iter().all(|d| matches!(d.why, Why::Conflict { .. })));
    assert_eq!(log.len(), 2, "两条规则都要留痕");
}

#[test]
fn two_rules_agreeing_on_same_sku_do_not_conflict() {
    let ordered = v(&["SKU-A", "SKU-B"]);
    let prefs = [Preference::new("R-008", "SKU-B"), Preference::new("R-009", "SKU-B")];
    let (out, log) = rank(&ordered, &prefs, &ctx(&[]));
    assert_eq!(out, v(&["SKU-B", "SKU-A"]));
    assert!(log.iter().any(|d| d.why == Why::Hit));
    assert!(!log.iter().any(|d| matches!(d.why, Why::Conflict { .. })));
}

#[test]
fn empty_inputs_do_not_panic() {
    let (out, log) = rank(&[], &[], &ctx(&[]));
    assert!(out.is_empty() && log.is_empty());
    let (out2, _) = rank(&[], &[Preference::new("R-010", "SKU-A")], &ctx(&[]));
    assert!(out2.is_empty(), "空候选不能凭空造出一个型号");
}

#[test]
fn multi_slot_condition_requires_all() {
    let prefs = [Preference::new("R-011", "SKU-B")
        .when("scene", &["residential"])
        .when("scene_area_band", &["ge_2000"])];
    let ordered = v(&["SKU-A", "SKU-B"]);

    let (hit, _) = rank(&ordered, &prefs, &ctx(&[("scene", "residential"), ("scene_area_band", "ge_2000")]));
    assert_eq!(hit[0], "SKU-B");

    let (miss, log) = rank(&ordered, &prefs, &ctx(&[("scene", "residential"), ("scene_area_band", "b100_300")]));
    assert_eq!(miss, ordered, "面积段不匹配就不套");
    assert_eq!(log[0].why, Why::OutOfScope);
}
