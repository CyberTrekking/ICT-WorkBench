//! 整网补层（D-449）。
//!
//! 两条边界必须钉死：单层需求不许加戏；整网补的层必须能被识别成「补的」，
//! 且网关的网口约束要跟着接入台数走——不约束就会给 130 间客房配 4 口家用机。

use ictwb_ingest::plan::{ensure_gateway, looks_like_whole_network, Demand, LineSpec};
use ictwb_match::{Kind, Requirement};

fn line(label: &str, class: &str, qty: u32) -> LineSpec {
    LineSpec {
        label: label.into(),
        class: Some(class.into()),
        qty,
        hard: Vec::new(),
        expect: Vec::new(),
        models: Vec::new(),
    }
}

fn demand(lines: Vec<LineSpec>) -> Demand {
    Demand {
        title: "t".into(),
        lines,
        rules: Vec::new(),
        ctx: Default::default(),
        poe_load_w: None,
    }
}

#[test]
fn single_layer_is_not_a_whole_network() {
    let d = demand(vec![line("无线覆盖", "ap", 20)]);
    assert!(!looks_like_whole_network(&d));
    let mut d2 = d;
    assert!(ensure_gateway(&mut d2).is_none(), "只要 AP 就不该硬加网关");
    assert_eq!(d2.lines.len(), 1);
}

#[test]
fn switch_plus_ap_gets_a_marked_gateway_layer() {
    let mut d = demand(vec![line("有线接入", "switch", 8), line("无线覆盖", "ap", 130)]);
    assert!(looks_like_whole_network(&d));
    let msg = ensure_gateway(&mut d).expect("应补一层");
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
    assert!(ensure_gateway(&mut d).is_none());
    assert_eq!(d.lines.len(), 3);
}

#[test]
fn gateway_port_need_is_capped() {
    // 48 台接入不可能都直连网关，封顶 24 口，让现场走堆叠/级联而不是找一台"48 口网关"
    let mut d = demand(vec![line("有线接入", "switch", 48), line("无线覆盖", "ap", 10)]);
    let _ = ensure_gateway(&mut d);
    let need = d.lines[0].hard.iter().find(|r| r.slot == "copper_ports").unwrap();
    assert_eq!(need.kind, Kind::AtLeast(24.0));
}
