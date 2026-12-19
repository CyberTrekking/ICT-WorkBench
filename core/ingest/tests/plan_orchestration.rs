//! 编排层护栏：需求解析两种写法、品类分流、缺层不掩盖。

use ictwb_ingest::plan::*;
use ictwb_match::{Kind, Requirement};
use ictwb_scoring::Config;

fn cand(sku: &str, cls: Option<&str>, price: f64, ports: Option<f64>) -> Cand {
    let mut supply = ictwb_scoring::Supply::new();
    let mut facts = Vec::new();
    // 测试夹具按“可充当核心/汇聚层的三层设备”构造（核心/汇聚池只收 __layer3）。
    supply.insert("__layer3".into(), 1.0);
    if let Some(p) = ports {
        supply.insert("copper_ports".into(), p);
        facts.push(ictwb_match::Fact {
            slot: "copper_ports".into(),
            value: Some(p),
            tier: None,
            grade: ictwb_evidence::Grade::E1,
            manual_entry: false,
            verified: true,
        });
    }
    Cand {
        sku: sku.into(),
        
        series: None,
cls: cls.map(String::from),
        price,
        cost: price * 0.5,
        grade: ictwb_schema::Grade::E1,
        supply,
        facts,
        assembly: None,
        over: Vec::new(),
        no_engine: false, gateway_model: None, gateway_lock: None,
    }
}

fn line_needing_ports(n: f64) -> LineSpec {
    LineSpec {
        auto_added: false,
        label: "接入".into(),
        class: Some("switch".into()),
        qty: 2,
        hard: vec![Requirement { slot: "copper_ports".into(), kind: Kind::AtLeast(n) }],
        expect: vec![ictwb_scoring::Expectation::new("copper_ports", n)],
        models: Vec::new(),
        need_poe_budget: false,
        layer: None,
    }
}

#[test]
fn parse_single_class_demand() {
    let d = parse_demand(
        r#"{"title":"24 口","class":"switch","hard":[{"slot":"copper_ports","at_least":24}],
            "expect":[{"slot":"copper_ports","demand":24}]}"#,
    )
    .unwrap();
    assert_eq!(d.title, "24 口");
    assert_eq!(d.lines.len(), 1, "单品类写法也要成为一层");
    assert_eq!(d.lines[0].class.as_deref(), Some("switch"));
    assert_eq!(d.lines[0].qty, 1);
}

#[test]
fn parse_multi_line_demand() {
    let d = parse_demand(
        r#"{"title":"整网","lines":[
            {"label":"网关","class":"gateway","qty":1,"hard":[],"expect":[]},
            {"label":"接入","class":"switch","qty":3,"hard":[{"slot":"poe","present":true}],"expect":[]}]}"#,
    )
    .unwrap();
    assert_eq!(d.lines.len(), 2);
    assert_eq!(d.lines[1].qty, 3, "数量要读出来，否则合计全错");
    assert_eq!(d.lines[0].label, "网关");
}

#[test]
fn class_conflict_is_blocked_not_just_demoted() {
    // 端口数够但是路由器：必须淘汰，不能靠「降级」混过去
    let c = cand("R", Some("gateway"), 100.0, Some(48.0));
    let t = triage(&line_needing_ports(24.0), &[c]);
    assert_eq!(t.blocked, 1);
    assert!(t.ok.is_empty());
}

#[test]
fn unknown_class_goes_to_unsure_not_ok() {
    // 品类判不出的机型不许直接进方案，也不许当淘汰（D-415）
    let c = cand("U", None, 100.0, Some(48.0));
    let t = triage(&line_needing_ports(24.0), &[c]);
    assert_eq!(t.blocked, 0);
    assert!(t.ok.is_empty(), "未定品类不得进方案");
    assert_eq!(t.unsure.len(), 1);
    assert!(t.unsure[0].1[0].contains("品类未定"));
}

#[test]
fn missing_parameter_goes_to_unsure() {
    // 没有参数 ≠ 不满足：进补参队列，不淘汰也不入选
    let c = cand("M", Some("switch"), 100.0, None);
    let t = triage(&line_needing_ports(24.0), &[c]);
    assert_eq!(t.blocked, 0);
    assert!(t.ok.is_empty());
    assert_eq!(t.unsure.len(), 1);
}

