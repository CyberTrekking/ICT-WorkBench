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

/// 判定快照：`sha256(型号)[0..8] \t 品类 \t PoE判定 \t 速率判定`。
///
/// 为什么不入 `tests/fixtures/`：那是一份会写进仓库的文件，里面 337 行型号串会直接违反
/// R-03（品牌中性）。所以快照落在 `.local/`（不入库），并且只存型号的哈希前缀——
/// 既能逐页 diff，又不落真名。门禁接入留到 M0 收口时再议（要解决「不入库文件怎么在 CI 里比对」）。
const SNAPSHOT_HEADER: &str = "# sha256(model)[0..12]\tcategory\tpoe\tuplink";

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

    let mode = std::env::args().nth(2).unwrap_or_default();
    let baseline = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_default();
    let mut snapshot: Vec<String> = vec![
        SNAPSHOT_HEADER.to_string(),
        // N-111-2：这行是**来源记录**，不是校验项（改名如实说明）。N-111-3：比对只跳过这一行。
        format!("# generated_at_commit={baseline}"),
    ];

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

        // 品类**不参与判定**：判定只看事实，桶只用于报告分列（第 109 轮 C1）。
        // 「品类不适用」这个桶已删除——它一旦对某页生效，就仍然在改变「这一页算不算数」，
        // 而分类器本身无法被验证（没有 golden 标签）。删桶比修分类器便宜，也更诚实。
        let power_bucket = bucket(&judge(&need_power, power_fact.as_ref()));
        *power.entry((category, power_bucket)).or_default() += 1;
        let uplink_bucket = bucket(&judge(&need_uplink, uplink_fact.as_ref()));
        *uplink.entry((category, uplink_bucket)).or_default() += 1;

        snapshot.push(format!(
            "{}\t{}\t{}\t{}",
            short_hash(model.as_deref().unwrap_or("")),
            category,
            power_bucket,
            uplink_bucket
        ));
    }

    println!("文件 {files}（页内写了自己型号的 {models}，参数行为空 {no_rows}）");
    println!("两类事实都取不到的页 {no_fact_at_all}");
    println!("结构线索分桶（非品类，不参与判定）：{}", fmt_cat(&category_count));
    println!("PoE 预算 ≥ 370W（按品类）：");
    for line in fmt_grouped(&power) {
        println!("  {line}");
    }
    println!("上联速率 ≥ 10G（按品类）：");
    for line in fmt_grouped(&uplink) {
        println!("  {line}");
    }

    // 判定快照：任何规则改动都必须让它变，变了必须解释差额来源
    let snap_path = std::path::Path::new(".local/match-verdict-snapshot.tsv");
    match mode.as_str() {
        "--snapshot" => {
            std::fs::write(snap_path, snapshot.join("\n") + "\n").expect("快照写不进去");
            println!("已写快照 {} 行 → {}", snapshot.len(), snap_path.display());
        }
        "--check" => {
            // B3（第 110 轮）：来源记录行**不参与等值比对**（它记的是生成那一刻的 HEAD，
            // 提交一次就变；参与比对会让这条门禁每次提交必红——永远红等于没用）。
            // N-111-3：只跳过**第 2 行**，不用前缀通配——否则将来任何一条
            // 同前缀的注释行都会从两侧一起被滤掉，差异被吞。
            fn comparable(text: &str) -> Vec<String> {
                text.lines()
                    .enumerate()
                    .filter(|(i, l)| !(*i == 1 && l.starts_with("# generated_at_commit=")))
                    .map(|(_, l)| l.to_string())
                    .collect()
            }
            let old = std::fs::read_to_string(snap_path).unwrap_or_default();
            let new = snapshot.join("\n") + "\n";
            if comparable(&old) == comparable(&new) {
                println!("快照一致（{} 行）", snapshot.len());
            } else {
                // N-111-1：差异计数也必须走过滤后的两侧，否则来源记录行被算进「差异 N 处」
                let old_lines = comparable(&old);
                let new_lines = comparable(&new);
                let changed = old_lines
                    .iter()
                    .zip(new_lines.iter())
                    .filter(|(a, b)| a != b)
                    .count();
                println!(
                    "快照不同：比对行数 旧 {} / 新 {} / 逐行差异 {} 处（已排除来源记录行）",
                    old_lines.len(),
                    new_lines.len(),
                    changed
                );
                std::process::exit(1);
            }
        }
        _ => {}
    }
}

/// 型号的短哈希（不落真名，满足 R-03）
fn short_hash(model: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in model.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")[..12].to_string()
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

/// 粗分品类：**只看结构性字段**，不看「功能项」。
///
/// 踩过的坑（第 108 轮 C-108-2）：原先判据是「任一标题含 无线/射频/天线/Wi-Fi」，
/// 而某款出口网关有一行「WLAN | AP管理 | 无线流量控制(WQoS)」——
/// 它是**管 AP 的**，不是 AP。一行功能项就把整台设备改判成「无线设备」，
/// 于是 6 台真有整机 PoE 预算（60–120W）的网关被塞进「品类不适用」，7 条真不满足被抹掉。
fn categorize(rows: &[ictwb_fetch::ParamRow]) -> &'static str {
    let has = |k: &str| rows.iter().any(|r| r.title.contains(k));
    // 结构性判定优先：有交换容量 / 电口数 → 交换机；有 NAT / 路由 / 出口 → 网关
    if has("交换容量") || has("以太网端口") || has("端口数量") || has("SFP") {
        "交换机类"
    } else if has("NAT") || has("路由") || has("AP管理") || has("出口带宽") {
        "网关类"
    } else if has("射频") || has("天线增益") || has("Wi-Fi 标准") || has("空间流") {
        "无线设备"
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
    for cat in ["交换机类", "网关类", "无线设备", "其他"] {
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
