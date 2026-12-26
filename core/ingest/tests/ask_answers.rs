//! 答案落进需求（N-173-5）。
//!
//! 钉三条：人数要折算、没台数不许编、不认识的答案要如实说"没落"。

use ictwb_ingest::ask::apply_answers;
use ictwb_ingest::plan::{Demand, LineSpec};
use ictwb_match::Kind;

fn line(class: &str, qty: u32) -> LineSpec {
    LineSpec {
        auto_added: false,
        label: class.into(),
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

fn write(name: &str, body: &str) -> String {
    let p = std::env::temp_dir().join(name);
    std::fs::write(&p, body).unwrap();
    p.to_string_lossy().into_owned()
}

#[test]
fn people_is_divided_by_ap_count() {
    let mut d = demand(vec![line("switch", 4), line("ap", 130)]);
    let f = write("ans-people.json", r#"{"q_people":"400"}"#);
    let log = apply_answers(&mut d, &f).unwrap();
    let ap = d.lines.iter().find(|l| l.class.as_deref() == Some("ap")).unwrap();
    let cap = ap.hard.iter().find(|r| r.slot == "ap_capacity").expect("要落带机量");
    // 400 / 130 = 3.08 → 4
    assert_eq!(cap.kind, Kind::AtLeast(4.0));
    assert!(log[0].contains("折算"), "日志要说清是折算的：{:?}", log);
}

#[test]
fn wifi_without_scale_is_an_error_not_a_guess() {
    let mut d = demand(vec![line("switch", 2)]);
    let f = write("ans-wifi.json", r#"{"q_wifi":"yes"}"#);
    let e = apply_answers(&mut d, &f).unwrap_err();
    assert!(e.contains("台数"), "必须说清缺的是台数：{e}");
    assert!(d.lines.iter().all(|l| l.class.as_deref() != Some("ap")), "不许自己加层");
}

#[test]
fn scene_goes_into_context() {
    let mut d = demand(vec![line("ap", 10)]);
    let f = write("ans-scene.json", r#"{"q_place":"hotel"}"#);
    apply_answers(&mut d, &f).unwrap();
    assert_eq!(d.ctx.get("scene").map(String::as_str), Some("hotel"));
}

#[test]
fn bad_option_says_what_was_acceptable() {
    let mut d = demand(vec![line("ap", 10)]);
    let f = write("ans-bad.json", r#"{"q_place":"酒店"}"#);
    let log = apply_answers(&mut d, &f).unwrap();
    assert!(log[0].contains("不是可选项"), "{log:?}");
    assert!(d.ctx.get("scene").is_none(), "非法值不许落");
}

#[test]
fn unknown_answer_is_reported_not_silently_dropped() {
    let mut d = demand(vec![line("ap", 10)]);
    let f = write("ans-unknown.json", r#"{"q_不存在":"yes"}"#);
    let log = apply_answers(&mut d, &f).unwrap();
    assert!(log[0].contains("没有这道题"), "要如实说没落：{log:?}");
}

#[test]
fn management_answer_is_recorded_but_not_faked() {
    let mut d = demand(vec![line("ap", 20)]);
    let f = write("ans-mgmt.json", r#"{"q_mgmt":"ac"}"#);
    let log = apply_answers(&mut d, &f).unwrap();
    assert_eq!(d.ctx.get("need_ac").map(String::as_str), Some("true"), "要记住答案，别再重复问");
    assert!(log[0].contains("不会自动配"), "不会做就明说：{log:?}");
    // 不许因为答了「要统一管」就给 AP 加 need_ac 硬约束——产品侧没有这个字段，会全灭
    let ap = d.lines.iter().find(|l| l.class.as_deref() == Some("ap")).unwrap();
    assert!(ap.hard.iter().all(|r| r.slot != "need_ac"));
}

#[test]
fn area_is_not_converted_to_port_count() {
    let mut d = demand(vec![line("switch", 2)]);
    let f = write("ans-area.json", r#"{"q_size":"300平米"}"#);
    let log = apply_answers(&mut d, &f).unwrap();
    assert!(log[0].contains("面积不能直接当"), "{log:?}");
    let sw = d.lines.iter().find(|l| l.class.as_deref() == Some("switch")).unwrap();
    assert!(sw.hard.iter().all(|r| r.slot != "copper_ports"), "面积不许换算成口数");
}

#[test]
fn room_count_becomes_a_port_floor() {
    let mut d = demand(vec![line("switch", 2)]);
    let f = write("ans-size.json", r#"{"q_size":"20"}"#);
    let log = apply_answers(&mut d, &f).unwrap();
    let sw = d.lines.iter().find(|l| l.class.as_deref() == Some("switch")).unwrap();
    let r = sw.hard.iter().find(|r| r.slot == "copper_ports").expect("要落口数下限");
    assert_eq!(r.kind, Kind::AtLeast(20.0));
    assert!(log[0].contains("按每个位置 1 个口推的"), "{log:?}");
}

#[test]
fn multi_site_is_recorded_without_faking_sdwan() {
    let mut d = demand(vec![line("switch", 2)]);
    let f = write("ans-sites.json", r#"{"q_sites":"有"}"#);
    let log = apply_answers(&mut d, &f).unwrap();
    assert_eq!(d.ctx.get("need_sdwan").map(String::as_str), Some("true"));
    assert!(log[0].contains("优先 SD-WAN"), "{log:?}");
}