#[test]
fn qualified_candidate_passes() {
    let c = cand("OK", Some("switch"), 500.0, Some(24.0));
    let t = triage(&line_needing_ports(24.0), &[c]);
    assert_eq!(t.ok.len(), 1);
    assert!(t.unsure.is_empty());
}

#[test]
fn incomplete_tier_reports_missing_layer() {
    // 只有 AP 有货，网关一层空 → 该档必须报缺层，不许出半套方案
    let d = parse_demand(
        r#"{"title":"整网","lines":[
            {"label":"网关","class":"gateway","qty":1,"hard":[],"expect":[]},
            {"label":"接入","class":"switch","qty":1,"hard":[],"expect":[]}]}"#,
    )
    .unwrap();
    let cands = vec![cand("SW", Some("switch"), 100.0, Some(8.0))];
    let (_, sets) = plan_all_tiers_for_tests(&d, &cands, &Config::builtin().unwrap());
    for s in &sets {
        assert!(!s.is_structurally_complete(), "缺网关，任何档都不完整");
        assert_eq!(s.missing, vec!["网关"]);
    }
}

#[test]
fn signature_ignores_row_order() {
    let c1 = cand("A", Some("switch"), 100.0, Some(8.0));
    let c2 = cand("B", Some("switch"), 200.0, Some(8.0));
    let mk = |rows: Vec<PlanRow>| PlanSet { tier: ictwb_tier::Tier::Economy, rows, missing: vec![], orphans: vec![] };
    let r = |c: &Cand, q: u32| PlanRow {
        layer: None,
            note: None,
        label: "x".into(),
        qty: q,
        cand: c.clone(),
        score: 1.0,
        headroom: None,
        sub_to: None,
        auto_added: false,
    };
    let a = mk(vec![r(&c1, 1), r(&c2, 2)]);
    let b = mk(vec![r(&c2, 2), r(&c1, 1)]);
    assert_eq!(a.signature(), b.signature(), "签名与行序无关");
}

#[test]
fn delivery_lines_keep_quantity_and_order() {
    let c = cand("SW", Some("switch"), 100.0, Some(8.0));
    let set = PlanSet {
        tier: ictwb_tier::Tier::Economy,
        rows: vec![PlanRow {
            layer: None,
            label: "接入".into(),
            qty: 3,
            cand: c,
            score: 1.0,
            headroom: Some(1.0),
            note: None,
            sub_to: None,
            auto_added: false,
        }],
        missing: vec![],
        orphans: vec![],
    };
    let lines = set.delivery_lines();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].qty, 3);
    assert_eq!(lines[0].layer.as_deref(), Some("接入"));
    // 成本口径不能被替换成单价（D-008/009）
    assert!((lines[0].unit_cost - 50.0).abs() < 1e-9);
}

// ---------- D-440 替代关系 ----------

fn cand_model(m: &str) -> Cand {
    Cand {
        sku: m.into(),
        
        series: None,
cls: Some("ap".into()),
        price: 100.0,
        cost: 80.0,
        grade: ictwb_schema::Grade::E1,
        supply: Default::default(),
        facts: Default::default(),
        assembly: None,
        over: Vec::new(),
        no_engine: false, gateway_model: None, gateway_lock: None,
    }
}

fn line_with_models(ms: &[&str]) -> LineSpec {
    LineSpec {
        auto_added: false,
        label: "无线覆盖".into(),
        class: Some("ap".into()),
        qty: 1,
        hard: vec![],
        expect: vec![],
        models: ms.iter().map(|s| s.to_string()).collect(),
        need_poe_budget: false,
        layer: None,
    }
}

#[test]
fn auto_substitution_replaces_named_model() {
    let mut subs = std::collections::BTreeMap::new();
    subs.insert(
        "OLD-AP".to_string(),
        vec![ictwb_ingest::plan::Sub {
            from: "OLD-AP".into(),
            to: "NEW-AP".into(),
            relation: "successor".into(),
            scope: "auto".into(),
            note: Some("停产换代".into()),
        }],
    );
    let cands = vec![cand_model("OLD-AP"), cand_model("NEW-AP"), cand_model("OTHER")];
    let (pool, note) = ictwb_ingest::plan::layer_pool(&line_with_models(&["old-ap"]), &cands, &subs);
    assert_eq!(pool.len(), 1, "只剩替代目标");
    assert_eq!(pool[0].sku, "NEW-AP");
    let n = note.expect("必须说明换了什么");
    // 回显的是需求原样（小写），替代目标是表里写法——两段都要在
    assert!(n.to_lowercase().contains("old-ap") && n.contains("NEW-AP") && n.contains("停产换代"));
}

