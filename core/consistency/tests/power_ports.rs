//! 供电与端口两条硬校验的护栏（3.10 / D-228 / D-227 / R-07 / R-11）。
//!
//! 每条断言都对着契约原文，不写「看起来合理」的判断。

use ictwb_consistency::check_port_capacity_stacked;
use ictwb_consistency::*;
use ictwb_schema::Grade;

fn load(chassis: Option<f64>, boards: &[Module], engines: &[Module]) -> ChassisLoad {
    ChassisLoad { chassis_max_w: chassis, boards: boards.to_vec(), engines: engines.to_vec() }
}

fn codes(f: &[Finding]) -> Vec<&'static str> {
    f.iter().map(|x| x.code).collect()
}

// ------------------------------- 供电 -------------------------------

#[test]
fn load_formula_matches_contract() {
    // L = 整机最大功耗 + Σ(板卡功耗×数量) + Σ(引擎功耗×数量)
    let l = load(
        Some(150.0),
        &[Module::new("BD-A", Some(60.0), 2)],
        &[Module::new("ENG-A", Some(30.0), 1)],
    );
    assert_eq!(load_watts(&l), Some(300.0), "150 + 60×2 + 30×1");
}

#[test]
fn unknown_power_is_fail_not_skip() {
    let l = load(Some(150.0), &[Module::new("BD-A", None, 1)], &[]);
    let f = check_power(&l, &[Psu::new("PSU-A", Some(500.0), Grade::E1)]);
    assert_eq!(codes(&f), vec!["POWER_UNKNOWN"]);
    assert_eq!(f[0].severity, Severity::Block, "缺值等同 FAIL（契约 missing_value_policy）");
    assert!(!passes(&f));
}

#[test]
fn one_psu_enough_is_not_a_problem() {
    // D-228 二条：默认不要求冗余。单电源够就不许报错
    let l = load(Some(150.0), &[Module::new("BD-A", Some(60.0), 1)], &[]);
    let f = check_power(&l, &[Psu::new("PSU-A", Some(500.0), Grade::E1)]);
    assert!(f.is_empty(), "1 个电源够用就是合规，不得要求双电源");
    assert!(passes(&f));
}

#[test]
fn psu_overflow_is_blocked_when_e1_direct() {
    let l = load(Some(300.0), &[Module::new("BD-A", Some(100.0), 2)], &[]);
    let f = check_power(&l, &[Psu::new("PSU-A", Some(400.0), Grade::E1)]);
    assert_eq!(codes(&f), vec!["PSU_OVERFLOW"]);
    assert_eq!(f[0].severity, Severity::Block);
    assert!(f[0].detail.contains("100.0W"), "要写清差多少：{}", f[0].detail);
}

#[test]
fn exact_equality_passes() {
    // Σ额定 = L 必须算过（≥ 不是 >）
    let l = load(Some(200.0), &[], &[]);
    let f = check_power(&l, &[Psu::new("PSU-A", Some(200.0), Grade::E1)]);
    assert!(f.is_empty());
}

#[test]
fn derived_rating_only_flags_never_blocks() {
    // R-11 / D-405：E1 派生值只 flag，出 PSU_RATING_DERIVED
    let l = load(Some(500.0), &[], &[]);
    let f = check_power(&l, &[Psu::new("PSU-A", Some(300.0), Grade::E1).derived()]);
    assert!(codes(&f).contains(&"PSU_OVERFLOW"), "不足这件事仍要说");
    assert!(codes(&f).contains(&"PSU_RATING_DERIVED"), "但要标明是派生值");
    assert_eq!(
        f.iter().find(|x| x.code == "PSU_OVERFLOW").unwrap().severity,
        Severity::Flag,
        "派生值不得 block"
    );
    assert!(passes(&f), "只有 flag 时方案仍可放行");
}

#[test]
fn manual_entry_grade_cannot_block() {
    // E1-s 只 flag（R-11：人工补录无淘汰权，交付前也不得阻断）
    let l = load(Some(500.0), &[], &[]);
    let f = check_power(&l, &[Psu::new("PSU-A", Some(300.0), Grade::E1s)]);
    let over = f.iter().find(|x| x.code == "PSU_OVERFLOW").unwrap();
    assert_eq!(over.severity, Severity::Flag);
    assert!(passes(&f));
}

#[test]
fn no_psu_at_all_is_caught() {
    let l = load(Some(100.0), &[], &[]);
    let f = check_power(&l, &[]);
    assert_eq!(codes(&f), vec!["POWER_UNKNOWN"]);
    assert!(!passes(&f), "一台电源都没配就不能放行");
}

