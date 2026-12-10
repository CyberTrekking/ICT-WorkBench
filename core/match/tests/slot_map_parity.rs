//! 槽位映射表与旧 `FIELD_RULES` 的等价性护栏（D-420）。
//!
//! 目的只有一个：**换载体不许换行为**。旧的三条字段规则是在真数据上踩出来的，
//! 挪进 JSON 之后如果悄悄少了某个 include 或某个 exclude，就会出现「单口 30W 当整机预算」
//! 这类假淘汰，而且不会报错——所以在这里逐条对拍。
//!
//! 这里刻意**不**读 `.local/` 下的业务数据（不入库、不可移植），只用仓库内配置。

use ictwb_match::slot_map::SlotFieldMap;
use ictwb_match::{FIELD_RULES, field_matches};

fn map() -> SlotFieldMap {
    SlotFieldMap::builtin().expect("内置 slot-field-map.json 必须可解析")
}

#[test]
fn builtin_map_loads_with_expected_slots() {
    let m = map();
    for slot in [
        "copper_ports",
        "fiber_ports",
        "poe",
        "poe_budget_w",
        "poe_port_w",
        "poe_in_w",
        "uplink_media",
        "uplink_speed",
        "form",
    ] {
        assert!(m.rule_for(slot).is_some(), "缺少槽位 {slot}");
    }
    assert!(m.version >= 1, "配置缺 version");
}

#[test]
fn every_legacy_include_survives_the_move() {
    let m = map();
    for legacy in FIELD_RULES {
        let rule = m
            .rule_for(legacy.slot)
            .unwrap_or_else(|| panic!("旧规则槽位 {} 在新配置里消失", legacy.slot));
        for inc in legacy.include {
            assert!(
                rule.include.iter().any(|x| x == inc),
                "槽位 {} 丢了 include `{inc}`",
                legacy.slot
            );
        }
        for exc in legacy.exclude {
            assert!(
                rule.exclude.iter().any(|x| x == exc),
                "槽位 {} 丢了 exclude `{exc}`",
                legacy.slot
            );
        }
    }
}

#[test]
fn new_map_agrees_with_legacy_on_every_sample() {
    let m = map();
    // 覆盖真数据里出现过的标题 + 几个已知陷阱写法
    let samples = [
        "整机最大PoE输出功率",
        "PoE供电总功率",
        "整机PoE功率",
        "单口最大PoE输出功率",
        "单端口最大PoE供电功率",
        "单端口最大PoE",
        "上联口最大传输速率",
        "上联光口最大传输速率",
        "端口速率",
        "接口速率",
        "配置端口速率，双工，流控",
        "无线速率",
        "Wi-Fi 6 速率",
        "千兆电口",
        "总光口数",
    ];
    for legacy in FIELD_RULES {
        for title in samples {
            let old = field_matches(legacy, title);
            let new = m.matches(legacy.slot, title);
            assert_eq!(
                old, new,
                "行为漂移：槽位 {} 标题 `{title}` 旧={old} 新={new}",
                legacy.slot
            );
        }
    }
}

#[test]
fn single_port_power_never_leaks_into_budget() {
    let m = map();
    assert!(m.matches("poe_port_w", "单口最大PoE输出功率"));
    assert!(!m.matches("poe_budget_w", "单口最大PoE输出功率"));
    assert!(m.matches("poe_budget_w", "整机最大PoE输出功率"));
    assert!(!m.matches("poe_port_w", "整机最大PoE输出功率"));
}

#[test]
fn ui_toggle_rows_are_not_speeds() {
    let m = map();
    // 「配置端口速率，双工，流控 = 不支持」是 UI 功能项，不是端口速率
    assert!(!m.matches("uplink_speed", "配置端口速率，双工，流控"));
    assert!(!m.matches("uplink_speed", "无线速率"));
}

#[test]
fn pppoe_is_not_poe() {
    let m = map();
    assert!(!m.matches("poe", "PPPoE服务器并发容量"));
    assert!(!m.matches("poe", "整机最大PPPoE拨号路数"));
    assert!(m.matches("poe", "PoE供电接口数"));
}

#[test]
fn unknown_slot_is_false_not_panic() {
    let m = map();
    assert!(!m.matches("no_such_slot", "任意标题"));
}

/// D-566（round 207）：分光口**同口复用不能相加**。
///
/// 官网把同一批分光口按速率档分多行写：`千兆分光端口 = 8` / `2.5G分光端口 = 8`，
/// 说的是同一批 8 个口双速率；机框页写的 24 / 16 / 16 是三种分光卡的**单卡**口数。
/// 曾经 aggregate 取 sum，6206 被加成 16、机框被加成 56——多出来的口不存在的，
/// 拿它去比「分光器台数够不够」等于按纸面数字卖货。
/// 这条测试把口径钉在 max 上：谁改回 sum，这里就红。
#[test]
fn split_ports_take_max_not_sum() {
    let m = map();
    let rule = m.rule_for("pon_split_ports").expect("必须登记 pon_split_ports");
    assert_eq!(
        rule.aggregate, "max",
        "pon_split_ports 必须取最大值：同一批口按速率档分多行写，相加会造出幽灵端口（D-566）"
    );
    assert!(
        rule.include.iter().any(|x| x == "千兆分光端口"),
        "include 里少了「千兆分光端口」，6206 这类双速率机器就取不到值了"
    );
}

/// D-568（用户 2026-12-10 拍板）：有「整机支持最大分光口数」就认它。
///
/// 7003M 官网直写「整机支持最大分光口数 = 72」，但我们原来 `exclude` 里有个「整机」，
/// 本意是排掉「整机 ONU 接入数」，顺带把这句也排掉了，库里只剩单卡 24——
/// 需要 25~72 台分光器的大单会把能干 72 的机框淘汰掉。
#[test]
fn whole_box_split_ports_win_over_per_card() {
    let m = map();
    let rule = m.rule_for("pon_split_ports").expect("必须登记 pon_split_ports");
    assert!(
        rule.include.iter().any(|x| x == "整机支持最大分光口数"),
        "include 里少了「整机支持最大分光口数」，机框就只剩单卡口数"
    );
    assert!(
        rule.prefer.iter().any(|x| x == "整机支持最大分光口数"),
        "整机口径必须进 prefer：有总计值时只认总计，不与单卡值混算（D-568）"
    );
    assert!(
        !rule.exclude.iter().any(|x| x == "整机"),
        "exclude 里的「整机」会把整机分光口一起排掉；要排 ONU 接入数用「ONU接入数」就够"
    );
}