#[test]
fn ask_scope_keeps_named_model_and_warns() {
    let mut subs = std::collections::BTreeMap::new();
    subs.insert(
        "A-AP".to_string(),
        vec![ictwb_ingest::plan::Sub {
            from: "A-AP".into(),
            to: "B-AP".into(),
            relation: "equivalent".into(),
            scope: "ask".into(),
            note: Some("差 26 元".into()),
        }],
    );
    let cands = vec![cand_model("A-AP"), cand_model("B-AP")];
    let (pool, note) = ictwb_ingest::plan::layer_pool(&line_with_models(&["A-AP"]), &cands, &subs);
    // 只提示不替换：点名型号必须还在，且不能被悄悄换成 B
    assert_eq!(pool.len(), 1);
    assert_eq!(pool[0].sku, "A-AP");
    assert!(note.unwrap().contains("未自动替换"));
}

#[test]
fn no_named_model_means_whole_pool() {
    let cands = vec![cand_model("X"), cand_model("Y")];
    let (pool, note) =
        ictwb_ingest::plan::layer_pool(&line_with_models(&[]), &cands, &Default::default());
    assert_eq!(pool.len(), 2);
    assert!(note.is_none());
}

#[test]
fn named_model_not_in_library_yields_empty_pool_without_panic() {
    let cands = vec![cand_model("X")];
    let (pool, note) = ictwb_ingest::plan::layer_pool(
        &line_with_models(&["NOT-EXIST"]),
        &cands,
        &Default::default(),
    );
    assert!(pool.is_empty(), "库里没有就是没有，不许拿别的顶");
    // D-511：点名了但库里没有，必须**说出来**，不能一声不吭
    assert!(note.expect("必须点名").contains("不在产品库"));
}

// ---------- D-505 别家型号清单求替代：点名不在库但写了参数 ----------

fn line_with_models_and_hard(ms: &[&str], need_ports: f64) -> LineSpec {
    let mut l = line_with_models(ms);
    l.hard = vec![ictwb_match::Requirement {
        slot: "copper_ports".into(),
        kind: ictwb_match::Kind::AtLeast(need_ports),
    }];
    l
}

#[test]
fn foreign_named_models_fall_back_to_parameter_match() {
    // 客户发来别家的型号清单，同时抄了端口要求：不该整层判死，要按参数找等价机
    let cands = vec![cand_model("X"), cand_model("Y")];
    let (pool, note) = ictwb_ingest::plan::layer_pool(
        &line_with_models_and_hard(&["FOREIGN-1", "FOREIGN-2"], 24.0),
        &cands,
        &Default::default(),
    );
    assert_eq!(pool.len(), 2, "按参数匹配就该看全量候选，参数判定交给 triage");
    let n = note.expect("换了什么必须说清楚，不能无声换型");
    // 两个未命中都要点名（一真一假时，假的那个原来会消失）
    assert!(n.contains("FOREIGN-1") && n.contains("FOREIGN-2") && n.contains("不在产品库"));
}

#[test]
fn foreign_named_model_without_params_stays_dead() {
    // 只丢一个型号名、什么参数都没写：不能退化成「随便挑一台」
    let cands = vec![cand_model("X")];
    let (pool, note) = ictwb_ingest::plan::layer_pool(
        &line_with_models(&["FOREIGN-1"]),
        &cands,
        &Default::default(),
    );
    assert!(pool.is_empty(), "没参数就没法替代，宁可报缺");
    assert!(note.expect("缺了也要说").contains("不在产品库"));
}

#[test]
fn in_library_named_model_is_not_widened() {
    // 点名了库内型号，就只在这几个里选——不因为「还有别的机型更便宜」就偷偷放开
    let cands = vec![cand_model("X"), cand_model("Y")];
    let (pool, _) = ictwb_ingest::plan::layer_pool(
        &line_with_models_and_hard(&["X"], 24.0),
        &cands,
        &Default::default(),
    );
    assert_eq!(pool.len(), 1);
    assert_eq!(pool[0].sku, "X");
}

// ---------- D-511 拼错与多型号点名 ----------

