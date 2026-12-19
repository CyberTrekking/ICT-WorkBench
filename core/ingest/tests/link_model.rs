//! D-570 连接模型：建边与三条校验（plans/040 的 A1~A7）。

use ictwb_ingest::link::{
    build_links, check_gateway_uplinks, check_gateway_uplinks_with, check_links,
    check_uplink_speed, downlink_ports, visible_links,
};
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
        sub_to: None,
        auto_added: false,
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

// A5（round 535 按用户口径改写）：判不出层位**不再串成「接入接接入」**，
// 默认按接入层处理、挂到最上面那台交换机，并且把这条假设说出来。
// 旧断言要求出「层序不明」——那是「不建连、留给人工」时代的口径，已被用户 2026-12-14 的
// 「按角色分层，未知层挂最上层交换机」取代（案例1 原来把弱电/广播串在 8 口接入机下面）。
#[test]
fn unknown_layers_hang_under_the_top_switch() {
    let s = set(vec![
        row("A 层", None, 1, cand("S1", "switch", &[("copper_ports", 24.0)])),
        row("B 层", None, 1, cand("S2", "switch", &[("copper_ports", 24.0)])),
    ]);
    let links = build_links(&s);
    // round 549（T28 P2-547-2）：两台都判不出层位时，谁当最上面那台按**下联口多少**定；
    // 口一样多再按标签字节序。这一版两台都是 24 口（净下联 23），于是标签大的「B 层」当父。
    // 原来取「行序第一台」：同一份单把 9 口那行挪到最前，整单从不可交付变成正常出价
    // （T28 实测 14271/15814/20034 ↔ 拦）——可交付性不能由电子表格的行序决定。
    assert!(
        links.iter().any(|l| l.from == "B 层" && l.to == "A 层"),
        "判不出层位的两台要挂成「上面那台 → 下面那台」，不许各挂网关：{links:?}"
    );
    let msg = check_links(&s, &links).join("\n");
    assert!(!msg.contains("层序不明"), "不许再说层序不明：{msg}");
    assert!(
        msg.contains("没写层位") && msg.contains("A 层") && msg.contains("B 层"),
        "这条假设要出声、并点名到层：{msg}"
    );
}

// round 549（T28 P2-547-2）：没写层位的行，可交付性也不许随行序翻转。
// T28 实测的原始形状：三行都叫「交换机」，9 口那行排第一时整单判不可交付，
// 挪到最后就正常出价（14271/15814/20034）。现在按**净下联口**选父，两种行序结果一致。
#[test]
fn rows_without_layers_pick_the_same_parent_whatever_the_row_order() {
    let build = |nine_first: bool| {
        let mut rows = vec![
            row("交换机 A", None, 1, cand("S9", "switch", &[("copper_ports", 9.0)])),
            row("交换机 B", None, 2, cand("S24", "switch", &[("copper_ports", 24.0)])),
            row("交换机 C", None, 8, cand("S24", "switch", &[("copper_ports", 24.0)])),
        ];
        if !nine_first {
            rows.rotate_left(1);
        }
        let s = set(rows);
        let links = build_links(&s);
        let msg = check_links(&s, &links).join("\n");
        let mut sig: Vec<String> = links
            .iter()
            .filter(|l| cls_of_label(&l.from) == "sw")
            .map(|l| format!("{}->{}", l.from, l.to))
            .collect();
        sig.sort();
        (sig, msg)
    };
    // 只比「交换机 → 交换机」那些边：网关边随行序本来就不一样，不在这条判据的射程内
    fn cls_of_label(_s: &str) -> &'static str {
        "sw"
    }
    let (a, msg_a) = build(true);
    let (b, _) = build(false);
    assert_eq!(a, b, "行序换了，父子边必须一样：{a:?} vs {b:?}");
    // 8 台 24 口（净下联 184）足够装下另两台 + 自身级联，不该再判不可交付
    assert!(!msg_a.contains("不可交付"), "口最多那台当父就不该判死：{msg_a}");
    assert!(
        a.iter().any(|e| e.starts_with("交换机 C->")),
        "24 口 ×8 那台下联最多，要当父：{a:?}"
    );
}

