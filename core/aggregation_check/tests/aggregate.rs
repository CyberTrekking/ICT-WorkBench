//! 组合聚合护栏（3.6.3 / D-112 / R-06）：子件折进父行、孤儿按类型出码、两个方向不混判。

use ictwb_aggregation_check::*;
use ictwb_consistency::Severity;

#[test]
fn chassis_with_parts_becomes_one_row() {
    let rows = vec![
        Row::new("CHASSIS", 1),
        Row::new("BOARD", 2),
        Row::new("PSU", 2),
        Row::new("ENGINE", 1),
    ];
    let edges = vec![
        Edge::new("CHASSIS", "BOARD", PartKind::Board),
        Edge::new("CHASSIS", "PSU", PartKind::Psu),
        Edge::new("CHASSIS", "ENGINE", PartKind::Engine),
    ];
    let a = aggregate(&rows, &edges);
    assert!(a.findings.is_empty(), "子件都有父机箱，不是孤儿");
    assert_eq!(a.groups.len(), 1, "四行折成一行");
    assert_eq!(a.groups[0].head, "CHASSIS");
    assert!(a.groups[0].is_bundle());
    assert_eq!(a.groups[0].parts.len(), 3);
    assert!(passes(&a));
}

#[test]
fn orphan_psu_uses_psu_code() {
    // 客户拿着电源却没有机箱——这是交付不了的
    let rows = vec![Row::new("PSU", 1)];
    let edges = vec![Edge::new("CHASSIS", "PSU", PartKind::Psu)];
    let a = aggregate(&rows, &edges);
    assert_eq!(a.findings.len(), 1);
    assert_eq!(a.findings[0].code, "ORPHAN_PSU");
    assert_eq!(a.findings[0].severity, Severity::Block);
    assert!(a.findings[0].detail.contains("CHASSIS"), "要说清它本该配谁");
    assert!(!passes(&a));
}

#[test]
fn orphan_codes_follow_part_kind_not_relation() {
    for (kind, code) in [
        (PartKind::Board, "ORPHAN_BOARD"),
        (PartKind::Engine, "ORPHAN_ENGINE"),
        (PartKind::Module, "ORPHAN_COMPONENT"),
        (PartKind::License, "ORPHAN_COMPONENT"),
        (PartKind::Other, "ORPHAN_COMPONENT"),
    ] {
        let a = aggregate(&[Row::new("PART", 1)], &[Edge::new("BOX", "PART", kind)]);
        assert_eq!(a.findings[0].code, code, "{kind:?} 应出 {code}");
    }
}

#[test]
fn any_candidate_parent_present_is_enough() {
    // 一个子件能配两种机箱，方案里有其中之一就不算孤儿（契约：任一 whole 在即可）
    let rows = vec![Row::new("BOX-B", 1), Row::new("PART", 1)];
    let edges = vec![
        Edge::new("BOX-A", "PART", PartKind::Board),
        Edge::new("BOX-B", "PART", PartKind::Board),
    ];
    let a = aggregate(&rows, &edges);
    assert!(a.findings.is_empty());
    assert_eq!(a.groups.len(), 1, "折进 BOX-B 后只剩一行");
    assert_eq!(a.groups[0].head, "BOX-B");
}

#[test]
fn parent_without_children_is_not_reported_here() {
    // 缺子件是 MISSING_REQUIRED_CHILD 的事；这里不许越权报孤儿
    let rows = vec![Row::new("CHASSIS", 1)];
    let edges = vec![Edge::new("CHASSIS", "BOARD", PartKind::Board)];
    let a = aggregate(&rows, &edges);
    assert!(a.findings.is_empty(), "只配了空机箱，本模块不管");
    assert_eq!(a.groups.len(), 1);
    assert!(!a.groups[0].is_bundle());
}

#[test]
fn plain_finished_device_stays_as_is() {
    let rows = vec![Row::new("SWITCH", 3)];
    let a = aggregate(&rows, &[]);
    assert_eq!(a.groups.len(), 1);
    assert_eq!(a.groups[0].qty, 3, "数量不能丢");
    assert!(a.findings.is_empty());
}

#[test]
fn quantities_survive_folding() {
    let rows = vec![Row::new("CHASSIS", 2), Row::new("BOARD", 4)];
    let edges = vec![Edge::new("CHASSIS", "BOARD", PartKind::Board)];
    let a = aggregate(&rows, &edges);
    assert_eq!(a.groups[0].qty, 2);
    assert_eq!(a.groups[0].parts[0].1, 4, "子件数量单独记，不乘进整机");
}

#[test]
fn empty_solution_is_empty_not_error() {
    let a = aggregate(&[], &[Edge::new("CHASSIS", "BOARD", PartKind::Board)]);
    assert!(a.groups.is_empty() && a.findings.is_empty());
}