#[test]
fn typo_is_flagged_not_silently_swapped() {
    // 差一个字符：只提示「疑似是 X 的笔误」，绝不自动按 X 配
    let cands = vec![cand_model("ABC-100-E"), cand_model("OTHER")];
    let (pool, note) = ictwb_ingest::plan::layer_pool(
        &line_with_models_and_hard(&["ABC-100-F"], 24.0),
        &cands,
        &Default::default(),
    );
    let n = note.expect("拼错必须提示");
    assert!(n.contains("疑似是 ABC-100-E 的笔误"), "{n}");
    assert!(n.contains("没有自动换型"), "{n}");
    // 按参数走，不是按 ABC-100-E 走——所以池里两台都在
    assert_eq!(pool.len(), 2);
}

#[test]
fn format_only_difference_is_recognized_as_same_model() {
    // 只多一个尾空格 / 少一个连字符：其实同一台，别报成「笔误」
    let cands = vec![cand_model("ABC-100-E")];
    let (_, note) = ictwb_ingest::plan::layer_pool(
        &line_with_models_and_hard(&["ABC-100-E "], 24.0),
        &cands,
        &Default::default(),
    );
    let n = note.expect("格式差异要说");
    assert!(n.contains("只差空格/连字符/大小写"), "{n}");
}

#[test]
fn in_library_model_is_never_called_missing() {
    // 库里明明有，不能因为替代表里没记录就说「不在产品库」（实测踩过）
    let cands = vec![cand_model("X"), cand_model("Y")];
    let (pool, note) = ictwb_ingest::plan::layer_pool(
        &line_with_models_and_hard(&["X"], 24.0),
        &cands,
        &Default::default(),
    );
    assert_eq!(pool.len(), 1);
    assert!(note.is_none(), "库内有就不该有任何替代说明");
}

// ---------- D-512 孤儿守卫：子件在、父整机不在 ----------

fn rig_with(parent: &str, child: &str, relation: &str) -> ictwb_ingest::plan::Rig {
    ictwb_ingest::plan::Rig {
        parts: Default::default(),
        edges: vec![ictwb_ingest::assemble::Edge::new(parent, child, relation)],
        with_engine_slot: Default::default(),
    }
}

#[test]
fn part_without_its_chassis_blocks_the_tier() {
    // 方案里只有电源、机箱不在——客户拿到手就是「有电源没机箱」，必须拦（R-06）
    let line = LineSpec {
        auto_added: false,
        label: "核心".into(),
        class: Some("switch".into()),
        qty: 1,
        hard: vec![],
        expect: vec![],
        models: vec![],
        need_poe_budget: false,
        layer: None,
    };
    let demand = Demand {
        title: "孤儿".into(),
        lines: vec![line],
        rules: vec![],
        ctx: Default::default(),
        poe_load_w: None,

        optical_ok: false,
    legacy_ethernet: false,
        uplink_ports_reserved: None,
    };
    // 只有子件能过（父整机被硬约束淘汰的极端情形）
    let only_psu = vec![cand("PSU-1", Some("switch"), 100.0, None)];
    let (_, sets, _) = ictwb_ingest::plan::plan_all_tiers_full(
        &demand,
        &only_psu,
        &ictwb_scoring::Config::default(),
        &ictwb_match::rule_text::Known { slots: &[], models: &[] },
        None,
        &[],
        &rig_with("CHASSIS-1", "PSU-1", "requires"),
    );
    for s in &sets {
        assert!(!s.is_structurally_complete(), "{}档不该完整", s.tier.label());
        assert!(
            s.orphans.iter().any(|o| o.contains("ORPHAN_PSU")),
            "{}档要报孤儿码，实际 {:?}",
            s.tier.label(),
            s.orphans
        );
    }
}

