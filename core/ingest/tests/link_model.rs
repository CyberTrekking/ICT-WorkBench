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
        no_engine: false, gateway_model: None, gateway_lock: None,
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
    // 8 口里要留 1 个做上联（与 D-455 同口径）→ 可用 7，要 16，差 9
    let msg = check_links(&s, &links).join("\n");
    assert!(msg.contains("下联口不够") && msg.contains("差 9 个"), "实际：{msg}");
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

// round 215 审查反例①：24 口接 24 台，必须报「差 1 个」（每台留 1 个上联位）
#[test]
fn uplink_reservation_makes_twentyfour_ports_short_by_one() {
    let s = set(vec![
        row("汇聚", Some("汇聚"), 1, cand("AGG", "switch", &[("copper_ports", 24.0)])),
        row("接入", Some("接入"), 24, cand("ACC", "switch", &[("copper_ports", 24.0)])),
    ]);
    let msg = check_links(&s, &build_links(&s)).join("\n");
    assert!(msg.contains("差 1 个"), "24 口接 24 台应差 1 个，实际：{msg}");
}

// round 215 审查反例②：2 台局端时容量按合计算，不能只认第一台
#[test]
fn multi_olt_capacity_is_summed_not_first_only() {
    let s = set(vec![
        row("OLT-A", None, 1, cand("OLT8", "olt", &[("pon_split_ports", 8.0)])),
        row("OLT-B", None, 1, cand("OLT8", "olt", &[("pon_split_ports", 8.0)])),
        row("分光器", None, 10, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
    ]);
    let links = build_links(&s);
    let olt_to_sp = links.iter().find(|l| l.from_cls == "olt").expect("应有 OLT → 分光器");
    assert_eq!(olt_to_sp.capacity, 16.0, "2 台 × 8 口 = 16");
    assert!(olt_to_sp.from.contains("2 台"), "层名要写明是几台合计：{}", olt_to_sp.from);
    assert!(check_links(&s, &links).is_empty(), "16 口接 10 台分光器，不该报不够");
}

// round 215 审查反例③：ONU 与光 AP 两行时，口数记在各自头上、且共用一批口要合计比
#[test]
fn multiple_downstream_rows_share_one_port_budget() {
    let s = set(vec![
        row("分光器", None, 1, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("ONU", None, 20, cand("ONU", "onu", &[("copper_ports", 1.0)])),
        row("光 AP", None, 20, cand("AP", "optical_ap", &[("copper_ports", 1.0)])),
    ]);
    let links = build_links(&s);
    assert_eq!(links.len(), 2, "两行下联各一条边");
    assert_eq!(links[0].ports, 20.0);
    assert_eq!(links[1].ports, 20.0);
    let msg = check_links(&s, &links).join("\n");
    assert!(msg.contains("差 8 个"), "32 口要接 40 台应差 8，实际：{msg}");
    assert_eq!(msg.matches("下联口不够").count(), 1, "同一上联方只报一次");
}

// round 217 审查：分光器在、OLT 不在时不许 panic（原来 `olts[0]` 空切片直接崩）
#[test]
fn splitter_without_olt_does_not_panic() {
    let s = set(vec![
        row("分光器", None, 2, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("ONU", None, 10, cand("ONU", "onu", &[("copper_ports", 1.0)])),
    ]);
    let links = build_links(&s);
    assert_eq!(links.len(), 1, "只建分光器 → ONU 一条边，不建没有上联方的边");
    assert!(check_links(&s, &links).is_empty(), "64 口接 10 台，够");
}

// review 261 其余：分光器明细按层拆行后，连接账必须**逐层**建边，
// 不能把全批台数/口数挂到某一层的名字上（原来会打「分光器（OLT C 这一层） 等 3 台合计（23 个口）」）。
#[test]
fn splitter_rows_per_layer_build_per_layer_edges() {
    let s = set(vec![
        row("出口", None, 1, cand("GW", "gateway", &[("copper_ports", 5.0)])),
        row("OLT C", None, 1, cand("OLT3", "olt", &[("pon_split_ports", 72.0)])),
        row("OLT B", None, 1, cand("OLT2", "olt", &[("pon_split_ports", 24.0)])),
        row("分光器（OLT C 这一层）", None, 14, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("分光器（OLT B 这一层）", None, 8, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("无线覆盖", None, 700, cand("AP", "optical_ap", &[("copper_ports", 4.0)])),
    ]);
    let links = build_links(&s);
    let per_layer: Vec<(&str, &str, f64)> = links
        .iter()
        .filter(|l| l.port_kind == "PON 分光口")
        .map(|l| (l.from.as_str(), l.to.as_str(), l.ports))
        .collect();
    assert_eq!(
        per_layer,
        vec![
            ("OLT C", "分光器（OLT C 这一层）", 14.0),
            ("OLT B", "分光器（OLT B 这一层）", 8.0),
        ],
        "每台 OLT 只连它那一层的分光器，不合并成一条"
    );
    // 分光器 → ONU 仍是聚合一条，但名字要说清是「共多少台」，不许写成某一层。
    let down: Vec<&str> = links.iter().filter(|l| l.port_kind == "分光器下联口").map(|l| l.from.as_str()).collect();
    assert_eq!(down, vec!["分光器（按 OLT 层拆分，共 22 台）"]);
    assert!(check_links(&s, &links).is_empty(), "口够就不该报警：{:?}", check_links(&s, &links));
}

// review 262 必修①：两层都叫「OLT」时，`check_links` 按名字分组会把两台合成一台，
// 再用第一条的容量判，健康单也报缺口。按 from_key（行序）分组后不该再报。
#[test]
fn duplicate_olt_labels_are_not_merged_into_one() {
    let s = set(vec![
        row("OLT", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 72.0)])),
        row("OLT", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 72.0)])),
        row("分光器（OLT 这一层）", None, 12, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("分光器（OLT 这一层）", None, 12, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("无线覆盖", None, 700, cand("AP", "optical_ap", &[("copper_ports", 4.0)])),
    ]);
    let links = build_links(&s);
    let olt_edges: Vec<f64> = links.iter().filter(|l| l.port_kind == "PON 分光口").map(|l| l.ports).collect();
    assert_eq!(olt_edges.len(), 2, "两层同名也要各建一条：{:?}", links);
    assert!(check_links(&s, &links).is_empty(), "每台 72 口带 12 台分光器，不该报缺口：{:?}", check_links(&s, &links));
}

// review 262 必修②：某层没选出 OLT 时，没配对上的分光器只能算到「缺 OLT 的那层」，
// 不许带全批台数挂到有货那台 OLT 头上（原来报「27 个口 … 只有 4 个」）。
#[test]
fn missing_olt_layer_gets_its_own_unpaired_edge() {
    let s = set(vec![
        row("OLT 微", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 72.0)])),
        row("分光器（OLT 微 这一层）", None, 1, cand("SP16", "splitter", &[("splitter_downlink_ports", 16.0)])),
        row("分光器（OLT 大 这一层）", None, 25, cand("SP32", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("无线覆盖", None, 776, cand("AP", "optical_ap", &[("copper_ports", 4.0)])),
    ]);
    let links = build_links(&s);
    let micro: Vec<f64> = links
        .iter()
        .filter(|l| l.from == "OLT 微" && l.port_kind == "PON 分光口")
        .map(|l| l.ports)
        .collect();
    assert_eq!(micro, vec![1.0], "OLT 微 只带它那一层的 1 台，不许被塞 26 台");
    let missing: Vec<(String, f64)> = links
        .iter()
        .filter(|l| l.from == "（缺 OLT 的那层）")
        .map(|l| (l.to.clone(), l.ports))
        .collect();
    assert_eq!(missing, vec![("分光器（OLT 大 这一层）".to_string(), 25.0)], "缺层的 25 台单独结账");
    let warns = check_links(&s, &links);
    assert!(warns.iter().all(|w| !w.contains("OLT 微")), "不许把缺层的账记到微层：{warns:?}");
}

