//! 在真实 dump 上跑一遍三值判定，只打印计数。
//!
//! 用法：`cargo run -q -p ictwb-match --offline --example real_judge -- .local/spec-dump`
//!
//! 目的不是验收，而是看清「真实数据下三条腿各占多少」：
//! 如果「证据不足」占绝大多数，说明卡在数据层而不是判定逻辑，
//! 下一步该补参数，而不是继续打磨判定。

use ictwb_evidence::Grade;
use ictwb_fetch::{parse_table, Table};
use ictwb_match::{judge, raw_value_parsed, Fact, Kind, Requirement, Unknown, Verdict};
use ictwb_normalize::{poe_budget_watts, port_speed_tier, SpeedTier};
use std::collections::BTreeMap;
use std::path::PathBuf;

fn main() {
    let dir = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| ".local/spec-dump".into()));
    let mut entries: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("目录打不开")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    entries.sort();

    // 真实需求（案例 4 的两条硬件事实），不看品牌与型号
    let need_power = Requirement {
        slot: "poe_budget_w".into(),
        kind: Kind::AtLeast(370.0),
    };
    let need_uplink = Requirement {
        slot: "uplink_speed".into(),
        kind: Kind::TierAtLeast(SpeedTier::G10),
    };

    let mut files = 0usize;
    let mut no_rows = 0usize;
    let mut models = 0usize;
    let mut no_fact_at_all = 0usize;
    let mut power = BTreeMap::<&str, usize>::new();
    let mut uplink = BTreeMap::<&str, usize>::new();

    for p in entries {
        files += 1;
        let Ok(raw) = std::fs::read_to_string(&p) else {
            continue;
        };
        let Ok(Table::Params { rows, model }) = parse_table(&raw) else {
            continue;
        };
        if rows.is_empty() {
            no_rows += 1;
        }
        if model.is_some() {
            models += 1;
        }

        // 只取「字段语义明确」的行，别拿任意数字当结论
        // 字段选择交给规则表：排除项优先，单口功率不会被当成整机预算
        let pairs: Vec<(&str, &str)> = rows
            .iter()
            .map(|r| (r.title.as_str(), r.value.as_str()))
            .collect();
        let power_w: Option<f64> =
            raw_value_parsed("poe_budget_w", pairs.iter().copied(), poe_budget_watts)
                .and_then(|f| power_w_or_none(f));
        let tier: Option<SpeedTier> =
            raw_value_parsed("uplink_speed", pairs.iter().copied(), |v| {
                port_speed_tier(v)
            });
        if power_w.is_none() && tier.is_none() {
            no_fact_at_all += 1;
        }

        // 网页直读 = E1（单源官网结构化）；verified 由抓取成功决定
        let power_fact = power_w.map(|v| Fact {
            slot: "poe_budget_w".into(),
            value: Some(v),
            tier: None,
            grade: Grade::E1,
            manual_entry: false,
            verified: true,
        });
        let uplink_fact = tier.map(|t| Fact {
            slot: "uplink_speed".into(),
            value: Some(f64::from(t.gbps())),
            tier: Some(t),
            grade: Grade::E1,
            manual_entry: false,
            verified: true,
        });

        *power
            .entry(bucket(&judge(&need_power, power_fact.as_ref())))
            .or_default() += 1;
        *uplink
            .entry(bucket(&judge(&need_uplink, uplink_fact.as_ref())))
            .or_default() += 1;
    }

    println!("文件 {files}（页内写了自己型号的 {models}，参数行为空 {no_rows}）");
    println!("两类事实都取不到的页 {no_fact_at_all}");
    println!("PoE 预算 ≥ 370W：{}", fmt(&power));
    println!("上联速率 ≥ 10G：{}", fmt(&uplink));
}

/// `poe_budget_watts` 返回 `f32`，这里转 `f64`；顺手挡掉 0 与负数（脏数据）
fn power_w_or_none(v: f32) -> Option<f64> {
    if v > 0.0 { Some(f64::from(v)) } else { None }
}

fn bucket(v: &Verdict) -> &'static str {
    match v {
        Verdict::Satisfied => "满足",
        Verdict::Violated(_) => "不满足",
        Verdict::Unknown(Unknown::Missing) => "证据不足-缺事实行",
        Verdict::Unknown(Unknown::NoValue) => "证据不足-无可用值",
        Verdict::Unknown(Unknown::NoTier) => "证据不足-无速率档",
        Verdict::Unknown(Unknown::NoVeto { .. }) => "证据不足-无淘汰权",
    }
}

fn fmt(m: &BTreeMap<&str, usize>) -> String {
    m.iter()
        .map(|(k, v)| format!("{k} {v}"))
        .collect::<Vec<_>>()
        .join(" / ")
}
