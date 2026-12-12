//! 整网补层（D-449）。
//!
//! 两条边界必须钉死：单层需求不许加戏；整网补的层必须能被识别成「补的」，
//! 且网关的网口约束要跟着接入台数走——不约束就会给 130 间客房配 4 口家用机。

use ictwb_ingest::plan::{
    clamp_gateway_ports, ensure_gateway, looks_like_whole_network, require_ports_for_explicit_gateway,
    Cand, Demand, LineSpec,
};
use ictwb_match::{Kind, Requirement};

fn line(label: &str, class: &str, qty: u32) -> LineSpec {
    LineSpec {
        auto_added: false,
        label: label.into(),
        class: Some(class.into()),
        qty,
        hard: Vec::new(),
        expect: Vec::new(),
        models: Vec::new(),
        need_poe_budget: false,
        layer: None,
    }
}

fn demand(lines: Vec<LineSpec>) -> Demand {
    Demand {
        title: "t".into(),
        lines,
        rules: Vec::new(),
        ctx: Default::default(),
        poe_load_w: None,

        optical_ok: false,
    legacy_ethernet: false,
        uplink_ports_reserved: None,
    }
}

#[test]
fn single_layer_is_not_a_whole_network() {
    let d = demand(vec![line("无线覆盖", "ap", 20)]);
    assert!(!looks_like_whole_network(&d));
    let mut d2 = d;
    assert!(ensure_gateway(&mut d2, &[]).is_none(), "只要 AP 就不该硬加网关");
    assert_eq!(d2.lines.len(), 1);
}

#[test]
fn switch_plus_ap_gets_a_marked_gateway_layer() {
    let mut d = demand(vec![line("有线接入", "switch", 8), line("无线覆盖", "ap", 130)]);
    assert!(looks_like_whole_network(&d));
    let msg = ensure_gateway(&mut d, &[]).expect("应补一层");
    assert!(msg.contains("补的"), "提示里必须说清是补的");
    assert_eq!(d.lines[0].class.as_deref(), Some("gateway"));
    assert!(d.lines[0].label.contains("补的"), "层名也要能看出来是补的");
    let need = d.lines[0]
        .hard
        .iter()
        .find(|r| r.slot == "copper_ports")
        .expect("网关要有网口约束");
    // 8 台接入 + 1 上联 = 9
    assert_eq!(need.kind, Kind::AtLeast(9.0));
}

#[test]
fn existing_gateway_is_not_duplicated() {
    let mut d = demand(vec![
        line("出口", "gateway", 1),
        line("有线接入", "switch", 2),
        line("无线覆盖", "ap", 10),
    ]);
    assert!(ensure_gateway(&mut d, &[]).is_none());
    assert_eq!(d.lines.len(), 3);
}

#[test]
fn gateway_port_need_is_capped_and_says_so() {
    // 48 台接入不可能都直连网关，封顶 24 口——但**截断必须说出来**（N-173-6），
    // 静默封顶等于让用户对着"连不下的机器"发愣。
    let mut d = demand(vec![line("有线接入", "switch", 48), line("无线覆盖", "ap", 10)]);
    let msg = ensure_gateway(&mut d, &[]).expect("应补一层");
    let need = d.lines[0].hard.iter().find(|r| r.slot == "copper_ports").unwrap();
    assert_eq!(need.kind, Kind::AtLeast(24.0));
    assert!(msg.contains("24"), "提示里要说明按 24 口封顶：{msg}");
    assert!(msg.contains("级联") || msg.contains("堆叠"), "还要说清多余的怎么接：{msg}");
}

#[test]
fn no_switch_layer_still_constrains_gateway_ports() {
    // AP + 摄像头两层、没有交换机：设备直接落到网关口上，端口约束不能消失。
    // 旧实现只在有交换层时才加约束，于是 4 口家用机被放行（N-173-6）。
    let mut d = demand(vec![line("无线覆盖", "ap", 12), line("监控", "camera", 6)]);
    let _ = ensure_gateway(&mut d, &[]).expect("两层且含 AP，算整网");
    let need = d.lines[0].hard.iter().find(|r| r.slot == "copper_ports").unwrap();
    assert_eq!(need.kind, Kind::AtLeast(19.0), "12 台 AP + 6 台摄像头 + 1 上联 = 19 口");
}