// review 264 必修：聚合节点名不许无条件写「按 OLT 层拆分」。
// 客户手写两行分光器（甲/乙）→ 没按层配上，节点名要说「明细 2 行」，且不许再打「没按层对上」的噪声
//（客户从没要求按层）。
#[test]
fn hand_written_splitter_rows_are_not_called_per_layer() {
    let s = set(vec![
        row("OLT A", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 72.0)])),
        row("OLT B", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 72.0)])),
        row("分光器 甲", None, 3, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("分光器 乙", None, 20, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("无线覆盖", None, 700, cand("AP", "optical_ap", &[("copper_ports", 4.0)])),
    ]);
    let links = build_links(&s);
    let names: Vec<&str> = links.iter().filter(|l| l.port_kind == "分光器下联口").map(|l| l.from.as_str()).collect();
    assert_eq!(names, vec!["分光器（明细 2 行，共 23 台）"], "手写多行不许叫「按 OLT 层拆分」");
    let warns = check_links(&s, &links);
    assert!(
        warns.iter().all(|w| !w.contains("没按层对上")),
        "客户手写多行不是「拆坏了」，不许打这句：{warns:?}"
    );
}

// review 264 建议③：label 只改坏一行时，不许出现「一半配上一半配不上还报缺机」的中间态。
// 允许两种结果：整批进 olt#all，或者该行单独进 olt#missing——但另一个层必须老实认自己那行。
#[test]
fn one_mangled_label_does_not_produce_half_paired_state() {
    let s = set(vec![
        row("OLT A", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 72.0)])),
        row("OLT B", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 72.0)])),
        // A 那行名字被改坏一个字
        row("分光器（OLT A 这层）", None, 3, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("分光器（OLT B 这一层）", None, 20, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("无线覆盖", None, 700, cand("AP", "optical_ap", &[("copper_ports", 4.0)])),
    ]);
    let links = build_links(&s);
    let a_edges: Vec<&str> = links.iter().filter(|l| l.from == "OLT A").map(|l| l.to.as_str()).collect();
    let b_edges: Vec<&str> = links.iter().filter(|l| l.from == "OLT B").map(|l| l.to.as_str()).collect();
    // 不许出现「A 认了 B 那行」这种错配
    assert!(!a_edges.contains(&"分光器（OLT B 这一层）"), "A 不许认 B 的行");
    assert_eq!(b_edges, vec!["分光器（OLT B 这一层）"], "B 要老实认自己那行");
    let missing: Vec<&str> = links
        .iter()
        .filter(|l| l.from == "（缺 OLT 的那层）")
        .map(|l| l.to.as_str())
        .collect();
    assert_eq!(missing, vec!["分光器（OLT A 这层）"], "改坏那行只能单独进缺层边");
}
