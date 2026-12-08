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
    // N-107-2：按品类分桶。拿「交换机 PoE 预算」去判无线设备是品类错配，
    // 混在一起报会让人以为「证据不足 261」都是数据缺口。
    let mut power = BTreeMap::<(&str, &str), usize>::new();
    let mut uplink = BTreeMap::<(&str, &str), usize>::new();
    let mut category_count = BTreeMap::<&str, usize>::new();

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
        let category = categorize(&rows);
        *category_count.entry(category).or_default() += 1;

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

        // 无线设备是被供电方（PD），本来就没有 PSE 预算，拿这条约束判它是品类错配
        let power_bucket = if category == "无线设备" {
            "品类不适用（PD 无 PSE 预算）"
        } else {
            bucket(&judge(&need_power, power_fact.as_ref()))
        };
        *power.entry((category, power_bucket)).or_default() += 1;
        *uplink
            .entry((category, bucket(&judge(&need_uplink, uplink_fact.as_ref()))))
            .or_default() += 1;
    }

    println!("文件 {files}（页内写了自己型号的 {models}，参数行为空 {no_rows}）");
    println!("两类事实都取不到的页 {no_fact_at_all}");
    println!("品类分桶：{}", fmt_cat(&category_count));
    println!("PoE 预算 ≥ 370W（按品类）：");
    for line in fmt_grouped(&power) {
        println!("  {line}");
    }
    println!("上联速率 ≥ 10G（按品类）：");
    for line in fmt_grouped(&uplink) {
        println!("  {line}");
    }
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
        Verdict::Unknown(Unknown::Unregistered) => "不判定-槽位未注册（仅诊断）",
    }
}

/// 粗分品类：只用标题里的结构词，不当精确判定
fn categorize(rows: &[ictwb_fetch::ParamRow]) -> &'static str {
    let has = |k: &str| rows.iter().any(|r| r.title.contains(k));
    if has("无线") || has("射频") || has("天线") || has("Wi-Fi") {
        "无线设备"
    } else if has("交换容量") || has("VLAN") || has("以太网端口") || has("端口数") {
        "交换机类"
    } else {
        "其他"
    }
}

fn fmt_cat(m: &BTreeMap<&str, usize>) -> String {
    m.iter()
        .map(|(k, v)| format!("{k} {v}"))
        .collect::<Vec<_>>()
        .join(" / ")
}

fn fmt_grouped(m: &BTreeMap<(&str, &str), usize>) -> Vec<String> {
    let mut out = Vec::new();
    for cat in ["交换机类", "无线设备", "其他"] {
        let parts: Vec<String> = m
            .iter()
            .filter(|((c, _), _)| *c == cat)
            .map(|((_, b), v)| format!("{b} {v}"))
            .collect();
        if !parts.is_empty() {
            out.push(format!("{cat}：{}", parts.join(" / ")));
        }
    }
    out
}