#[test]
fn part_with_its_chassis_is_not_an_orphan() {
    // 机箱与电源都选了 → 有父有子，不算孤儿（两层需求，各点名一台）
    let mk = |label: &str, model: &str| LineSpec {
        auto_added: false,
        label: label.into(),
        class: Some("switch".into()),
        qty: 1,
        hard: vec![],
        expect: vec![],
        models: vec![model.into()],
        need_poe_budget: false,
        layer: None,
    };
    let demand = Demand {
        title: "不孤儿".into(),
        lines: vec![mk("核心", "CHASSIS-1"), mk("电源", "PSU-1")],
        rules: vec![],
        ctx: Default::default(),
        poe_load_w: None,

        optical_ok: false,
    legacy_ethernet: false,
        uplink_ports_reserved: None,
    };
    let both = vec![cand("CHASSIS-1", Some("switch"), 100.0, None), cand("PSU-1", Some("switch"), 10.0, None)];
    let (_, sets, _) = ictwb_ingest::plan::plan_all_tiers_full(
        &demand,
        &both,
        &ictwb_scoring::Config::default(),
        &ictwb_match::rule_text::Known { slots: &[], models: &[] },
        None,
        &[],
        &rig_with("CHASSIS-1", "PSU-1", "requires"),
    );
    for s in &sets {
        assert!(s.orphans.is_empty(), "{}档误报孤儿 {:?}", s.tier.label(), s.orphans);
    }
}

// ---------- D-515 机框的端口在后面的板卡段里 ----------

#[test]
fn frame_chassis_takes_ports_from_the_board_line_after_it() {
    // 真实清单写法：机框那一行只写「三层 / 容量 / 转发 / 1 台」，
    // 端口写在紧跟着的分号段「S770-5 主控处理单元,支持2*10GE(SFP+)+24*GE(SFP),或8*10GE(SFP+)」里。
    // 只认本段时端口是 0，整层被当「另需采购」丢掉——案例 11 因此漏了 4 台框式核心。
    let text = "核心外网交换机 框式核心交换机 | 三层 | 全管理 | 交换容量68.2Tbps/307.2Tbps | \
                包转发率51200Mpps 1台；\
                S770-5 主控处理单元,支持2*10GE(SFP+)+24*GE(SFP),或8*10GE(SFP+)业务端口 1个；";
    let (lines, notes) = ictwb_ingest::nlq::bom_layers(text).expect("机框层要成层，不能丢");
    // D-517：框式层标 chassis。客户写「框式」就是要机箱，标成 switch 会让引擎
    // 拿一台 1U 交换机顶掉它（案例 11 实测：432Gbps 对 68.2Tbps 要求，差 158 倍）。
    let core = lines
        .iter()
        .find(|l| l["class"] == "chassis")
        .expect("框式核心必须成 chassis 层，不能当普通交换机选型");
    let hard: Vec<(String, f64)> = core["hard"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| {
            let s = r["slot"].as_str()?.to_string();
            let n = r["at_least"].as_f64().unwrap_or(1.0);
            Some((s, n))
        })
        .collect();
    assert!(
        hard.iter().any(|(s, n)| s == "fiber_ports" && *n == 24.0),
        "24 个千兆光口要成硬约束，实际 {hard:?}"
    );
    assert!(
        hard.iter().any(|(s, n)| s == "fiber_10g_ports" && *n == 2.0),
        "2 个万兆口要成硬约束，实际 {hard:?}"
    );
    // 「或 8*10GE」是二选一，取第一支，不能相加成 10 个万兆
    assert!(
        !hard.iter().any(|(s, n)| s == "fiber_10g_ports" && *n > 2.0),
        "「或」是二选一，不能把两支相加：{hard:?}"
    );
    assert!(
        notes.iter().any(|n| n.contains("按紧随其后那段的板卡规格取需求")),
        "必须说清端口是从哪来的：{notes:?}"
    );
}

// ---------- D-516 单板能通吃就别拆两块 ----------

fn cand_supply(sku: &str, price: f64, supply: &[(&str, f64)]) -> Cand {
    let mut s = ictwb_scoring::Supply::new();
    let mut facts = Vec::new();
    for (slot, v) in supply {
        s.insert((*slot).into(), *v);
        facts.push(ictwb_match::Fact {
            slot: (*slot).into(),
            value: Some(*v),
            tier: None,
            grade: ictwb_evidence::Grade::E1,
            manual_entry: false,
            verified: true,
        });
    }
    Cand {
        sku: sku.into(),
        
        series: None,
cls: Some("subassembly".into()),
        price,
        cost: price * 0.5,
        grade: ictwb_schema::Grade::E1,
        supply: s,
        facts,
        assembly: None,
        over: Vec::new(),
        no_engine: false, gateway_model: None, gateway_lock: None,
    }
}