// review 273 必修（P2）：全光单里网关下接的是 OLT 台数。原来只数交换机 / AP，
// 光族 AP 改判后数不到任何东西 → 不加端口约束 → 挑一台 4 口机去接 10 层 OLT。
#[test]
fn gateway_ports_follow_olt_machines_in_optical_networks() {
    let mut d = demand(vec![
        line("OLT A", "olt", 3),
        line("无线覆盖", "optical_ap", 700),
    ]);
    d.optical_ok = true;
    ensure_gateway(&mut d, &[]).expect("全光整网要补网关");
    let need = d.lines[0]
        .hard
        .iter()
        .find(|r| r.slot == "copper_ports")
        .expect("网关要按 OLT 台数加网口约束");
    // 3 台 OLT + 1 个上联 = 4
    assert_eq!(need.kind, Kind::AtLeast(4.0));
}

// review 273 P3③：库里最宽的网关都不够时，按最宽的那台配、并把话说清，
// 不许把整单判成「这层没选出机型」。
#[test]
fn gateway_port_need_is_clamped_to_the_widest_in_library() {
    let mut d = demand(vec![
        line("OLT A", "olt", 12),
        line("无线覆盖", "optical_ap", 200),
    ]);
    d.optical_ok = true;
    ensure_gateway(&mut d, &[]).expect("要补网关");
    let gw = |cu: f64| Cand {
        sku: format!("GW{cu}"),
        series: None,
        cls: Some("gateway".into()),
        price: 1.0,
        cost: 1.0,
        grade: ictwb_schema::Grade::E1,
        supply: {
            let mut s = ictwb_scoring::Supply::new();
            s.insert("copper_ports".into(), cu);
            s
        },
        // 事实必须与 supply 一致：`judge_all` 读的是 facts，只填 supply 会让
        // 「这一层在库里有没有可选机型」全部判成缺参（needs_review），过滤器永远说不出话。
        facts: vec![ictwb_match::Fact {
            slot: "copper_ports".into(),
            value: Some(cu),
            tier: None,
            grade: ictwb_evidence::Grade::E1,
            manual_entry: false,
            verified: true,
        }],
        assembly: None,
        over: Vec::new(),
        no_engine: false,
        gateway_model: None,
        gateway_lock: None,
    };
    let cands = vec![gw(5.0), gw(10.0)];
    // 光口多的那台：总口数 12，但电口只有 8。压门槛**不许**按 12 压——
    // 按 12 压的话，这一层一台都选不上，整单判不可交付（round 300 实测复现）。
    let mut fiber_rich = gw(8.0);
    fiber_rich.supply.insert("fiber_ports".into(), 2.0);
    fiber_rich.supply.insert("fiber_10g_ports".into(), 2.0);
    let mut d_fiber = demand(vec![
        line("OLT A", "olt", 12),
        line("无线覆盖", "optical_ap", 200),
    ]);
    d_fiber.optical_ok = true;
    ensure_gateway(&mut d_fiber, &[]).expect("要补网关");
    let msg_fiber = clamp_gateway_ports(&mut d_fiber, &[fiber_rich, gw(10.0)])
        .expect("13 个下联 > 最宽电口 10");
    assert!(
        msg_fiber.contains("最宽也只有 10 个电口"),
        "压门槛只能按真实存在的电口数压：{msg_fiber}"
    );
    assert!(
        msg_fiber.contains("加上光口能把总数做到 12"),
        "光口多的那台要说清为什么没选它：{msg_fiber}"
    );
    let need_fiber = d_fiber.lines[0]
        .hard
        .iter()
        .find(|r| r.slot == "copper_ports")
        .expect("约束还在");
    assert_eq!(
        need_fiber.kind,
        Kind::AtLeast(10.0),
        "按 12 压会让整层 0 候选，只能压到 10"
    );
    let msg = clamp_gateway_ports(&mut d, &cands).expect("13 个下联 > 库里最宽 10");
    // round 300：这一格原来写「最宽也只有 10 个口」，与「电口」混用；门槛压的是 `copper_ports`，
    // 措辞必须跟着说电口，否则客户会去数那台 8 电 + 4 光的机器问「它不是 12 口吗」。
    assert!(msg.contains("已定品类的网关里最宽也只有 10 个电口"), "要说清「已定品类」的宽度（不许说成库里到顶）：{msg}");
    assert!(!msg.contains("库里最宽的网关"), "库里还有没定品类的更宽机器：{msg}");
    let need = d.lines[0]
        .hard
        .iter()
        .find(|r| r.slot == "copper_ports")
        .expect("约束还在");
    assert_eq!(need.kind, Kind::AtLeast(10.0), "按最宽的那台封顶");
    // 本来够宽时不动
    let mut d2 = demand(vec![
        line("OLT A", "olt", 3),
        line("无线覆盖", "optical_ap", 100),
    ]);
    d2.optical_ok = true;
    ensure_gateway(&mut d2, &[]).expect("要补网关");
    assert!(clamp_gateway_ports(&mut d2, &cands).is_none(), "够宽就不该改");
}

