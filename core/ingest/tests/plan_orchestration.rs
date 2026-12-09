//! 编排层护栏：需求解析两种写法、品类分流、缺层不掩盖。

use ictwb_ingest::plan::*;
use ictwb_match::{Kind, Requirement};
use ictwb_scoring::Config;

fn cand(sku: &str, cls: Option<&str>, price: f64, ports: Option<f64>) -> Cand {
    let mut supply = ictwb_scoring::Supply::new();
    let mut facts = Vec::new();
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
        cls: cls.map(String::from),
        price,
        cost: price * 0.5,
        grade: ictwb_schema::Grade::E1,
        supply,
        facts,
        assembly: None,
    }
}

fn line_needing_ports(n: f64) -> LineSpec {
    LineSpec {
        label: "接入".into(),
        class: Some("switch".into()),
        qty: 2,
        hard: vec![Requirement { slot: "copper_ports".into(), kind: Kind::AtLeast(n) }],
        expect: vec![ictwb_scoring::Expectation::new("copper_ports", n)],
        models: Vec::new(),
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
    let (_, sets) = plan_all_tiers(&d, &cands, &Config::builtin().unwrap());
    for s in &sets {
        assert!(!s.is_complete(), "缺网关，任何档都不完整");
        assert_eq!(s.missing, vec!["网关"]);
    }
}

#[test]
fn signature_ignores_row_order() {
    let c1 = cand("A", Some("switch"), 100.0, Some(8.0));
    let c2 = cand("B", Some("switch"), 200.0, Some(8.0));
    let mk = |rows: Vec<PlanRow>| PlanSet { tier: ictwb_tier::Tier::Economy, rows, missing: vec![] };
    let r = |c: &Cand, q: u32| PlanRow {
            note: None,
        label: "x".into(),
        qty: q,
        cand: c.clone(),
        score: 1.0,
        headroom: None,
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
            label: "接入".into(),
            qty: 3,
            cand: c,
            score: 1.0,
            headroom: Some(1.0),
            note: None,
        }],
        missing: vec![],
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
        cls: Some("ap".into()),
        price: 100.0,
        cost: 80.0,
        grade: ictwb_schema::Grade::E1,
        supply: Default::default(),
        facts: Default::default(),
        assembly: None,
    }
}

fn line_with_models(ms: &[&str]) -> LineSpec {
    LineSpec {
        label: "无线覆盖".into(),
        class: Some("ap".into()),
        qty: 1,
        hard: vec![],
        expect: vec![],
        models: ms.iter().map(|s| s.to_string()).collect(),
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
    assert!(note.is_none());
}