// ── round 537 / 547：两台核心并列时，得说清挂的是哪台、还有另一台 ─────────────
//
// round 547（T28 P2-541-1 / P2-541-2）：
//   · 原来并列取「行序第一台」（`tops[0]`）报文案、父边却按 `top_idx`（另一个口径）建，
//     于是文案点「办公网」、表里父是「智能网」——两句话互相打架。
//   · 把两台同型号核心对调两行，父子边全变，金额却一分不动；15 台下联压到 8 电口机器上，
//     三档直接不可交付（T28 实测 e: 40d335 → d7f927）。
// 现在：排序是全序（rank desc, 标签字节序 asc），每层位取该层里标签最大的那台当父；
// 文案从**真实父边**里取（`parents_of`），不再自己另算一遍。
#[test]
fn parallel_cores_are_named_when_a_layer_has_no_declared_level() {
    let build = |office_first: bool| {
        let mut rows = vec![
            row("办公网核心交换机", Some("核心"), 1, cand("C1", "switch", &[("copper_ports", 24.0)])),
            row("智能网核心交换机", Some("核心"), 1, cand("C2", "switch", &[("copper_ports", 24.0)])),
            row("广播交换机", None, 1, cand("A1", "switch", &[("copper_ports", 24.0)])),
        ];
        if !office_first {
            rows.swap(0, 1);
        }
        let s = set(rows);
        let links = build_links(&s);
        let msg = check_links(&s, &links).join("\n");
        (links, msg)
    };
    let (links, msg) = build(true);
    assert!(
        msg.contains("2 台并列在最上层") && msg.contains("「办公网核心交换机」") && msg.contains("「智能网核心交换机」"),
        "并列的两台核心都要点名：{msg}"
    );
    assert!(
        msg.contains("挂的是「智能网核心交换机」"),
        "文案要说的是真实父边那台（排序取标签最大），不能另算一遍：{msg}"
    );
    assert!(
        links.iter().any(|l| l.from == "智能网核心交换机" && l.to == "广播交换机"),
        "没写层位的层要挂在同一台父上，和文案一致：{links:?}"
    );
    // 对调行序，父子边一个字都不许变（P2-541-1 的验收判据）
    let (links2, msg2) = build(false);
    let sig = |ls: &Vec<ictwb_ingest::link::Link>| {
        let mut v: Vec<String> = ls.iter().map(|l| format!("{}->{}", l.from, l.to)).collect();
        v.sort();
        v.join("|")
    };
    assert_eq!(sig(&links), sig(&links2), "对调两行后父子边必须一模一样");
    // 文案里的「并列名单」按行序列举（客户看到的顺序），但「挂的是哪台」必须一致
    assert!(
        msg2.contains("挂的是「智能网核心交换机」"),
        "对调两行后仍要说是同一台父：{msg2}"
    );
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
    // 同名层现在会陈述一句「按台数对大口」，但**不许**报口不够（review 262 必修①）
    let warns = check_links(&s, &links);
    assert!(
        warns.iter().all(|w| !w.contains("下联口不够")),
        "每台 72 口带 12 台分光器，不该报缺口：{warns:?}"
    );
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

// review 265 必修：label 只改坏一行时，**不许**说「这层缺 OLT」——OLT A 明明选出来了。
// 正确行为：按括号里的层名认回 OLT A，只提示「改行名」。
#[test]
fn mangled_label_is_recognised_not_reported_as_missing_olt() {
    let s = set(vec![
        row("OLT A", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 72.0)])),
        row("OLT B", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 72.0)])),
        // A 那行名字被改坏一个字（「这一层」→「这层」）
        row("分光器（OLT A 这层）", None, 3, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("分光器（OLT B 这一层）", None, 20, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("无线覆盖", None, 700, cand("AP", "optical_ap", &[("copper_ports", 4.0)])),
    ]);
    let links = build_links(&s);
    let a_edges: Vec<&str> = links.iter().filter(|l| l.from == "OLT A").map(|l| l.to.as_str()).collect();
    assert_eq!(a_edges, vec!["分光器（OLT A 这层）"], "A 要认回自己那行（不许错配到 B）");
    let b_edges: Vec<&str> = links.iter().filter(|l| l.from == "OLT B").map(|l| l.to.as_str()).collect();
    assert_eq!(b_edges, vec!["分光器（OLT B 这一层）"], "B 要老实认自己那行");
    let missing: Vec<&str> = links
        .iter()
        .filter(|l| l.from == "（缺 OLT 的那层）")
        .map(|l| l.to.as_str())
        .collect();
    assert!(missing.is_empty(), "A 选出来了，不该有缺层边：{missing:?}");
    let warns = check_links(&s, &links);
    assert!(
        warns.iter().any(|w| w.contains("不是标准写法") && w.contains("不用补 OLT")),
        "要说「改行名即可」：{warns:?}"
    );
    assert!(
        warns.iter().all(|w| !w.contains("没有上游 OLT")),
        "不许说这层缺 OLT（会让人多买一台）：{warns:?}"
    );
}