// 单台 OLT 只要求 2 口（1 下游 + 1 上行），这个门槛没有区分力，按缺失参数硬筛反而把
// 便宜的机型剔掉（实测 d572-400 多花 216）。所以 1 台 OLT 不加端口约束。
#[test]
fn single_olt_does_not_trigger_a_port_gate() {
    let mut d = demand(vec![
        line("OLT A", "olt", 1),
        line("无线覆盖", "optical_ap", 400),
    ]);
    d.optical_ok = true;
    ensure_gateway(&mut d, &[]).expect("全光整网要补网关");
    assert!(
        !d.lines[0].hard.iter().any(|r| r.slot == "copper_ports"),
        "1 台 OLT 不该加网口门槛：{:?}",
        d.lines[0].hard
    );
}

// review 256 ⑪ 挂账「两层都锁同一台网关」：一直只有探针没有单测。
// 两个 OLT 层各自需要配同一台网关扩容时，判定要**两层都出 Locked 指向同一型号**，
// 且补出来的网关行只能有 1 行（一台同时给两级做配套，明细不按层累加）。
#[test]
fn two_layers_locking_the_same_gateway_yield_one_gateway_row() {
    let mut a = line("OLT A", "olt", 1);
    a.hard = vec![Requirement { slot: "onu_access_max".into(), kind: Kind::AtLeast(700.0) }];
    let mut b = line("OLT B", "olt", 1);
    b.hard = vec![Requirement { slot: "onu_access_max".into(), kind: Kind::AtLeast(700.0) }];
    let mut d = demand(vec![a, b, line("无线覆盖", "optical_ap", 700)]);
    d.optical_ok = true;

    let mut s = ictwb_scoring::Supply::new();
    s.insert("onu_access_max".into(), 400.0);
    s.insert("onu_access_max_with_gateway".into(), 800.0);
    let olt = Cand {
        sku: "OLT1".into(),
        series: None,
        cls: Some("olt".into()),
        price: 1.0,
        cost: 1.0,
        grade: ictwb_schema::Grade::E1,
        supply: s,
        facts: Vec::new(),
        assembly: None,
        over: Vec::new(),
        no_engine: false,
        gateway_model: Some("GWX".into()),
        gateway_lock: None,
    };
    let mut gs = ictwb_scoring::Supply::new();
    gs.insert("copper_ports".into(), 10.0);
    let gw = Cand {
        sku: "GWX".into(),
        series: None,
        cls: Some("gateway".into()),
        price: 1.0,
        cost: 1.0,
        grade: ictwb_schema::Grade::E1,
        supply: gs,
        facts: Vec::new(),
        assembly: None,
        over: Vec::new(),
        no_engine: false,
        gateway_model: None,
        gateway_lock: None,
    };
    let cands = vec![olt, gw];

    let verdicts = ictwb_ingest::plan::decide_gateways(&d.lines, &cands);
    assert_eq!(verdicts.len(), 2, "两层都要判：{verdicts:?}");
    for (idx, v) in &verdicts {
        match v {
            ictwb_ingest::plan::GatewayNeed::Locked { model, .. } => {
                assert_eq!(model, "GWX", "第 {idx} 层应锁同一台")
            }
            other => panic!("第 {idx} 层应判 Locked，实得 {other:?}"),
        }
    }

    ensure_gateway(&mut d, &[]).expect("要补网关");
    let gw_rows: Vec<&LineSpec> = d
        .lines
        .iter()
        .filter(|l| l.class.as_deref() == Some("gateway"))
        .collect();
    assert_eq!(gw_rows.len(), 1, "两层共用一台，不许按层累加成 2 行");
    let row = gw_rows[0];
    assert_eq!(
        row.hard
            .iter()
            .find(|r| r.slot == "copper_ports")
            .map(|r| r.kind.clone()),
        Some(Kind::AtLeast(3.0)),
        "两台 OLT + 1 个上行 = 3 口"
    );
}

