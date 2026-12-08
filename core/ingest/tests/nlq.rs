//! 一段中文 → 需求（D-447）。
//!
//! 钉的是「有依据才说」这条：能推的要标 derived，推不出的要进 unsure，
//! 定不出层要直接 Err，而不是配一个客户没要的方案。

use ictwb_ingest::nlq::{digest, to_demand};

#[test]
fn hotel_rooms_derives_one_ap_per_room() {
    let n = digest("酒店130间客房，要无线覆盖");
    assert_eq!(n.scene.as_deref(), Some("hotel"));
    assert_eq!(n.rooms, Some(130));
    assert_eq!(n.aps, Some(130));
    let derived = n.hits.iter().find(|h| h.slot == "aps").expect("要有 aps");
    assert_eq!(derived.how, "derived", "每间一台是推的，必须标出来");
}

#[test]
fn explicit_ap_count_wins_over_derivation() {
    let n = digest("学校有200个房间，需要40台AP");
    assert_eq!(n.aps, Some(40), "原话给的台数不能被房间数覆盖");
    let ap_hit = n.hits.iter().find(|h| h.slot == "aps").unwrap();
    assert_eq!(ap_hit.how, "stated");
}

#[test]
fn switch_ports_include_ap_uplinks() {
    let n = digest("办公室60个网口，要无线覆盖，配20台AP");
    let d = to_demand(&n, "t").expect("应能出方案");
    let total = d["lines"][0]["expect"][0]["demand"].as_f64().unwrap();
    assert_eq!(total, 80.0, "60 个信息点 + 20 台 AP 上联 = 80");
}

#[test]
fn nothing_actionable_returns_error_not_empty_plan() {
    let n = digest("客户说要弄一下网络，越快越好");
    assert!(to_demand(&n, "t").is_err(), "定不出层就必须让人来问，不能硬配");
    assert!(!n.unsure.is_empty());
}

#[test]
fn wireless_without_scale_is_flagged_not_guessed() {
    let n = digest("厂区要装无线");
    assert!(n.aps.is_none(), "没说规模就不许编一个台数");
    assert!(n.unsure.iter().any(|u| u.contains("台数")), "要说清楚缺什么");
}

#[test]
fn outdoor_words_switch_to_outdoor_expectation() {
    let n = digest("园区要无线，室外停车场也要覆盖，20台AP");
    assert!(n.outdoor);
    let d = to_demand(&n, "t").unwrap();
    let ap_line = d["lines"].as_array().unwrap().iter().find(|l| l["class"] == "ap").unwrap();
    assert_eq!(ap_line["expect"][0]["slot"], "form");
}
