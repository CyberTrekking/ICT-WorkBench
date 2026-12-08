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
    }
}

fn line_needing_ports(n: f64) -> LineSpec {
    LineSpec {
        label: "接入".into(),
        class: Some("switch".into()),
        qty: 2,
        hard: vec![Requirement { slot: "copper_ports".into(), kind: Kind::AtLeast(n) }],
        expect: vec![ictwb_scoring::Expectation::new("copper_ports", n)],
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