// review 286 P2（承 284 ①）：**AC 挂哪儿看拓扑**。
// 有交换层时就近挂交换机（现场通常这么接），网关不该为它多留一个口——
// 否则「9 台接入正好插满 10 口」的单会被算成 11 口，判成差 1。
#[test]
fn controller_hangs_off_the_switch_layer_not_the_gateway() {
    let mut d = demand(vec![
        line("有线接入", "switch", 4),
        line("无线覆盖", "ap", 120),
        line("无线控制器（按整网常规补的）", "ac", 1),
    ]);
    ensure_gateway(&mut d, &[]).expect("应补一层");
    let need = d.lines[0]
        .hard
        .iter()
        .find(|r| r.slot == "copper_ports")
        .expect("网关要有网口约束");
    // 4 台接入 + 1 个上行 = 5；AC 挂在交换机上，不占网关的口
    assert_eq!(need.kind, Kind::AtLeast(5.0), "AC 挂在交换层，网关不该多留口");
}

// 纯 AP 单没有交换层，AC 只能挂网关——这时必须算它的口。
#[test]
fn controller_without_a_switch_layer_occupies_a_gateway_port() {
    let mut d = demand(vec![
        line("无线覆盖", "ap", 5),
        line("无线控制器（按整网常规补的）", "ac", 1),
    ]);
    ensure_gateway(&mut d, &[]).expect("应补一层");
    let need = d.lines[0]
        .hard
        .iter()
        .find(|r| r.slot == "copper_ports")
        .expect("网关要有网口约束");
    // 5 台 AP + 1 台 AC + 1 个上行 = 7
    assert_eq!(need.kind, Kind::AtLeast(7.0), "没有交换层时 AC 吃网关一个口");
}

#[test]
fn no_controller_keeps_the_old_port_count() {
    let mut d = demand(vec![line("有线接入", "switch", 4), line("无线覆盖", "ap", 20)]);
    ensure_gateway(&mut d, &[]).expect("应补一层");
    let need = d.lines[0]
        .hard
        .iter()
        .find(|r| r.slot == "copper_ports")
        .expect("网关要有网口约束");
    assert_eq!(need.kind, Kind::AtLeast(5.0), "没 AC 就是 4 台接入 + 1 上行");
}

/// 交换机候选：`cands` 里得真有这一层可选，`gateway_downstream_units` 才会把它算进「直连」。
/// （round 309：选不出的层按建边口径跳过，所以夹具必须给交换机候选，不能只给网关。）
fn sw_cand(copper: f64) -> Cand {
    Cand {
        sku: format!("SW{copper}"),
        series: None,
        cls: Some("switch".into()),
        price: 1.0,
        cost: 1.0,
        grade: ictwb_schema::Grade::E1,
        supply: {
            let mut s = ictwb_scoring::Supply::new();
            s.insert("copper_ports".into(), copper);
            s
        },
        // 事实必须与 supply 一致：`judge_all` 读的是 facts，只填 supply 会让
        // 「这一层在库里有没有可选机型」全部判成缺参（needs_review），过滤器永远说不出话。
        facts: vec![ictwb_match::Fact {
            slot: "copper_ports".into(),
            value: Some(copper),
            tier: None,
            grade: ictwb_evidence::Grade::E1,
            manual_entry: false,
            verified: true,
        }],
        assembly: None,
        over: Vec::new(),
        no_engine: false,
        gateway_model: None,
        gateway_lock: None,
    }
}

fn sw_cand_full(copper: f64, fiber10: f64) -> Cand {
    let mut c = sw_cand(copper);
    c.supply.insert("fiber_10g_ports".into(), fiber10);
    c.facts.push(ictwb_match::Fact {
        slot: "fiber_10g_ports".into(),
        value: Some(fiber10),
        tier: None,
        grade: ictwb_evidence::Grade::E1,
        manual_entry: false,
        verified: true,
    });
    c
}

