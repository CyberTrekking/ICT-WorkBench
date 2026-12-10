//! D-570 连接模型：建边与三条校验（plans/040 的 A1~A7）。

use ictwb_ingest::link::{build_links, check_links, downlink_ports};
use ictwb_ingest::plan::{PlanRow, PlanSet};
use ictwb_tier::Tier;

fn cand(sku: &str, cls: &str, slots: &[(&str, f64)]) -> ictwb_ingest::plan::Cand {
    let mut supply = ictwb_scoring::Supply::new();
    for (k, v) in slots {
        supply.insert((*k).to_string(), *v);
    }
    ictwb_ingest::plan::Cand {
        sku: sku.into(),
        series: None,
        cls: Some(cls.into()),
        price: 100.0,
        cost: 50.0,
        grade: ictwb_schema::Grade::E1,
        supply,
        facts: Vec::new(),
        assembly: None,
        over: Vec::new(),
        no_engine: false,
    }
}

fn row(label: &str, layer: Option<&str>, qty: u32, cand: ictwb_ingest::plan::Cand) -> PlanRow {
    PlanRow {
        label: label.into(),
        layer: layer.map(String::from),
        qty,
        cand,
        score: 1.0,
        headroom: None,
        note: None,
    }
}

fn set(rows: Vec<PlanRow>) -> PlanSet {
    PlanSet { tier: Tier::Balanced, rows, missing: Vec::new(), orphans: Vec::new() }
}

// A1：单层接入 + OLT + 分光器 → 网关→OLT→分光器→ONU 四级边都建出来
#[test]
fn full_optical_links_are_built_top_down() {
    let s = set(vec![
        row("出口", None, 1, cand("GW", "gateway", &[("copper_ports", 5.0)])),
        row("OLT", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 8.0)])),
        row("分光器", None, 1, cand("SP1", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("ONU", None, 32, cand("ONU1", "onu", &[("copper_ports", 1.0)])),
    ]);
    let links = build_links(&s);
    assert_eq!(links.len(), 3, "网关→OLT、OLT→分光器、分光器→ONU");
    assert_eq!((links[0].from.as_str(), links[0].to.as_str()), ("出口", "OLT"));
    assert_eq!(links[1].port_kind, "PON 分光口");
    assert_eq!(links[2].ports, 32.0);
    assert!(check_links(&s, &links).is_empty(), "口够就不该报警");
}

// A2：汇聚只有 8 口、要接 16 台接入 → 报缺口，且说清差几口
#[test]
fn insufficient_ports_are_reported_with_gap_size() {
    let s = set(vec![
        row("汇聚", Some("汇聚"), 1, cand("AGG", "switch", &[("copper_ports", 8.0)])),
        row("接入", Some("接入"), 16, cand("ACC", "switch", &[("copper_ports", 24.0)])),
    ]);
    let links = build_links(&s);
    assert_eq!(links.len(), 1);
    let msg = check_links(&s, &links).join("\n");
    assert!(msg.contains("上联口不够") && msg.contains("差 8 个"), "实际：{msg}");
}

// A3：同一需求把汇聚换成 24 口 → 通过
#[test]
fn enough_ports_pass_quietly() {
    let s = set(vec![
        row("汇聚", Some("汇聚"), 1, cand("AGG", "switch", &[("copper_ports", 24.0)])),
        row("接入", Some("接入"), 16, cand("ACC", "switch", &[("copper_ports", 24.0)])),
    ]);
    let links = build_links(&s);
    assert_eq!(links.len(), 1);
    assert!(check_links(&s, &links).is_empty());
}

// A4：行序写反不影响建边——层位才是权威（真要「声明上联」，等 `lines[].uplink` 那步）
#[test]
fn reversed_row_order_still_links_by_layer() {
    let s = set(vec![
        row("接入", Some("接入"), 1, cand("ACC", "switch", &[("copper_ports", 24.0)])),
        row("汇聚", Some("汇聚"), 1, cand("AGG", "switch", &[("copper_ports", 24.0)])),
    ]);
    let links = build_links(&s);
    assert_eq!(links.len(), 1);
    assert_eq!((links[0].from.as_str(), links[0].to.as_str()), ("汇聚", "接入"));
    assert!(check_links(&s, &links).is_empty(), "行序反了不是矛盾，是排序问题");
}

// A5：多层单里判不出层位 → 不建连、不猜，明确说不建
#[test]
fn unknown_layers_are_not_guessed() {
    let s = set(vec![
        row("A 层", None, 1, cand("S1", "switch", &[("copper_ports", 24.0)])),
        row("B 层", None, 1, cand("S2", "switch", &[("copper_ports", 24.0)])),
    ]);
    let msg = check_links(&s, &build_links(&s)).join("\n");
    assert!(msg.contains("层序不明"), "实际：{msg}");
    assert!(msg.contains("A 层") && msg.contains("B 层"));
}

// A6：只报缺口不换型号——连接层不改行数与型号
#[test]
fn link_checks_never_mutate_rows() {
    let s = set(vec![
        row("汇聚", Some("汇聚"), 1, cand("AGG", "switch", &[("copper_ports", 2.0)])),
        row("接入", Some("接入"), 8, cand("ACC", "switch", &[("copper_ports", 24.0)])),
    ]);
    let before: Vec<String> = s.rows.iter().map(|r| r.cand.sku.clone()).collect();
    let _ = check_links(&s, &build_links(&s));
    let after: Vec<String> = s.rows.iter().map(|r| r.cand.sku.clone()).collect();
    assert_eq!(before, after);
}

// A7：网关只挂一条链路，不拿口数去误报
#[test]
fn gateway_is_never_a_port_bottleneck() {
    let s = set(vec![
        row("出口", None, 1, cand("GW", "gateway", &[])),
        row("OLT", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 8.0)])),
    ]);
    let msg = check_links(&s, &build_links(&s)).join("\n");
    assert!(!msg.contains("台数") && !msg.contains("参数里没取到"), "实际：{msg}");
}

// 下联口取不到值时给 0，由校验层说「补参数」，不静默当够用
#[test]
fn missing_port_param_is_zero_and_flagged() {
    let r = row("汇聚", Some("汇聚"), 1, cand("AGG", "switch", &[]));
    assert_eq!(downlink_ports(&r), 0.0);
    let s = set(vec![
        r,
        row("接入", Some("接入"), 4, cand("ACC", "switch", &[("copper_ports", 24.0)])),
    ]);
    let msg = check_links(&s, &build_links(&s)).join("\n");
    assert!(msg.contains("没取到下联口数"), "实际：{msg}");
}