// 同一层分光器写成两行（名字都写坏、或干脆写两遍）：并到那台 OLT 上结账，
// 不许把第二行说成「这层缺 OLT」——OLT 就在明细里。
#[test]
fn same_layer_splitter_rows_are_merged_not_called_missing() {
    let s = set(vec![
        row("OLT A", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 4.0)])),
        row("分光器（OLT A 这层）", None, 3, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("分光器（OLT A 这层）", None, 5, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("无线覆盖", None, 700, cand("AP", "optical_ap", &[("copper_ports", 4.0)])),
    ]);
    let links = build_links(&s);
    assert!(
        links.iter().all(|l| l.from != "（缺 OLT 的那层）"),
        "OLT A 选出来了，两行都是它的：{links:?}"
    );
    let warns = check_links(&s, &links);
    assert!(
        warns.iter().all(|w| !w.contains("没有上游 OLT")),
        "不许说缺 OLT：{warns:?}"
    );
    // 3+5=8 台超过 A 的 4 个分光口，要按「口不够」报，而不是凭空说缺机器
    assert!(
        warns.iter().any(|w| w.contains("不够") && w.contains("8")),
        "要按合并后的 8 个口结账：{warns:?}"
    );
}

// review 266：手写层名不止「这一层 / 这层」两种。`分光器（OLT A）` 是最自然的一种，
// 必须认回已选的 OLT A，不许叫人再补一台 OLT。
#[test]
fn common_handwritten_layer_forms_are_recognised() {
    for form in ["分光器（OLT A）", "分光器（OLT A 层）", "分光器-OLT A"] {
        let s = set(vec![
            row("OLT A", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 72.0)])),
            row("OLT C", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 72.0)])),
            row(form, None, 3, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
            row("分光器（OLT C 这一层）", None, 20, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
            row("无线覆盖", None, 700, cand("AP", "optical_ap", &[("copper_ports", 4.0)])),
        ]);
        let links = build_links(&s);
        let a_edges: Vec<&str> = links.iter().filter(|l| l.from == "OLT A").map(|l| l.to.as_str()).collect();
        assert_eq!(a_edges, vec![form], "「{form}」要认回 OLT A");
        let warns = check_links(&s, &links);
        assert!(
            warns.iter().all(|w| !w.contains("没有上游 OLT")),
            "「{form}」不许说缺 OLT：{warns:?}"
        );
    }
}

// review 266 必修②：两层同名时名字分不清归哪台，不许猜——猜错会把一层的口数记到另一台，
// 给健康单造出假缺口。这里 4 口那台 3 台分光器够、24 口那台 20 台也够。
#[test]
fn same_name_olts_do_not_guess_which_row_belongs_where() {
    let s = set(vec![
        row("OLT", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 4.0)])),
        row("OLT", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 24.0)])),
        row("分光器（OLT 这一层）", None, 20, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("分光器（OLT 这层）", None, 3, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("无线覆盖", None, 700, cand("AP", "optical_ap", &[("copper_ports", 4.0)])),
    ]);
    let links = build_links(&s);
    let warns = check_links(&s, &links);
    assert!(
        warns.iter().all(|w| !w.contains("下联口不够")),
        "健康单不许报假缺口（20 台要落在 24 口那台）：{warns:?}"
    );
    assert!(
        warns.iter().any(|w| w.contains("分不清这行归哪台")),
        "同名的写坏行要单说「分不清」：{warns:?}"
    );
}

// review 267 必修③：3 台同名 OLT 只有 2 行分光器时，不许有机器既没边又没提示
// （原来 `zip` 把第 3 台静默丢掉，单子照样出价，客户以为每台都配了分光器）。
#[test]
fn more_same_name_olts_than_splitter_rows_must_speak_up() {
    let s = set(vec![
        row("OLT", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 4.0)])),
        row("OLT", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 16.0)])),
        row("OLT", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 24.0)])),
        row("分光器（OLT 这一层）", None, 20, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("分光器（OLT 这一层）", None, 3, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("无线覆盖", None, 700, cand("AP", "optical_ap", &[("copper_ports", 4.0)])),
    ]);
    let links = build_links(&s);
    assert!(
        links.iter().filter(|l| l.silent).count() == 1,
        "第 3 台要留下痕迹（占位边），不能凭空消失"
    );
    let warns = check_links(&s, &links);
    assert!(
        warns.iter().any(|w| w.contains("3 台都叫") && w.contains("没分到")),
        "要明说有几台没分到：{warns:?}"
    );
    assert!(
        warns.iter().all(|w| !w.contains("下联口不够")),
        "不是口不够，是没配：{warns:?}"
    );
}

// review 268 必修：一台 `qty=2` 的 OLT 行只建一条边，用「台数 − 边数」推就会虚报
// 「有 1 台没分到」，客户会去改一张本来对的单。没分到的数只认占位边反推。
#[test]
fn olt_row_with_qty_two_does_not_fake_a_missing_machine() {
    let s = set(vec![
        row("OLT", None, 2, cand("OLT1", "olt", &[("pon_split_ports", 72.0)])),
        row("分光器（OLT 这一层）", None, 23, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("无线覆盖", None, 700, cand("AP", "optical_ap", &[("copper_ports", 4.0)])),
    ]);
    let warns = check_links(&s, &build_links(&s));
    assert!(
        warns.iter().all(|w| !w.contains("没分到")),
        "qty=2 的行配上了一条边就该认它有两台，不许说「有 1 台没分到」：{warns:?}"
    );
}

// review 268 建议①：占位边只用来出声，不许出现在「连接」清单 / 将来的导出里。
#[test]
fn silent_placeholder_edges_never_reach_the_visible_list() {
    let s = set(vec![
        row("OLT", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 4.0)])),
        row("OLT", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 24.0)])),
        row("OLT", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 16.0)])),
        row("分光器（OLT 这一层）", None, 3, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("无线覆盖", None, 700, cand("AP", "optical_ap", &[("copper_ports", 4.0)])),
    ]);
    let links = build_links(&s);
    assert!(links.iter().any(|l| l.silent), "这一单确实有占位边");
    assert!(
        visible_links(&links).iter().all(|l| !l.silent && l.to != "（没有分到分光器）"),
        "可见清单里不许出现占位边"
    );
}