#[test]
fn multiple_psus_sum_ratings() {
    let l = load(Some(600.0), &[], &[]);
    let f = check_power(
        &l,
        &[Psu::new("PSU-A", Some(300.0), Grade::E1), Psu::new("PSU-B", Some(300.0), Grade::E1)],
    );
    assert!(f.is_empty(), "300 + 300 = 600 恰好够");
}

// ------------------------------- 端口 -------------------------------

#[test]
fn aggregate_ports_include_fixed_and_cards() {
    let s = PortSupply {
        fixed_copper: 4,
        fixed_fiber: 0,
        cards: vec![PortCard::new("BD-A", 24, 4, 2)],
        optics: 0,
    };
    let f = check_ports(&s, PortDemand { copper: 50, fiber: 8 }, Some(6));
    assert!(f.is_empty(), "4+48=52 ≥ 50，0+8=8 ≥ 8");
}

#[test]
fn short_ports_block_with_gap() {
    let s = PortSupply { fixed_copper: 24, fixed_fiber: 2, cards: vec![], optics: 0 };
    let f = check_ports(&s, PortDemand { copper: 48, fiber: 2 }, None);
    assert_eq!(codes(&f), vec!["PORT_MISMATCH"]);
    assert!(f[0].detail.contains("缺 24 个"), "要写清缺多少：{}", f[0].detail);
    assert!(!passes(&f));
}

#[test]
fn optics_must_fit_in_fiber_ports() {
    let s = PortSupply { fixed_copper: 24, fixed_fiber: 2, cards: vec![], optics: 4 };
    let f = check_ports(&s, PortDemand { copper: 24, fiber: 2 }, None);
    assert_eq!(codes(&f), vec!["PORT_MISMATCH"]);
    assert!(f[0].detail.contains("插不下"));
}

#[test]
fn slot_overflow_blocks() {
    let s = PortSupply {
        fixed_copper: 0,
        fixed_fiber: 0,
        cards: vec![PortCard::new("BD-A", 24, 0, 7)],
        optics: 0,
    };
    let f = check_ports(&s, PortDemand { copper: 1, fiber: 0 }, Some(6));
    assert_eq!(codes(&f), vec!["SLOT_OVERFLOW"]);
    assert!(!passes(&f));
}

#[test]
fn unknown_slot_model_flags_not_blocks() {
    // 「不知道几个槽」不等于「超了」，不能拿不知道当超限
    let s = PortSupply { fixed_copper: 0, fixed_fiber: 0, cards: vec![PortCard::new("BD-A", 24, 0, 2)], optics: 0 };
    let f = check_ports(&s, PortDemand { copper: 24, fiber: 0 }, None);
    assert_eq!(codes(&f), vec!["SLOT_MODEL_UNKNOWN"]);
    assert_eq!(f[0].severity, Severity::Flag);
    assert!(passes(&f));
}

#[test]
fn no_card_needs_no_slot_model() {
    // 没配板卡就不该因为「槽位模型没登记」骚扰用户
    let s = PortSupply { fixed_copper: 24, fixed_fiber: 4, cards: vec![], optics: 0 };
    let f = check_ports(&s, PortDemand { copper: 24, fiber: 4 }, None);
    assert!(f.is_empty());
}

#[test]
fn poe_budget_short_is_blocked() {
    // 6 台 AP × 15W = 90W，交换机只给 60W → 带不动
    let f = check_poe_budget(Some(60.0), Some(90.0)).expect("必须报");
    assert_eq!(f.code, "POE_BUDGET_SHORT");
    assert_eq!(f.severity, Severity::Block);
    assert!(f.detail.contains("90"));
}

#[test]
fn poe_budget_enough_passes_without_finding() {
    assert!(check_poe_budget(Some(370.0), Some(90.0)).is_none());
}

#[test]
fn poe_budget_exact_boundary_passes() {
    // 等于不算超：Σ额定 = L 在机框口径里也是过
    assert!(check_poe_budget(Some(90.0), Some(90.0)).is_none());
}

#[test]
fn poe_budget_missing_value_is_block_not_skip() {
    assert_eq!(
        check_poe_budget(None, Some(90.0)).unwrap().code,
        "POWER_UNKNOWN"
    );
    assert_eq!(
        check_poe_budget(Some(370.0), None).unwrap().code,
        "POWER_UNKNOWN"
    );
}

#[test]
fn no_powered_device_needs_no_budget() {
    assert!(check_poe_budget(Some(0.0), Some(0.0)).is_none());
    assert!(check_poe_budget(None, Some(0.0)).is_none(), "没有受电设备时缺预算不算错");
}