fn onu_cand(copper: f64) -> Cand {
    let mut c = sw_cand(copper);
    c.sku = format!("ONU{copper}");
    c.cls = Some("onu".into());
    // `is_optical()` 看「系列名 ∪ PON 证据」，不看品类——不给系列，ONU 会被当成以太网机。
    c.series = Some("全光".into());
    c
}

fn gw_cand(copper: f64) -> Cand {
    Cand {
        sku: format!("GW{copper}"),
        series: None,
        cls: Some("gateway".into()),
        price: 1.0,
        cost: 1.0,
        grade: ictwb_schema::Grade::E1,
        supply: {
            let mut s = ictwb_scoring::Supply::new();
            s.insert("copper_ports".into(), copper);
            s
        },
        // 事实必须与 supply 一致：`judge_all` 读的是 facts，只填 supply 会让
        // 「这一层在库里有没有可选机型」全部判成缺参（needs_review），过滤器永远说不出话。
        facts: vec![ictwb_match::Fact {
            slot: "copper_ports".into(),
            value: Some(copper),
            tier: None,
            grade: ictwb_evidence::Grade::E1,
            manual_entry: false,
            verified: true,
        }],
        assembly: None,
        over: Vec::new(),
        no_engine: false,
        gateway_model: None,
        gateway_lock: None,
    }
}

// round 306（用户 2026-12-11 拍板）：客户只写「出口网关」、不写端口要求时，按下游台数补门槛。
#[test]
fn 显式网关没写端口_按下游台数补门槛_库里最宽封顶() {
    let mut d = demand(vec![
        line("出口路由器", "gateway", 1),
        line("汇聚交换机", "switch", 10),
        line("接入交换机", "switch", 20),
    ]);
    let msg = require_ports_for_explicit_gateway(&mut d, &[gw_cand(5.0), gw_cand(10.0), sw_cand(24.0)]).expect("应补门槛");
    assert!(msg.contains("你写了出口网关但没写端口要求"), "{msg}");
    // round 308：按层位数下游——只有层位最高的汇聚层 10 台直连网关，接入 20 台藏在它后面。
    assert!(msg.contains("按下游 10 台"), "只数直连网关的那一层：{msg}");
    assert!(!msg.contains("按下游 30 台"), "接入层不能算进网关直连：{msg}");
    assert!(msg.contains("已按最宽的配"), "够不上时要说清是压到最宽：{msg}");
    assert!(!msg.contains("差的 21"), "别自己编缺口数（实际接线见【连接】）：{msg}");
    let need = d.lines[0]
        .hard
        .iter()
        .find(|r| r.slot == "copper_ports")
        .expect("约束要落在显式那行");
    assert_eq!(need.kind, Kind::AtLeast(10.0), "按库里最宽电口封顶");
}

#[test]
fn 显式网关_点名型号或双网关或已写端口_都不补() {
    // 点名型号（review 274：点名了就别强加要求）
    let mut named = demand(vec![line("出口路由器", "gateway", 1), line("汇聚交换机", "switch", 10)]);
    named.lines[0].models = vec!["GW-NAMED".into()];
    assert!(require_ports_for_explicit_gateway(&mut named, &[gw_cand(10.0), sw_cand(24.0)]).is_none());

    // 双网关：接法（主备 / 双出口）没定，不补
    let mut two = demand(vec![
        line("出口 A", "gateway", 1),
        line("出口 B", "gateway", 1),
        line("汇聚交换机", "switch", 10),
    ]);
    assert!(require_ports_for_explicit_gateway(&mut two, &[gw_cand(10.0), sw_cand(24.0)]).is_none());

    // 客户自己写了端口要求：不动
    let mut wrote = demand(vec![line("出口路由器", "gateway", 1), line("汇聚交换机", "switch", 10)]);
    wrote.lines[0].hard.push(Requirement {
        slot: "copper_ports".into(),
        kind: Kind::AtLeast(4.0),
    });
    assert!(require_ports_for_explicit_gateway(&mut wrote, &[gw_cand(10.0), sw_cand(24.0)]).is_none());

    // 只有 1 台下游：不值得卡（2 口机器现实里几乎不缺）
    let mut tiny = demand(vec![line("出口路由器", "gateway", 1), line("汇聚交换机", "switch", 1)]);
    assert!(require_ports_for_explicit_gateway(&mut tiny, &[gw_cand(10.0), sw_cand(24.0)]).is_none());
}

