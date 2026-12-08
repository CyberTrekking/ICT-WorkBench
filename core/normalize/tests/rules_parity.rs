//! 配置与枚举的一致性护栏（D-421）。
//!
//! 规则表挪进 `rules.json` 之后，风险从「写死不会错」变成「两处各写一遍会漂」。
//! 这组测试盯的就是这个：枚举是类型，配置是数值，**两边必须一一对上**。

use ictwb_normalize::rules::NormalizeRules;
use ictwb_normalize::{PoeStandard, SpeedTier};

const ALL_TIERS: [SpeedTier; 8] = [
    SpeedTier::M100,
    SpeedTier::G1,
    SpeedTier::G2_5,
    SpeedTier::G5,
    SpeedTier::G10,
    SpeedTier::G25,
    SpeedTier::G40,
    SpeedTier::G100,
];

const ALL_POE: [PoeStandard; 4] = [
    PoeStandard::Af,
    PoeStandard::At,
    PoeStandard::BtType3,
    PoeStandard::BtType4,
];

#[test]
fn builtin_rules_load() {
    let r = NormalizeRules::builtin();
    assert_eq!(r.speed_tiers.len(), 8, "速率档位必须 8 个");
    assert_eq!(r.poe_standards.len(), 4, "PoE 标准必须 4 个（bt 拆 Type3/Type4）");
}

#[test]
fn every_speed_tier_exists_in_config() {
    let r = NormalizeRules::builtin();
    for t in ALL_TIERS {
        assert!(
            r.speed(t.config_name()).is_some(),
            "枚举变体 {:?} 在 rules.json 里没有同名项（config_name={}）",
            t,
            t.config_name()
        );
    }
}

#[test]
fn every_poe_standard_exists_in_config() {
    let r = NormalizeRules::builtin();
    for s in ALL_POE {
        assert!(
            r.poe(s.config_name()).is_some(),
            "枚举变体 {:?} 在 rules.json 里没有同名项（config_name={}）",
            s,
            s.config_name()
        );
    }
}

#[test]
fn config_values_are_what_the_code_returns() {
    let r = NormalizeRules::builtin();
    for t in ALL_TIERS {
        let cfg = r.speed(t.config_name()).expect("配置缺失");
        assert!(
            (cfg.gbps - t.gbps()).abs() < f32::EPSILON,
            "{:?} 速率不一致：配置 {} vs 代码 {}",
            t,
            cfg.gbps,
            t.gbps()
        );
    }
    for s in ALL_POE {
        let cfg = r.poe(s.config_name()).expect("配置缺失");
        assert!(
            (cfg.pse_watts - s.pse_watts()).abs() < f32::EPSILON,
            "{:?} PSE 不一致：配置 {} vs 代码 {}",
            s,
            cfg.pse_watts,
            s.pse_watts()
        );
        assert!(
            (cfg.pd_watts - s.pd_watts()).abs() < f32::EPSILON,
            "{:?} PD 不一致：配置 {} vs 代码 {}",
            s,
            cfg.pd_watts,
            s.pd_watts()
        );
    }
}

#[test]
fn pse_and_pd_are_not_the_same_number() {
    // 混用会把「供电能力」当「受电需求」，方向是漏配。
    for s in ALL_POE {
        assert!(
            (s.pse_watts() - s.pd_watts()).abs() > 0.01,
            "{:?} 的 PSE 与 PD 不该相等",
            s
        );
    }
}

#[test]
fn config_override_actually_takes_effect() {
    // 证明读的是配置值，不是另一份写死的 match：
    // 把 af 的 PSE 改成 99，解析结果必须跟着变。
    let text = r#"{"version":9,"speed_tiers":[{"name":"G1","gbps":1.0}],
        "poe_standards":[{"name":"af","pse_watts":99.0,"pd_watts":12.95}]}"#;
    let r = NormalizeRules::from_json(text).expect("应可解析");
    assert_eq!(r.version, 9);
    assert_eq!(r.poe("af").unwrap().pse_watts, 99.0);
}

#[test]
fn broken_config_falls_back_without_panic() {
    let r = NormalizeRules::from_json("{not json");
    assert!(r.is_err(), "坏配置必须返回 Err，由 builtin 回落");
    // fallback 本身必须是完整表
    let f = NormalizeRules::fallback();
    assert_eq!(f.speed_tiers.len(), 8);
    assert_eq!(f.poe_standards.len(), 4);
}