#[test]
fn poe_port_short_blocks_even_when_budget_enough() {
    // 整机 370W 够、6 台共 90W 也够，但单口只给 15W，而一台要 30W
    assert!(check_poe_budget(Some(370.0), Some(180.0)).is_none());
    let f = check_poe_port(Some(15.0), Some(30.0)).expect("单口带不动必须报");
    assert_eq!(f.code, "POE_PORT_SHORT");
    assert_eq!(f.severity, Severity::Block);
}

#[test]
fn poe_port_unknown_flags_not_blocks() {
    // 单口功率是产品侧补参项，缺值时先把话说出来，不直接判死方案
    let f = check_poe_port(None, Some(30.0)).expect("缺值要报");
    assert_eq!(f.code, "POWER_UNKNOWN");
    assert_eq!(f.severity, Severity::Flag);
}

#[test]
fn poe_port_no_powered_device_passes() {
    assert!(check_poe_port(None, None).is_none());
    assert!(check_poe_port(Some(15.0), Some(0.0)).is_none());
}

#[test]
fn twenty_four_ports_cannot_serve_twenty_four_aps() {
    // 最经典的现场翻车：24 口接 24 个 AP，上联没口了
    let f = check_port_capacity(Some(24.0), 1, 1, 24).expect("必须报");
    assert_eq!(f.code, "PORT_SHORT");
    assert_eq!(f.severity, Severity::Block);
    assert!(f.detail.contains("可用 23"));
}

#[test]
fn two_twenty_four_port_switches_serve_24_aps() {
    // 两台 24 口：48 − 1（堆叠共用一个上联）= 47 ≥ 24
    assert!(check_port_capacity(Some(24.0), 2, 1, 24).is_none());
}

#[test]
fn stacked_pair_is_not_penalised_twice() {
    // N-173-1 的反例：2×24 堆叠共用 1 根上联，可用 47。
    // 用「每台各留」的函数会算成 46 而误拦 47 台——所以堆叠必须走 stacked 变体。
    assert!(check_port_capacity_stacked(Some(24.0), 2, 1, 47).is_none(), "47 台刚好够");
    assert!(check_port_capacity_stacked(Some(24.0), 2, 1, 48).is_some(), "48 台真不够");
    assert!(check_port_capacity(Some(24.0), 2, 1, 47).is_some(), "各拉各的时 47 台确实不够");
}

#[test]
fn dual_uplink_is_two_ports_not_one() {
    // 单台 24 口做双上联：可用 22，接 23 台必须拦
    assert!(check_port_capacity(Some(24.0), 1, 2, 23).is_some());
    assert!(check_port_capacity(Some(24.0), 1, 2, 22).is_none());
}

#[test]
fn exact_fit_passes_after_reserving_uplink() {
    // 23 口可用、接 23 台，正好
    assert!(check_port_capacity(Some(24.0), 1, 1, 23).is_none());
}

#[test]
fn unknown_copper_ports_flags_not_blocks() {
    let f = check_port_capacity(None, 1, 1, 10).expect("缺值要报");
    assert_eq!(f.code, "PORT_UNKNOWN");
    assert_eq!(f.severity, Severity::Flag);
}

// ── 上联通道（D-455） ──────────────────────────────────────────────────────

#[test]
fn fiber_to_fiber_is_a_path() {
    let up = UplinkPorts { fiber: 4.0, copper_spare: 20.0, speed_mbps: Some(10000.0) };
    let down = UplinkPorts { fiber: 2.0, copper_spare: 0.0, speed_mbps: Some(1000.0) };
    assert_eq!(check_uplink_path(up, down), None);
}

#[test]
fn no_common_media_is_blocked() {
    // 下层只有光口，上层只有电口 —— 口再多也接不上。
    // 注意 copper_spare 的定义是「扣掉上联后还剩几口」，纯光口机型算出来是 **负数**
    // （0 口 × 台数 − 下游 − 台数），不是 0；0 表示「刚好插满、上联那口已经算进去了」。
    let up = UplinkPorts { fiber: 0.0, copper_spare: 24.0, speed_mbps: Some(1000.0) };
    let down = UplinkPorts { fiber: 2.0, copper_spare: -1.0, speed_mbps: Some(1000.0) };
    let f = check_uplink_path(up, down).expect("要拦");
    assert_eq!(f.code, "UPLINK_NONE");
    assert_eq!(f.severity, Severity::Block);
}

#[test]
fn speed_inversion_is_flagged_not_blocked() {
    let up = UplinkPorts { fiber: 4.0, copper_spare: 0.0, speed_mbps: Some(1000.0) };
    let down = UplinkPorts { fiber: 2.0, copper_spare: 0.0, speed_mbps: Some(10000.0) };
    let f = check_uplink_path(up, down).expect("要提示");
    assert_eq!(f.code, "UPLINK_SLOW");
    assert_eq!(f.severity, Severity::Flag);
}