// review 269 必修：有「分不清归哪台」的行时，不许再断言「有 K 台没分到」——
// 那几行可能就是给这一台的，两句话同屏互相拆台。
#[test]
fn ambiguous_rows_suppress_the_missing_machine_claim() {
    let s = set(vec![
        row("OLT", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 4.0)])),
        row("OLT", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 24.0)])),
        row("分光器（OLT 这一层）", None, 20, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("分光器（OLT 这层）", None, 3, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("无线覆盖", None, 700, cand("AP", "optical_ap", &[("copper_ports", 4.0)])),
    ]);
    let warns = check_links(&s, &build_links(&s));
    assert!(
        warns.iter().all(|w| !w.contains("没分到")),
        "有分不清的行时不许断言缺台：{warns:?}"
    );
    assert!(
        warns.iter().any(|w| w.contains("分不清这行归哪台")),
        "分不清那句要留着：{warns:?}"
    );
}

// review 269 建议②：一行写 N 台、只配一条分光器记录时，要说「这 N 台共用这批」。
#[test]
fn row_with_several_machines_sharing_one_splitter_row_says_so() {
    let s = set(vec![
        row("OLT", None, 2, cand("OLT1", "olt", &[("pon_split_ports", 72.0)])),
        row("分光器（OLT 这一层）", None, 23, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("无线覆盖", None, 700, cand("AP", "optical_ap", &[("copper_ports", 4.0)])),
    ]);
    let warns = check_links(&s, &build_links(&s));
    assert!(
        warns
            .iter()
            .any(|w| w.contains("这一行写的是 2 台") && w.contains("这 2 台共用这 1 行分光器")),
        "要说清两台共用：{warns:?}"
    );
    assert!(
        warns.iter().all(|w| !w.contains("没分到")),
        "共用不等于缺台：{warns:?}"
    );
}

// review 270 建议①：两行同名（qty 2 + 1）、分光器按层拆成两行时，
// `qty=2` 那行也在共用 20 台——原来只在「该名字只有一行」时说，这里一个字没有。
#[test]
fn two_rows_with_one_qty_two_still_say_who_shares() {
    let s = set(vec![
        row("OLT", None, 2, cand("OLT1", "olt", &[("pon_split_ports", 72.0)])),
        row("OLT", None, 1, cand("OLT2", "olt", &[("pon_split_ports", 4.0)])),
        row("分光器（OLT 这一层）", None, 20, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("分光器（OLT 这一层）", None, 3, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("无线覆盖", None, 700, cand("AP", "optical_ap", &[("copper_ports", 4.0)])),
    ]);
    let warns = check_links(&s, &build_links(&s));
    assert!(
        warns
            .iter()
            .any(|w| w.contains("这一行写的是 2 台") && w.contains("这 2 台共用这 1 行分光器")),
        "两行同名时 qty=2 那行也要说共用：{warns:?}"
    );
    assert!(
        warns.iter().any(|w| w.contains("给层名加序号") && w.contains("后分行写")),
        "同名多行时该引导加序号，而不是「请分行写」：{warns:?}"
    );
}

// review 270 建议②：`silent` 与 `machines` 一一对应。只有占位边带台数、只有占位边不出现在可见清单。
#[test]
fn placeholder_flag_and_machine_count_stay_in_lockstep() {
    let s = set(vec![
        row("OLT", None, 1, cand("OLT1", "olt", &[("pon_split_ports", 72.0)])),
        row("OLT", None, 1, cand("OLT2", "olt", &[("pon_split_ports", 24.0)])),
        row("OLT", None, 1, cand("OLT3", "olt", &[("pon_split_ports", 4.0)])),
        row("分光器（OLT 这一层）", None, 3, cand("SP", "splitter", &[("splitter_downlink_ports", 32.0)])),
        row("无线覆盖", None, 700, cand("AP", "optical_ap", &[("copper_ports", 4.0)])),
    ]);
    let links = build_links(&s);
    for l in &links {
        assert_eq!(l.silent, l.machines > 0, "两个字段必须同进同出：{:?}", l.from_key);
    }
    assert_eq!(visible_links(&links).iter().filter(|l| l.machines > 0).count(), 0);
}

// 挂账「N 层共用一台网关」：`capacity` 已是净下联口（网关扣了 1 个上行）。
// 临界构型：5 口网关 = 4 个净下联口，4 层正好够；5 层差 1 个才报。
fn gw_set(gw_ports: f64, layers: &[(&str, u32)]) -> PlanSet {
    let mut rows = vec![row("出口", None, 1, cand("GW", "gateway", &[("copper_ports", gw_ports)]))];
    for (label, qty) in layers {
        rows.push(row(label, None, *qty, cand("OLT1", "olt", &[("pon_split_ports", 8.0)])));
    }
    rows.push(row("分光器", None, 1, cand("SP1", "splitter", &[("splitter_downlink_ports", 32.0)])));
    rows.push(row("无线覆盖", None, 16, cand("AP", "optical_ap", &[("copper_ports", 4.0)])));
    set(rows)
}

#[test]
fn gateway_ports_exactly_fit_is_not_reported() {
    let s = gw_set(5.0, &[("OLT A", 1), ("OLT B", 1), ("OLT C", 1), ("OLT D", 1)]);
    let warns = check_gateway_uplinks(&build_links(&s));
    assert!(warns.is_empty(), "4 层 = 4 个净下联口，正好够，不该报警：{warns:?}");
}

#[test]
fn gateway_ports_short_by_one_is_reported_with_count() {
    let s = gw_set(
        5.0,
        &[("OLT A", 1), ("OLT B", 1), ("OLT C", 1), ("OLT D", 1), ("OLT E", 1)],
    );
    let warns = check_gateway_uplinks(&build_links(&s));
    assert_eq!(warns.len(), 1, "只报一次：{warns:?}");
    assert!(warns[0].contains("差 1 个"), "要说差几个：{warns:?}");
    assert!(warns[0].contains("5 条上联（共 5 台设备）"), "条数与台数都要说：{warns:?}");
}

#[test]
fn gateway_counts_machines_not_rows() {
    // 一行 qty=3 = 3 台机器，占 3 个口，不是 1 个。
    let s = gw_set(5.0, &[("OLT A", 3), ("OLT B", 1), ("OLT C", 1)]);
    let warns = check_gateway_uplinks(&build_links(&s));
    assert_eq!(warns.len(), 1, "3 + 1 + 1 = 5 > 4 个净口：{warns:?}");
    assert!(warns[0].contains("3 条上联（共 5 台设备）"), "按台数算：{warns:?}");
}

// round 275：以太网单（没有 OLT）以前网关一条边都不建，网关净下联口从没参与过校验；
// 同层的多行（10 台汇聚平铺）还被串成 10 级链。现在按层位挂上层，挂不上挂网关。
#[test]
fn ethernet_only_network_connects_gateway_to_the_top_switch_layer() {
    let s = set(vec![
        row("出口", None, 1, cand("GW", "gateway", &[("copper_ports", 5.0)])),
        row("汇聚", Some("aggregation"), 10, cand("AGG", "switch", &[("copper_ports", 24.0)])),
        row("接入", Some("access"), 20, cand("ACC", "switch", &[("copper_ports", 24.0)])),
    ]);
    let links = build_links(&s);
    assert!(
        links.iter().any(|l| l.from == "出口" && l.to == "汇聚" && l.ports == 10.0),
        "网关到最上层交换机的边必须建出来：{:?}",
        links.iter().map(|l| (&l.from, &l.to)).collect::<Vec<_>>()
    );
    assert!(links.iter().any(|l| l.from == "汇聚" && l.to == "接入"));
    assert!(
        !links.iter().any(|l| l.from == "出口" && l.to == "接入"),
        "接入层要挂汇聚，不该越过汇聚直挂网关"
    );
    // 5 口网关接 10 台汇聚：4 个净下联口不够，必须出声
    let msgs = check_gateway_uplinks(&links);
    assert_eq!(msgs.len(), 1);
    assert!(msgs[0].contains("差 6 个"), "{}", msgs[0]);
}

#[test]
fn same_layer_rows_are_not_chained_into_a_ladder() {
    let mut rows = vec![row("出口", None, 1, cand("GW", "gateway", &[("copper_ports", 24.0)]))];
    for i in 1..=10 {
        rows.push(row(&format!("汇聚{i}"), Some("aggregation"), 1, cand("AGG", "switch", &[("copper_ports", 24.0)])));
    }
    let s = set(rows);
    let links = build_links(&s);
    assert_eq!(links.len(), 10, "10 台同层汇聚各挂一条网关边，不互相串");
    assert!(
        links.iter().all(|l| l.from_cls == "gateway"),
        "同层互不串接：{:?}",
        links.iter().map(|l| (&l.from, &l.to)).collect::<Vec<_>>()
    );
    assert!(check_gateway_uplinks(&links).is_empty(), "20 个净下联口接 10 台，够");
}

// round 279（review 275 必修①）：给判不出层位的行建了「各挂网关」的边之后，
// 原来的「层序不明，这几层没建连」必须跟着改口，否则同一屏「连上了」和「没连上」并存。
#[test]
fn unknown_layer_rows_tell_the_assumption_instead_of_claiming_no_link() {
    let s = set(vec![
        row("出口", None, 1, cand("GW", "gateway", &[("copper_ports", 5.0)])),
        row("楼层交换机1", None, 1, cand("SW", "switch", &[("copper_ports", 24.0)])),
        row("机房交换机1", None, 1, cand("SW", "switch", &[("copper_ports", 24.0)])),
    ]);
    let links = build_links(&s);
    assert_eq!(links.len(), 2, "两行都按「各自直连网关」建边");
    let msgs = check_links(&s, &links).join("\n");
    // round 528（D-665）：话术从「已按各自直连网关算」改成**按实际建出来的边说**——
    // 这两行确实各接在出口下，所以点名到「接在「出口」下」；关键是既要说出接在哪，
    // 又要说清这不是客户声明的分层（上表是假设，不是事实）。
    assert!(msgs.contains("接在「出口」下"), "要说出实际接在谁下面：{msgs}");
    assert!(msgs.contains("不是客户声明的分层"), "要标明这是假设：{msgs}");
    assert!(!msgs.contains("没建连"), "建了边就不许说没建连：{msgs}");
    assert!(!msgs.contains("层序不明"), "同上：{msgs}");
}

// round 279（review 275 必修②）：客户写两台网关时，连接账只按第一台建边，
// 这时不能拿第一台的口数去判「差几个」——18 个净口被报成「差 3 个」是假缺口。
#[test]
fn two_gateway_rows_do_not_produce_a_shortfall_claim() {
    let s = set(vec![
        row("出口主", None, 1, cand("GW", "gateway", &[("copper_ports", 10.0)])),
        row("出口备", None, 1, cand("GW", "gateway", &[("copper_ports", 10.0)])),
        row("汇聚1", Some("aggregation"), 1, cand("SW", "switch", &[("copper_ports", 24.0)])),
        row("汇聚2", Some("aggregation"), 1, cand("SW", "switch", &[("copper_ports", 24.0)])),
    ]);
    let links = build_links(&s);
    // 引擎层面照旧只按第一台建边（拓扑口径未定），但缺口话术不能凭它就下结论
    let msgs = check_gateway_uplinks(&links).join("\n");
    assert!(msgs.is_empty(), "两条上联对 9 个净口，本来就不缺：{msgs}");
}


// review 282 P3：无线控制器挂在网关下面要占一个口，不进账就等于白插。
#[test]
fn wireless_controller_takes_an_uplink_port_from_the_gateway() {
    let s = set(vec![
        row("出口", None, 1, cand("GW", "gateway", &[("copper_ports", 4.0)])),
        row("无线控制器", None, 1, cand("AC", "ac", &[("mesh_managed_devices", 1200.0)])),
    ]);
    let links = build_links(&s);
    let ac_edge = links.iter().find(|l| l.to == "无线控制器").expect("AC 必须有一条上联边");
    assert_eq!(ac_edge.from, "出口");
    assert_eq!(ac_edge.ports, 1.0);
}

// review 286 P3（round 290）：连库里最宽的网关都插不下时，不能再说「换台口多的」——
// 客户照着换会发现换哪台都差 1，等于给了一条不存在的出路。
#[test]
fn ceiling_shortfall_says_even_the_widest_gateway_is_short() {
    let s = set(
        std::iter::once(row("出口", None, 1, cand("GW4", "gateway", &[("copper_ports", 5.0)])))
            .chain((1..=10).map(|i| {
                row(
                    &format!("汇聚{i}"),
                    Some("aggregation"),
                    1,
                    cand("AGG", "switch", &[("copper_ports", 24.0)]),
                )
            }))
            .collect(),
    );
    let links = build_links(&s);
    let msgs = check_gateway_uplinks_with(&links, Some(9.0), 1).join("\n");
    assert!(msgs.contains("差 6 个"), "对这台机的缺口照实说：{msgs}");
    assert!(msgs.contains("本单能选的网关里最宽也只有 9"), "要报天花板，且主语限定在「本单能选的」：{msgs}");
    assert!(!msgs.contains("库里最宽的网关"), "库里还有没定品类的更宽机器，不能说库里到顶：{msgs}");
    assert!(msgs.contains("换网关也差 1 个"), "要说清换网关无解：{msgs}");
    assert!(!msgs.contains("换那台就够"), "不许给不存在的出路：{msgs}");

    // 库里确实有更宽的机子时，才给「换那台就够」
    let msgs = check_gateway_uplinks_with(&links, Some(24.0), 1).join("\n");
    assert!(msgs.contains("本单能选的网关里还有净下联 24 个口的，换那台就够"), "{msgs}");
}

// review 289 建议①（round 292）：AC 那条边的键要跟交换机边一样用**行序**。
// 两行都叫「接入交换机」时，旧写法 `sw#接入交换机` 看不出挂的是哪一台，
// 也让它和交换机的 `sw#0/1` 分成两组，口数各算各的。
#[test]
fn controller_edge_uses_row_order_key_not_the_label() {
    let s = set(vec![
        row("接入交换机", Some("aggregation"), 1, cand("SW1", "switch", &[("copper_ports", 24.0)])),
        row("接入交换机", Some("aggregation"), 1, cand("SW2", "switch", &[("copper_ports", 8.0)])),
        row("无线控制器", None, 1, cand("AC", "ac", &[("mesh_managed_devices", 1200.0)])),
    ]);
    let links = build_links(&s);
    let ac_edge = links.iter().find(|l| l.to == "无线控制器").expect("AC 要有上联边");
    assert!(
        ac_edge.from_key.starts_with("sw#0") || ac_edge.from_key.starts_with("sw#1"),
        "AC 边必须用行序键，不能带标签：{}",
        ac_edge.from_key
    );
    assert_eq!(ac_edge.from_key, "sw#0", "应挂口最多的那台（第 0 行 24 口）");
    assert!(!ac_edge.from_key.contains("接入交换机"), "键里不许出现标签：{}", ac_edge.from_key);
}

// review 289 建议②（round 292）：AC 挂在交换机下面要占 1 个口，交换机侧也得进账。
// 2 电口交换机（净下联 1）+ 1 台下层 + AC = 2 个口 → 必须报「差 1」。
#[test]
fn controller_port_is_counted_against_the_switch_it_hangs_off() {
    let s = set(vec![
        row("接入", Some("aggregation"), 1, cand("SW1", "switch", &[("copper_ports", 2.0)])),
        row("楼层", Some("access"), 1, cand("SW2", "switch", &[("copper_ports", 1.0)])),
        row("无线控制器", None, 1, cand("AC", "ac", &[("mesh_managed_devices", 1200.0)])),
    ]);
    let links = build_links(&s);
    let msgs = check_links(&s, &links).join("\n");
    assert!(msgs.contains("下联口不够"), "AC 那 1 个口必须进账：{msgs}");
    assert!(msgs.contains("差 1 个"), "净下联 1 + 楼层 1 + AC 1 = 2，差 1：{msgs}");
}

// review 294 P1（round 295）：控制器只吃它挂的那一层的口。
// 单层恰好塞满：104 口 + 104 台 AP + 1 台控制器 → 两个分母都要 105，该拦。
#[test]
fn port_needs_single_layer_counts_the_controller() {
    let (widest, access) = ictwb_ingest::link::port_needs(104, 1, true);
    assert_eq!((widest, access), (105, 104));
    assert!(104.0 + 1e-9 < f64::from(widest), "104 口的单层机装不下 105 台");
}

// 两层、控制器挂核心：核心要 116，接入只要 115（115 台 AP 正好塞满）。
// 按「终端 + 控制器」一个数去比接入合计，就会把这张单误判成差 1。
#[test]
fn port_needs_multi_layer_does_not_charge_the_controller_to_access() {
    let (widest, access) = ictwb_ingest::link::port_needs(115, 1, true);
    assert_eq!((widest, access), (116, 115));
    assert!(115.0 + 1e-9 >= f64::from(access), "接入层 115 口装 115 台 AP，够");
}

// 反过来：控制器挂在接入层，那接入合计就得算上它。
#[test]
fn port_needs_charges_the_controller_to_access_when_it_hangs_there() {
    let (widest, access) = ictwb_ingest::link::port_needs(115, 1, false);
    assert_eq!((widest, access), (116, 116));
}

// round 321：D-455 只判「有没有共同可用的口」，判不了**速率**。
// 4 台汇聚、每台 4 个万兆口 + 24 个千兆电口，下挂 24 台接入 → 每台要下联 6 台，
// 通道够（28 口），但其中 2 条只能是千兆。不说的结果就是客户以为六条全万兆。
#[test]
fn uplink_speed_downgrade_is_reported() {
    let s = set(vec![
        row(
            "汇聚",
            Some("汇聚"),
            4,
            cand("AGG", "switch", &[("copper_ports", 24.0), ("fiber_10g_ports", 4.0)]),
        ),
        row("接入", Some("接入"), 24, cand("ACC", "switch", &[("copper_ports", 24.0)])),
    ]);
    let links = build_links(&s);
    assert!(check_links(&s, &links).is_empty(), "口数是够的，缺口账不该报");
    let msg = check_uplink_speed(&s, &links).join("\n");
    assert!(msg.contains("4 个万兆口") && msg.contains("至少 2 条"), "实际：{msg}");

    // 每台 8 个万兆口 → 6 条全万兆，不该出声
    let s2 = set(vec![
        row(
            "汇聚",
            Some("汇聚"),
            4,
            cand("AGG", "switch", &[("copper_ports", 24.0), ("fiber_10g_ports", 8.0)]),
        ),
        row("接入", Some("接入"), 24, cand("ACC", "switch", &[("copper_ports", 24.0)])),
    ]);
    let links2 = build_links(&s2);
    assert!(check_uplink_speed(&s2, &links2).is_empty());
}

// round 540（收 T28 P2-535-1）：上联校验必须按连接表的父边判，不能按 `set.rows` 的相邻行。
// 反例台账：`弱电交换机` 放最前面时经济档被判 UPLINK_NONE，可连接表里没有那条边。
#[test]
fn uplink_check_follows_links_not_adjacent_rows() {
    use ictwb_ingest::link::uplink_findings;
    // 行序故意与拓扑相反：接入写在核心前面。
    let s = set(vec![
        row("接入A", Some("接入"), 2, cand("ACC", "switch", &[("copper_ports", 24.0)])),
        row("核心B", Some("核心"), 1, cand("CORE", "switch", &[("copper_ports", 24.0)])),
    ]);
    let links = build_links(&s);
    assert_eq!((links[0].from.as_str(), links[0].to.as_str()), ("核心B", "接入A"));
    // 判据一侧：绝不能出现「接入A 当上层、核心B 当下层」这种按行序捏出来的对。
    let f = uplink_findings(&s);
    assert!(
        f.iter().all(|x| !(x.up == "接入A" && x.down == "核心B")),
        "还在按行序判：{:?}",
        f.iter().map(|x| (x.up.as_str(), x.down.as_str())).collect::<Vec<_>>()
    );
}

// 反例②：没有父边的行一律不判（挪位置不改结论）。
#[test]
fn a_row_without_parent_edge_is_not_judged() {
    use ictwb_ingest::link::uplink_findings;
    let mk = |first: bool| {
        let mut rows = vec![
            row("24口接入", Some("接入"), 5, cand("ACC", "switch", &[("copper_ports", 24.0)])),
            row("核心", Some("核心"), 1, cand("CORE", "switch", &[("copper_ports", 24.0)])),
        ];
        if first {
            // 8 口、没写层位的「弱电交换机」放在最前面——台账里的触发器。
            rows.insert(0, row("弱电交换机", None, 1, cand("WK", "switch", &[("copper_ports", 8.0)])));
        }
        set(rows)
    };
    let a: Vec<_> = uplink_findings(&mk(true))
        .into_iter()
        .map(|x| (x.up, x.down, x.blocked))
        .collect();
    let b: Vec<_> = uplink_findings(&mk(false))
        .into_iter()
        .map(|x| (x.up, x.down, x.blocked))
        .collect();
    assert_eq!(a, b, "多一行没写层位的设备不该改变任何一对的上联结论");
}

// round 541（收 T28 round 535 裁定）：并列最上层时，挂给**下联口最多**的那台；
// 并列再按标签字典序。行序不是判据——行序是电子表格的产物。
#[test]
fn parallel_cores_host_unknown_layer_by_downlink_ports() {
    // 行序：先小口数、后大口数。判据要求挂到 48 口那台（后面那行）。
    let s = set(vec![
        row("核心X", Some("核心"), 1, cand("C8", "switch", &[("copper_ports", 8.0)])),
        row("核心Y", Some("核心"), 1, cand("C48", "switch", &[("copper_ports", 48.0)])),
        row("广播", None, 3, cand("BC", "switch", &[("copper_ports", 4.0)])),
    ]);
    let links = build_links(&s);
    let e = links
        .iter()
        .find(|l| l.to == "广播")
        .map(|l| l.from.clone())
        .expect("广播交换机必须有一条上联边");
    assert_eq!(e, "核心Y", "应挂到下联口更多的核心，实际挂在 {e}");
}

// 反例（同型号并列）：必须按标签字典序，不许按行序——对调行序结论不许变。
#[test]
fn tied_parallel_cores_fall_back_to_label_order() {
    let mk = |swap: bool| {
        let mut rows = vec![
            row("办公网核心", Some("核心"), 1, cand("C24", "switch", &[("copper_ports", 24.0)])),
            row("智能网核心", Some("核心"), 1, cand("C24", "switch", &[("copper_ports", 24.0)])),
            row("广播", None, 2, cand("BC", "switch", &[("copper_ports", 4.0)])),
        ];
        if swap {
            rows.swap(0, 1);
        }
        set(rows)
    };
    let pick = |s: &PlanSet| {
        build_links(s)
            .into_iter()
            .find(|l| l.to == "广播")
            .map(|l| l.from)
            .expect("广播交换机必须有一条上联边")
    };
    assert_eq!(pick(&mk(false)), pick(&mk(true)), "对调行序不该换父节点");
}
