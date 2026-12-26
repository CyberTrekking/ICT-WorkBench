//! D-874：多门店 SD-WAN 组网 + 每店摄像头回传总部上墙（用户 2026-12-20 确认口径）。

use ictwb_ingest::nlq::{wants_sdwan, PortCapacity};
use ictwb_ingest::plan::{apply_sdwan_requirement, parse_demand};
use ictwb_ingest::text_request::{parse_rule, ParsedKind};

const TEXT: &str = "7个连锁店需要组网，每个地方7个摄像头需要在总部上墙";

fn parsed() -> serde_json::Value {
    let p = parse_rule(TEXT, &PortCapacity::default());
    assert!(matches!(p.kind, ParsedKind::Success), "规则必须直接解析成功：{}", p.human);
    p.obj.expect("success must carry obj")
}

#[test]
fn multi_site_cctv_parses_into_three_device_layers() {
    let v = parsed();
    let lines = v["lines"].as_array().expect("lines");
    assert_eq!(lines.len(), 3, "门店网关 + 门店 PoE 交换机 + 总部网关：{lines:?}");
    assert_eq!(lines[0]["class"], "gateway");
    assert_eq!(lines[0]["qty"], 7);
    assert_eq!(lines[1]["class"], "switch");
    assert_eq!(lines[1]["qty"], 7);
    assert_eq!(lines[2]["class"], "gateway");
    assert_eq!(lines[2]["qty"], 1);
    assert_eq!(v["context"]["need_sdwan"], "true");
    assert_eq!(v["context"]["cameras_total"], "49");
    assert_eq!(v["context"]["multi_site_stores"], "7");
}

#[test]
fn store_and_hq_gateways_require_sdwan_and_capacity() {
    let v = parsed();
    let lines = v["lines"].as_array().unwrap();
    let hard = |i: usize| lines[i]["hard"].as_array().unwrap().clone();
    // 门店网关：支持 SD-WAN + 摄像头带机数 ≥ 每店 7
    let store_gw = hard(0);
    assert!(store_gw.iter().any(|r| r["slot"] == "sdwan" && r["at_least"] == 1));
    assert!(store_gw.iter().any(|r| r["slot"] == "sdwan_camera_endpoints" && r["at_least"] == 7));
    // 总部网关：支持 SD-WAN + 分支数 ≥ 7 + 摄像头带机数 ≥ 49；没有汇聚交换机行
    let hub_gw = hard(2);
    assert!(hub_gw.iter().any(|r| r["slot"] == "sdwan" && r["at_least"] == 1));
    assert!(hub_gw.iter().any(|r| r["slot"] == "sdwan_branches" && r["at_least"] == 7));
    assert!(hub_gw.iter().any(|r| r["slot"] == "sdwan_camera_endpoints" && r["at_least"] == 49));
    assert!(
        !lines.iter().any(|l| l["class"] == "switch" && l["label"].as_str().unwrap_or("").contains("汇聚")),
        "总部不加汇聚交换机，只有门店 PoE 接入交换机：{lines:?}"
    );
}

#[test]
fn store_switch_is_sized_for_7_cameras_at_8w_each() {
    let v = parsed();
    let sw = &v["lines"][1];
    let hard = sw["hard"].as_array().unwrap();
    assert!(hard.iter().any(|r| r["slot"] == "copper_ports" && r["at_least"] == 8));
    assert!(hard.iter().any(|r| r["slot"] == "poe" && r["at_least"] == 7));
    assert!(hard.iter().any(|r| r["slot"] == "poe_budget_w" && r["at_least"] == 56));
}

#[test]
fn cameras_and_nvr_are_out_of_scope() {
    let v = parsed();
    let os = v["out_of_scope"].as_array().expect("out_of_scope");
    let joined = os.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join("\n");
    for k in ["摄像头 × 49", "NVR", "硬盘", "解码器", "上屏", "网线"] {
        assert!(joined.contains(k) || (k == "上屏" && joined.contains("上墙")), "缺口缺少 {k}：{joined}");
    }
}

#[test]
fn sdwan_intent_defaults_to_sdwan_unless_public_ip_or_ipsec() {
    assert!(wants_sdwan(TEXT));
    assert!(wants_sdwan("7个门店要异地组网"));
    assert!(!wants_sdwan("7个门店要组网，总部有公网IP，用IPsec VPN"));
    assert!(wants_sdwan("客户指定用 SD-WAN"));
}

#[test]
fn planner_adds_sdwan_hard_constraint_when_context_requires_it() {
    let mut d = parse_demand(
        r#"{"title":"异地组网","context":{"need_sdwan":"true"},"lines":[{"label":"出口网关","class":"gateway","qty":1,"hard":[]}]}"#,
    )
    .expect("demand");
    let msg = apply_sdwan_requirement(&mut d).expect("应给出 SD-WAN 约束说明");
    assert!(msg.contains("SD-WAN"), "{msg}");
    assert!(d.lines[0].hard.iter().any(|r| r.slot == "sdwan"));
    // 已存在不重复加
    assert!(apply_sdwan_requirement(&mut d).is_none());
    // 不需要时不动
    let mut d2 = parse_demand(
        r#"{"title":"普通出口","lines":[{"label":"出口网关","class":"gateway","qty":1,"hard":[]}]}"#,
    )
    .unwrap();
    assert!(apply_sdwan_requirement(&mut d2).is_none());
    assert!(d2.lines[0].hard.is_empty());
}