#[test]
fn unknown_speed_does_not_invent_a_number() {
    let up = UplinkPorts { fiber: 4.0, copper_spare: 0.0, speed_mbps: None };
    let down = UplinkPorts { fiber: 2.0, copper_spare: 0.0, speed_mbps: Some(10000.0) };
    assert_eq!(check_uplink_path(up, down), None, "取不到速率就不许判倒挂");
}

#[test]
fn port_shortage_is_not_reported_twice_as_uplink() {
    // 余电口为负 = 端口账该报的，不在这里重复报
    let up = UplinkPorts { fiber: 2.0, copper_spare: 43.0, speed_mbps: Some(1000.0) };
    let down = UplinkPorts { fiber: 0.0, copper_spare: -2.0, speed_mbps: Some(1000.0) };
    assert_eq!(check_uplink_path(up, down), None);
}

// round 549（T28 P2-547-1）：豁免只能是"接法没定"，不能变成"随便超配都出价"。
// 上层 8 电 + 24 光接 15 台：copper_spare = 8 − 15 − 1 = −8，加光口 24 → 余 16 ≥ 0，放行成提示。
#[test]
fn media_unsure_survives_when_total_ports_still_cover_the_downlink() {
    let up = UplinkPorts { fiber: 24.0, copper_spare: -8.0, speed_mbps: Some(10000.0) };
    let down = UplinkPorts { fiber: 0.0, copper_spare: 0.0, speed_mbps: Some(1000.0) };
    let f = check_uplink_path(up, down).expect("要提示");
    assert_eq!(f.code, "UPLINK_MEDIA_UNSURE");
    assert_eq!(f.severity, Severity::Flag);
}

// 同一台上层、写 40 台下联：copper_spare = 8 − 40 − 1 = −33，加光口 24 → 余 −9，物理上插不完，必须拦。
#[test]
fn media_unsure_is_capped_by_the_physical_port_count() {
    let up = UplinkPorts { fiber: 24.0, copper_spare: -33.0, speed_mbps: Some(10000.0) };
    let down = UplinkPorts { fiber: 0.0, copper_spare: 0.0, speed_mbps: Some(1000.0) };
    let f = check_uplink_path(up, down).expect("要拦");
    assert_eq!(f.code, "UPLINK_PORTS_SHORT");
    assert_eq!(f.severity, Severity::Block);
    assert!(f.detail.contains("还差 9 个口"), "要说清差几个：{}", f.detail);
}

#[test]
fn declaring_a_fiber_uplink_does_not_hide_a_port_shortage() {
    // round 551（T28 P2-549-1）：上层 8 电 + 24 光 = 32 个口，40 台下联加自身级联插不完
    // （余 −33 + 24 = −9）。下层这层**申报了 1 个光口**，所以 by_fiber 成立——
    // 原来这一支直接过，40 台的单照样出价，一句提示都没有。
    // 物理端口总数是死线，跟介质选哪条无关：必须在分介质之前就拦。
    let up = UplinkPorts { fiber: 24.0, copper_spare: -33.0, speed_mbps: Some(10000.0) };
    let down = UplinkPorts { fiber: 1.0, copper_spare: 0.0, speed_mbps: Some(10000.0) };
    let f = check_uplink_path(up, down).expect("申报了光口也要拦");
    assert_eq!(f.code, "UPLINK_PORTS_SHORT");
    assert_eq!(f.severity, Severity::Block);
    assert!(f.detail.contains("还差 9 个口"), "要说清差几个：{}", f.detail);
}

#[test]
fn a_fiber_uplink_still_passes_when_the_total_ports_cover_it() {
    // 同一套上层口，15 台下联：余 −8 + 24 = 16 ≥ 0，光口足够，必须放行（案例1 的实况）。
    let up = UplinkPorts { fiber: 24.0, copper_spare: -8.0, speed_mbps: Some(10000.0) };
    let down = UplinkPorts { fiber: 1.0, copper_spare: 0.0, speed_mbps: Some(10000.0) };
    assert_eq!(check_uplink_path(up, down), None, "光口够接就不该拦");
}

#[test]
fn exactly_full_is_connectable() {
    // N-174-2：24 口接 23 台下游 + 1 上联，spare = 24 − 23 − 1 = 0。
    // 这是「刚好插满」，上联那一口已经在 spare 里扣过了，必须判接得上。
    let up = UplinkPorts { fiber: 0.0, copper_spare: 24.0, speed_mbps: Some(1000.0) };
    let down = UplinkPorts { fiber: 0.0, copper_spare: 0.0, speed_mbps: Some(1000.0) };
    assert_eq!(check_uplink_path(up, down), None, "刚好插满不该判接不上");
}