#[test]
fn one_board_covering_all_port_needs_beats_two_specialised_boards() {
    // 需求「24 个千兆光 + 2 个万兆」
    // 板 A 只有 48 光口（22,680）、板 B 只有 16 万兆（36,150），
    // 板 C 24 电 + 26 光 + 2 万兆（21,230）——一块就够，且比 A+B 便宜。
    // 原来对每个槽位各挑一块最充足的板，于是必配 A+B 两块（案例 11 实测）。
    let chassis = cand_supply("CHS", 5000.0, &[("card_slots", 6.0)]);
    let parts = [
        cand_supply("BOARD-A", 22680.0, &[("fiber_ports", 48.0)]),
        cand_supply("BOARD-B", 36150.0, &[("fiber_10g_ports", 16.0)]),
        cand_supply("BOARD-C", 21230.0, &[("copper_ports", 24.0), ("fiber_ports", 26.0), ("fiber_10g_ports", 2.0)]),
        // 模块化机箱必须配主控才是一台整机（D-254），所以引擎是前提条件
        cand_supply("ENGINE", 4615.0, &[]),
    ];
    let mut map = std::collections::BTreeMap::new();
    for p in &parts {
        map.insert(p.sku.clone(), p.clone());
    }
    let edges = vec![
        ictwb_ingest::assemble::Edge::new("CHS", "BOARD-A", "fits_chassis"),
        ictwb_ingest::assemble::Edge::new("CHS", "BOARD-B", "fits_chassis"),
        ictwb_ingest::assemble::Edge::new("CHS", "BOARD-C", "fits_chassis"),
        ictwb_ingest::assemble::Edge::new("CHS", "ENGINE", "engine_for"),
    ];
    let line = LineSpec {
        auto_added: false,
        label: "框式核心".into(),
        class: Some("switch".into()),
        qty: 1,
        hard: vec![
            Requirement { slot: "fiber_ports".into(), kind: Kind::AtLeast(24.0) },
            Requirement { slot: "fiber_10g_ports".into(), kind: Kind::AtLeast(2.0) },
        ],
        expect: vec![],
        models: vec![],
        need_poe_budget: false,
        layer: None,
    };
    let built = ictwb_ingest::assemble::assemble_line(&line, std::slice::from_ref(&chassis), &map, &edges)
        .expect("配得出");
    // 5,000 + 板 21,230 + 主控 4,615 = 30,845；若拆两块板是 5000+22680+36150+4615 = 68,445
    assert!(
        (built.price - 30845.0).abs() < 0.01,
        "应选单块通吃板，实际价格 {}，装配说明 {:?}",
        built.price,
        built.assembly
    );
}

#[test]
fn plain_list_rates_are_degradable_but_tender_rates_are_hard() {
    // D-517：交换容量 / 包转发率这两项，普通清单里几乎每个型号都抄着同一段模板
    // （「交换容量396Gbps | 包转发率110Mpps」），当硬约束会把能用的机型全淘汰；
    // 但招标/废标口径下这两项是评标线，放宽就是交废标方案。所以按语义分流。
    let plain = "8口千兆交换机 接入交换机 | 交换容量336Gbps | 包转发率92Mpps | 下行8个GE电口 1台";
    let (lines, _) = ictwb_ingest::nlq::bom_layers(plain).expect("普通清单要成层");
    let l0 = &lines[0];
    let hard: Vec<&str> = l0["hard"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["slot"].as_str())
        .collect();
    let expect: Vec<&str> = l0["expect"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["slot"].as_str())
        .collect();
    assert!(
        !hard.contains(&"switch_capacity_gbps") && !hard.contains(&"forwarding_mpps"),
        "普通清单的两率不能当硬约束，实际 hard={hard:?}"
    );
    assert!(
        expect.contains(&"switch_capacity_gbps") && expect.contains(&"forwarding_mpps"),
        "普通清单的两率要进可降项，实际 expect={expect:?}"
    );

    // D-525（2026-12-09 用户拍板，取代 D-482）：交换容量 / 包转发率排第三优先级，
    // 不管有没有「招标 / 废标」字样，都不进淘汰线——形态与端口先判，性能只记账并醒目提示。
    // D-482 原口径是「有招标语义就硬卡」，实测会把整层的形态判断顶掉（一台便宜机器
    // 能顶掉整层），所以改掉；这条断言就是防止有人把硬卡偷偷加回来。
    let tender = "8口千兆交换机 接入交换机 | 技术规范书 | 必须满足 | 交换容量336Gbps | 包转发率92Mpps | 下行8个GE电口 1台";
    let (lines, _) = ictwb_ingest::nlq::bom_layers(tender).expect("招标清单要成层");
    let hard: Vec<&str> = lines[0]["hard"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["slot"].as_str())
        .collect();
    let expect: Vec<&str> = lines[0]["expect"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["slot"].as_str())
        .collect();
    assert!(
        !hard.contains(&"switch_capacity_gbps") && !hard.contains(&"forwarding_mpps"),
        "招标语义也不能把两率变成淘汰线（D-525），实际 hard={hard:?}"
    );
    assert!(
        expect.contains(&"switch_capacity_gbps") && expect.contains(&"forwarding_mpps"),
        "招标清单的两率也要进可降项记账，实际 expect={expect:?}"
    );
}