// round 308（review 306 P2）：下游台数必须按**层位**算，不能按端口形状猜。
// 客户写「核心交换机 24 电口」这种最自然的写法，形状判据（光口 ≥24 且电口 ≤4）一个都认不出，
// 会把接入层 10 台全算成网关直连 → 「要 12 个口、库里最宽 10 口够不上」，
// 而【连接】里网关只上联核心 1 个口、根本没有缺口。
#[test]
fn 显式网关_核心层在下_按核心台数算下游_不出缺口() {
    let mut d = demand(vec![
        line("出口路由器", "gateway", 1),
        line("核心交换机", "switch", 1),
        line("接入交换机", "switch", 10),
    ]);
    // 核心写 24 个电口（不是光口）：形状判据认不出，层位判据（名字含「核心」）认得。
    for l in d.lines.iter_mut() {
        if l.label == "核心交换机" || l.label == "接入交换机" {
            l.hard.push(Requirement {
                slot: "copper_ports".into(),
                kind: Kind::AtLeast(24.0),
            });
        }
    }
    assert!(
        require_ports_for_explicit_gateway(&mut d, &[gw_cand(10.0), sw_cand(24.0)]).is_none(),
        "网关只上联核心 1 台，够不上 2 台的门槛，不该补、更不该说够不上"
    );
}

#[test]
fn 显式网关_按层位最高那层数下游_不是把所有层加一起() {
    let mut d = demand(vec![
        line("出口路由器", "gateway", 1),
        line("汇聚交换机", "switch", 10),
        line("接入交换机", "switch", 20),
    ]);
    let msg = require_ports_for_explicit_gateway(&mut d, &[gw_cand(10.0), sw_cand(24.0)]).expect("应补门槛");
    assert!(msg.contains("按下游 10 台"), "只数层位最高的汇聚层：{msg}");
    assert!(!msg.contains("按下游 30 台"), "不能把接入层也加进来：{msg}");
}

// round 309（review 308 P3-308-1）：层位最高那层**库里根本选不出机型**时，
// 门槛必须按实际会直连的那一层算，不能还按需求行数算——否则又是同屏两个数。
#[test]
fn 显式网关_最高层库里选不出_门槛按下一层算_与建边同数() {
    let mut d = demand(vec![
        line("出口路由器", "gateway", 1),
        line("核心交换机", "switch", 1),
        line("接入交换机", "switch", 10),
    ]);
    d.lines[1].hard.push(Requirement {
        slot: "copper_ports".into(),
        kind: Kind::AtLeast(400.0),
    });
    d.lines[2].hard.push(Requirement {
        slot: "copper_ports".into(),
        kind: Kind::AtLeast(24.0),
    });
    // 库里最宽的交换机只有 48 口：核心这一行 0 台可选，实际接线是接入 10 台直连网关。
    let msg = require_ports_for_explicit_gateway(&mut d, &[gw_cand(10.0), sw_cand(48.0)])
        .expect("应补门槛");
    assert!(msg.contains("按下游 10 台"), "选不出的核心层要跳过：{msg}");
}

// round 310（自查造单 `t310_opt_switch`）：全光单里客户写「接入交换机 10 台」，
// 引擎按 D-549 等价品类给它配的是 ONU，接线是 `网关 → OLT → 分光器 → 接入交换机`，
// 【连接】里网关只挂 1 台 OLT。原口径把 OLT 台数与接入台数一起加，打出「要 12 个电口、
// 库里最宽只有 10」——客户照这句话会去串联/加交换机，实际只差 2 个口。
#[test]
fn 显式网关_全光单的接入层挂在分光器下_不占网关口() {
    let mut d = demand(vec![
        line("出口路由器", "gateway", 1),
        line("接入交换机", "switch", 10),
        line("OLT 局端", "olt", 1),
        // 分光器行要在：`onu_fill_block_reason` 要求「OLT + 分光器」齐全才允许 ONU 顶层，
        // 生产里这两行由 `expand_optical` 补齐（门槛跑在它后面）。
        line("分光器", "splitter", 4),
    ]);
    // 网关只直连 1 台 OLT：2 个口够，不该补、也不该报「够不上」。
    // 候选池里要有 ONU——这一层是被 ONU 顶掉的（round 312 起，判据是「ONU 真能顶」）。
    //
    // round 325（review 317 P2）：ONU 顶层只在真跑光偏好的单里成立，这里要把 `optical_ok`
    // 打开——`demand()` 的默认值是 false，原来靠「没这层前置」蒙过去了，不是它想测的东西。
    d.optical_ok = true;
    assert!(
        require_ports_for_explicit_gateway(
            &mut d,
            &[gw_cand(10.0), sw_cand(48.0), onu_cand(24.0)]
        )
        .is_none(),
        "接入层在分光器后面，不能算进网关下联"
    );
}

// 但「这一行会变成 ONU」有两个前置：单子真在跑光偏好、这一行没钉死以太网型号。
// round 325（review 317 P2）：`t325_pin_eth` 实测——全光单里接入层标签写「交换机」、
// 钉死 8 电口以太网机 ×10，池里有 ONU 过得了 8 口约束，于是这层被当成「挂在分光器后面」
// 从网关账里划掉：网关只要 4 个口（321 元）、偏离写「差 7」，而接线里它就是直连网关的 10 台。
// 钉了型号就替不掉，这层必须留在网关账上。
#[test]
fn 显式网关_钉死以太网型号的接入层仍占网关口() {
    let mut d = demand(vec![
        line("出口路由器", "gateway", 1),
        LineSpec {
            models: vec!["SW8".into()],
            ..line("接入交换机", "switch", 10)
        },
        line("OLT 局端", "olt", 1),
        line("分光器", "splitter", 4),
    ]);
    d.optical_ok = true;
    d.lines[1].hard.push(Requirement {
        slot: "copper_ports".into(),
        kind: Kind::AtLeast(8.0),
    });
    let msg = require_ports_for_explicit_gateway(
        &mut d,
        &[gw_cand(10.0), sw_cand(8.0), sw_cand(48.0), onu_cand(24.0)],
    )
    .expect("钉了以太网机就替不掉，这 10 台要占网关口");
    assert!(
        msg.contains("按下游 11 台"),
        "1 台 OLT + 10 台以太网接入才是网关的下联：{msg}"
    );
}

// 利旧单（`legacy_ethernet`）不跑光偏好，池里的 ONU 不会落地，同样不许从网关账里划掉。
#[test]
fn 显式网关_利旧单的接入层仍占网关口() {
    let mut d = demand(vec![
        line("出口路由器", "gateway", 1),
        line("接入交换机", "switch", 10),
        line("OLT 局端", "olt", 1),
        line("分光器", "splitter", 4),
    ]);
    d.optical_ok = true;
    d.legacy_ethernet = true;
    d.lines[1].hard.push(Requirement {
        slot: "copper_ports".into(),
        kind: Kind::AtLeast(24.0),
    });
    let msg = require_ports_for_explicit_gateway(
        &mut d,
        &[gw_cand(10.0), sw_cand(48.0), onu_cand(24.0)],
    )
    .expect("利旧单不跑光偏好，接入层不会被 ONU 顶掉");
    assert!(msg.contains("按下游 11 台"), "利旧单也要算进网关下联：{msg}");
}

// 但全光单里的**核心 / 汇聚层**仍按 D-569 直连网关（与 `build_links` 同规则），不能一刀切。
#[test]
fn 显式网关_全光单里核心层仍直连网关() {
    let mut d = demand(vec![
        line("出口路由器", "gateway", 1),
        line("核心交换机", "switch", 1),
        line("OLT 局端", "olt", 2),
    ]);
    let msg = require_ports_for_explicit_gateway(&mut d, &[gw_cand(10.0), sw_cand(48.0)])
        .expect("核心 1 台 + OLT 2 台 = 3 台，该补门槛");
    assert!(msg.contains("按下游 3 台"), "核心层与 OLT 都要数：{msg}");
}