#[test]
fn pending_spec_line_is_not_priced_and_says_so() {
    // round 509：`pending_spec` 是「库里有、但客户没写端口数」的占位。
    // 解析层已经出声「未定价」，规划层若把它当正常层选型，会挑一台 5 口小机顶上——
    // 那是把「没定价」变成「定错价」（实测挑中一台 5 口小机 ×2 = 160 元）。
    let json = r#"{"title":"t","lines":[
        {"label":"交换机 2 台（端口待定）","class":"switch","qty":2,"hard":[],"pending_spec":true},
        {"label":"1 台网关","class":"gateway","qty":1,"hard":[]}
    ]}"#;
    let d = ictwb_ingest::plan::parse_demand(json).expect("应能解析");
    assert_eq!(d.lines.len(), 1, "pending_spec 不得进选型行");
    assert_eq!(d.lines[0].class.as_deref(), Some("gateway"));
    let p = d.ctx.get("pending_spec").expect("须把未定价项记进 ctx");
    assert!(p.contains("交换机"), "ctx 里要能看出是哪一项：{p}");
}

// round 516（T28 round 514 §1 要求的守卫）：待定行不仅不许进价，也不许以任何形式
// 出现在三档的方案行里——包括它的 label。511 靠「建 LineSpec 时摘掉」保证结构不可达，
// 这个用例是那条保证的守卫：先造一份「待定 + 正常」的需求，判三档里一条待定也没有。
#[test]
fn pending_label_never_reaches_any_tier_row() {
    let json = r#"{"title":"t","lines":[
        {"label":"交换机 2 台（端口待定）","class":"switch","qty":2,"hard":[],
         "pending_spec":true,"pricing":"excluded"},
        {"label":"1 台网关","class":"gateway","qty":1,"hard":[]}
    ]}"#;
    let demand = ictwb_ingest::plan::parse_demand(json).expect("应能解析");
    let gw = cand("GW-1", Some("gateway"), 300.0, None);
    let (_, sets, _) = ictwb_ingest::plan::plan_all_tiers_full(
        &demand,
        &[gw],
        &ictwb_scoring::Config::default(),
        &ictwb_match::rule_text::Known { slots: &[], models: &[] },
        None,
        &[],
        &rig_with("A", "B", "requires"),
    );
    for s in &sets {
        for r in &s.rows {
            assert!(
                !r.label.contains("待定") && !r.label.contains("交换机"),
                "{}档出现了待定行的方案行：{:?}",
                s.tier.label(),
                r.label
            );
        }
    }
}

// round 519：`"lines": []` 是明确结论「没有能选型的行」，不许拿 title 造一层。
// 原来 `2 台 25G 交换机；24 个电口` 的 demand JSON 只有占位层，于是拿整句当层名，
// 配出 42 元的 5 口小机（均衡档还换了台 AP）——超库的东西被一套廉价机器「顶上」。
#[test]
fn empty_lines_json_does_not_fabricate_a_layer() {
    let j = serde_json::json!({
        "title": "2 台 25G 交换机；24 个电口",
        "lines": [],
        "parse_notes": ["「24 个电口」只写了 24 口、没说给哪台设备"]
    })
    .to_string();
    let e = match parse_demand(&j) {
        Ok(_) => panic!("没有能选型的层，必须报错而不是造一层"),
        Err(e) => e,
    };
    assert!(e.contains("没有能选型的层"), "报错要说清是哪一类：{e}");
}