// round 311（review 309 P3-309-2）：`is_clean()` 的「缺参不算过」这一半原来没测试。
// 核心层只要求一个库里根本没登记的参数（全是 needs_review，不是 blocked），
// 若判据写成 `!is_blocked()`，核心会被当「可选」、下游只算 1 台、门槛不触发——
// 而【连接】里接入 10 台照样直连网关。这条用例专门钉这一半。
#[test]
fn 显式网关_候选全是缺参的层也要跳过() {
    let mut d = demand(vec![
        line("出口路由器", "gateway", 1),
        line("核心交换机", "switch", 1),
        line("接入交换机", "switch", 10),
    ]);
    d.lines[1].hard.push(Requirement {
        slot: "uplink_sfp_ports".into(),
        kind: Kind::AtLeast(4.0),
    });
    let msg = require_ports_for_explicit_gateway(&mut d, &[gw_cand(10.0), sw_cand(48.0)])
        .expect("核心层全是缺参，应跳过它、按接入 10 台补门槛");
    assert!(msg.contains("按下游 10 台"), "缺参的层不能当可选：{msg}");
}

// round 311（review 309 S-309-1）：没有交换层时控制器挂在网关上，也占一个口；
// 显式门槛原来看不见这 1 个口，与 `ensure_gateway` 的 `want` / `build_links` 的边差一个口。
#[test]
fn 显式网关_没有交换层时把控制器那一个口算进来() {
    let mut d = demand(vec![
        line("出口路由器", "gateway", 1),
        line("OLT 局端", "olt", 2),
        line("无线控制器", "ac", 1),
    ]);
    let msg = require_ports_for_explicit_gateway(&mut d, &[gw_cand(10.0)]).expect("应补门槛");
    assert!(msg.contains("按下游 2 台 + 控制器 1 台"), "控制器要算进网关口：{msg}");
    let need = d.lines[0]
        .hard
        .iter()
        .find(|r| r.slot == "copper_ports")
        .expect("网关要有网口约束");
    assert_eq!(need.kind, Kind::AtLeast(4.0), "2 台 OLT + 1 台控制器 + 1 上行 = 4 口");
}

// round 312（自查造单 `t312b_opt_sw_fiber`）：上一版「有 OLT 就把接入层排除」砍过头——
// 客户写「24 电口 + 2 个万兆上联」时 ONU 顶不了（PON 口不算以太上联），
// 引擎选的是真交换机、直连网关，【连接】写「共 11 台」，门槛却一句不说。
#[test]
fn 显式网关_全光单里ONU顶不了的接入层仍算下游() {
    let mut d = demand(vec![
        line("出口路由器", "gateway", 1),
        line("接入交换机", "switch", 10),
        line("OLT 局端", "olt", 1),
        line("分光器", "splitter", 4),
    ]);
    d.lines[1].hard.push(Requirement {
        slot: "copper_ports".into(),
        kind: Kind::AtLeast(24.0),
    });
    d.lines[1].hard.push(Requirement {
        slot: "fiber_10g_ports".into(),
        kind: Kind::AtLeast(2.0),
    });
    // 交换机候选两项都有；ONU 只有电口（PON 光口不算万兆上联）→ 顶不了这一层。
    let sw = sw_cand_full(24.0, 2.0);
    let onu = onu_cand(24.0);
    let msg = require_ports_for_explicit_gateway(&mut d, &[gw_cand(10.0), sw, onu])
        .expect("ONU 顶不了的接入层是真交换机直连，要补门槛");
    assert!(msg.contains("按下游 11 台"), "10 台接入 + 1 台 OLT 都要数：{msg}");
}

// round 317（review 310 P2）：同一个现场，接入层标签只写「交换机」和写「接入交换机」，
// 网关账差 223 元、还多一句「12 个电口够不上」——而那层实际被配成 ONU 挂在分光器后面，
// 根本不占网关口。判据不能看词，要看「这台最后会不会变成 ONU」。
#[test]
fn 接入层标签只写交换机_与写接入交换机同一本网关账() {
    let build = |label: &str| {
        let mut d = demand(vec![
            line("出口路由器", "gateway", 1),
            line("OLT 局端", "olt", 1),
            line(label, "switch", 10),
            line("分光器", "splitter", 4),
        ]);
        d.optical_ok = true;
        d
    };
    let cands = [gw_cand(10.0), onu_cand(8.0), sw_cand_full(8.0, 0.0)];
    let mut plain = build("交换机");
    let mut access = build("接入交换机");
    let a = require_ports_for_explicit_gateway(&mut plain, &cands);
    let b = require_ports_for_explicit_gateway(&mut access, &cands);
    assert_eq!(a, b, "标签用词不得改变网关账");
    assert!(a.is_none(), "这层会被 ONU 顶掉，不算网关口：{a:?}");
}
