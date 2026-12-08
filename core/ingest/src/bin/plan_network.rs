//! 整网三档：多层（网关 / 接入 / 无线…）各自选型，再按档次拼成三套完整方案。
//!
//! 单层需求（只给一层）也走本程序——不再维护第二个入口，避免两份装载与选型逻辑漂移。
//!
//! **必须说清的边界（不许含糊）**：本程序跑完的是
//! 「品类 → 参数判定 → 打分 → 三档 → 合计 → 导出」，
//! **没有**做链路/光模块配对、授权（License）齐套、供电链、CAPWAP/管理网可达这些整网校验。
//! 所以输出里固定带一段「未做的校验」，避免把半成品当成品交付。
//!
//! 用法：
//! `cargo run -p ictwb-ingest --bin plan_network -- --db .local/ictwb.db [--demand net.json] [--out prefix]`

use std::path::PathBuf;

use ictwb_consistency::{check_poe_budget, check_poe_port, check_port_capacity};
use ictwb_delivery::{export_rows, totals, Deviation, Direction};
use ictwb_ingest::plan::{
    load_candidates, load_cases, load_cases_excluding, load_class, parse_demand, plan_all_tiers_full, Demand, LineSpec,
};
use ictwb_match::{Kind, Requirement};
use ictwb_scoring::{Config, Expectation};

fn arg(flag: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
}

fn line(label: &str, class: &str, qty: u32, hard: Vec<Requirement>, expect: Vec<Expectation>) -> LineSpec {
    LineSpec {
        label: label.into(),
        class: Some(class.into()),
        qty,
        hard,
        expect,
        models: Vec::new(),
    }
}

fn at_least(slot: &str, n: f64) -> Requirement {
    Requirement { slot: slot.into(), kind: Kind::AtLeast(n) }
}

/// 内置样例：小型办公整网。**不含任何型号**，只有参数组合（R-03）。
fn demo() -> Demand {
    Demand {
        title: "小型办公整网（示例：1 网关 + 2 台 24 口 PoE 接入 + 6 个 AP）".into(),
        rules: Vec::new(),
        // 样例是「小型办公」，场景上下文要跟着写：规则按场景命中，不给场景等于规则永远不触发
        ctx: [("scene".to_string(), "office".to_string())].into_iter().collect(),
        // 6 个 AP 按每台 15W 算：与 ask-flow 的推导表同口径
        poe_load_w: Some(90.0),
        lines: vec![
            line(
                "出口网关",
                "gateway",
                1,
                vec![at_least("copper_ports", 4.0)],
                vec![Expectation::new("copper_ports", 4.0)],
            ),
            line(
                "24 口 PoE 接入",
                "switch",
                2,
                vec![at_least("copper_ports", 24.0), at_least("poe", 24.0)],
                vec![
                    Expectation::new("copper_ports", 24.0),
                    Expectation::new("poe", 24.0),
                    Expectation::new("poe_budget_w", 370.0),
                ],
            ),
            line(
                "无线覆盖",
                "ap",
                6,
                vec![],
                vec![Expectation::new("copper_ports", 1.0)],
            ),
        ],
    }
}

fn main() {
    let db_path = arg("--db").unwrap_or_else(|| ".local/ictwb.db".into());
    let registry =
        ictwb_registry::Registry::load(PathBuf::from("core/registry/slot-registry.yaml")).expect("登记表");
    let db = ictwb_db::Db::open(&db_path, &registry.to_schema()).expect("开库失败");
    let cfg = Config::default();
    let classes = load_class(&arg("--class-file").unwrap_or_else(|| ".local/device-class.tsv".into()));

    let demand = match arg("--demand") {
        Some(p) => parse_demand(&std::fs::read_to_string(&p).expect("需求文件读不到")).expect("需求格式错"),
        None => demo(),
    };
    let out_prefix = arg("--out");

    let cands = load_candidates(&db, &classes);
    println!("=== {} ===", demand.title);
    println!("成品候选 {} 个，需求 {} 层\n", cands.len(), demand.lines.len());

    // 规则要校验型号是否在库，所以把「已知事实」传进去
    let models: Vec<String> = cands.iter().map(|c| c.sku.clone()).collect();
    // 规则条件认**全部登记槽位**（含只给规则用的 scene / scene_area_band）——
    // 不能用判定白名单 REGISTERED_SLOTS，那里面刻意排除了 rule_only 槽位（D-419）。
    let slots: Vec<String> = registry.slots.iter().map(|s| s.id.clone()).collect();
    let known = ictwb_match::rule_text::Known { slots: &slots, models: &models };
    let mut demand = demand;
    if demand.rules.is_empty() {
        let lib = ictwb_ingest::plan::load_rules(&db);
        if !lib.is_empty() {
            println!("从库里取生效规则 {} 条", lib.len());
        }
        demand.rules = lib;
    }
    // 整网要落地就得有出口：客户没提不等于不要，补一层并标明是补的（D-449）
    if std::env::args().all(|a| a != "--no-auto-gateway") {
        if let Some(msg) = ictwb_ingest::plan::ensure_gateway(&mut demand) {
            println!("{msg}");
        }
    }

    // 需求侧还缺什么：只问客户答得上的生意问题（D-422），不问参数名。
    // 判据是「这单里引擎要判的槽位，需求一个字没提」，不是「产品侧哪个字段没值」——
    // 后者客户答不了，问了也白问。
    {
        let flow = ictwb_ingest::ask::AskFlow::builtin();
        let mut covered: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        for l in &demand.lines {
            for r in &l.hard {
                covered.insert(r.slot.clone());
            }
            for e in &l.expect {
                covered.insert(e.slot.clone());
            }
            if let Some(c) = &l.class {
                // 品类本身决定了能不能有无线：有 AP 层就等于已声明要 WiFi
                if c == "ap" {
                    covered.insert("need_wireless".into());
                }
            }
        }
        for k in demand.ctx.keys() {
            covered.insert(k.clone());
        }
        let wanted: Vec<&str> = flow
            .questions
            .iter()
            .flat_map(|q| if q.gates.is_empty() { q.fills.iter() } else { q.gates.iter() })
            .filter(|f| !covered.contains(*f))
            .map(|f| f.as_str())
            .collect();
        let mut qs = flow.plan(&wanted);
        // plan() 按「这题能补几个槽位」排序（补得多排前）；对客户来说顺序该按重要性来，
        // 「这里是做什么用的」永远第一问。筛选归 plan，展示顺序归这里。
        qs.sort_by_key(|q| q.priority);
        if !qs.is_empty() {
            println!("\n需求还缺这几项，建议先问客户（一次不超过 3 题）：");
            for q in qs {
                let opts: Vec<String> = q
                    .options
                    .iter()
                    .map(|o| o.label.clone())
                    .collect();
                if opts.is_empty() {
                    // 人数这题要当场把折算关系说清楚，否则客户会以为「400 人」就是要买 400 个终端
                    if q.id == "q_people" {
                        let aps: u32 = demand
                            .lines
                            .iter()
                            .filter(|l| l.class.as_deref() == Some("ap"))
                            .map(|l| l.qty)
                            .sum();
                        if aps > 0 {
                            println!(
                                "  · {}（答 400 人、这份方案 {} 台 AP → 每台按 {} 个终端算）",
                                q.text,
                                aps,
                                (400 + aps - 1) / aps
                            );
                            continue;
                        }
                    }
                    println!("  · {}", q.text);
                } else {
                    println!("  · {}  可选：{}", q.text, opts.join(" / "));
                }
            }
        }
    }

    let subs = ictwb_ingest::plan::load_substitutions(&db);
    // 案例库现在唯一的来源是 golden 评测集，默认拿它做参考等于把答案贴在考场上。
    // 所以默认排掉，要看历史裁定得显式开开关（D-446）。
    let want_golden = std::env::args().any(|a| a == "--use-golden-cases");
    let cases = if want_golden {
        load_cases(&db)
    } else {
        load_cases_excluding(&db, "golden案例集")
    };
    if !subs.is_empty() {
        println!("替代表 {} 个原型号", subs.len());
    }
    let (triages, sets, notices) =
        plan_all_tiers_full(&demand, &cands, &cfg, &known, Some(&subs), &cases);

    for (i, t) in triages.iter().enumerate() {
        let l = &demand.lines[i];
        println!(
            "· {}（要 {} 台）→ 淘汰 {} / 证据不足 {} / 可选 {}",
            l.label,
            l.qty,
            t.blocked,
            t.unsure.len(),
            t.ok.len()
        );
        if t.ok.is_empty() {
            if let Some((c, why)) = t.unsure.first() {
                println!("    最接近的是 {}，但 {}", c.sku, why.join("；"));
            }
        }
    }
    println!();

    if !notices.is_empty() {
        println!("规则情况：");
        for n in &notices {
            println!("  - {n}");
        }
        println!();
    }

    let mut sigs = Vec::new();
    for set in &sets {
        println!("--- {}档 ---", set.tier.label());
        if !set.is_complete() {
            // 缺层就是缺层，不许用别的东西顶（R-09）
            println!("  不可交付：缺 {}", set.missing.join(" / "));
            continue;
        }
        let lines = set.delivery_lines();
        let tot = totals(&lines);
        let mut blocked = false;

        // PoE 预算跨层校验：供给 = 各台交换机的 PoE 预算 × 台数；需求 = 需求侧声明的受电总功率。
        // 取不到就不放行（POWER_UNKNOWN），不默认当作够用。
        // 只有整单里有交换机层，才谈「谁给谁供电」。
        // 单层需求（只要 AP、只要交换机）不做这条：客户没要供电设备，硬按整网判
        // 会把一份局部选型打成不可交付——那不是严谨，是把范围搞错了。
        let has_switch_layer = demand
            .lines
            .iter()
            .any(|l| l.class.as_deref() == Some("switch") || l.class.as_deref() == Some("chassis"));
        if let Some(load) = demand.poe_load_w.filter(|_| has_switch_layer) {
            let mut supply = 0.0;
            let mut known = true;
            for r in &set.rows {
                if let Some(w) = r.cand.supply.get("poe_budget_w") {
                    supply += w * r.qty as f64;
                } else if r.cand.supply.contains_key("poe") {
                    // 会 PoE 但预算没写：算不出来，按未知处理
                    known = false;
                }
            }
            let f = check_poe_budget(if known { Some(supply) } else { None }, Some(load));
            match f {
                Some(f) => {
                    println!("  [{}] {}：{}", f.code, if f.severity == ictwb_consistency::Severity::Block { "拦" } else { "提示" }, f.detail);
                    if f.severity == ictwb_consistency::Severity::Block {
                        blocked = true;
                    }
                }
                None => println!("  PoE 预算够：需求 {load} W ≤ 供给 {supply} W"),
            }
        }
        // 单口 PoE 能力：大功率 AP 挂在只给 15W 的口上，整机预算再够也是起不来
        {
            let max_pd = set
                .rows
                .iter()
                .filter(|r| r.cand.cls.as_deref() == Some("ap"))
                .filter_map(|r| r.cand.supply.get("poe_in_w").copied())
                .fold(None::<f64>, |m, v| Some(m.map_or(v, |x: f64| x.max(v))));
            let min_port = set
                .rows
                .iter()
                .filter(|r| matches!(r.cand.cls.as_deref(), Some("switch") | Some("chassis")))
                .filter_map(|r| r.cand.supply.get("poe_port_w").copied())
                .fold(None::<f64>, |m, v| Some(m.map_or(v, |x: f64| x.min(v))));
            if max_pd.is_some() {
                if let Some(f) = check_poe_port(min_port, max_pd) {
                    println!(
                        "  [{}] {}：{}",
                        f.code,
                        if f.severity == ictwb_consistency::Severity::Block { "拦" } else { "提示" },
                        f.detail
                    );
                    if f.severity == ictwb_consistency::Severity::Block {
                        blocked = true;
                    }
                }
            }
        }

        // 端口账：标称电口数不等于能给下游用的口数（上联要占口）
        {
            let sw = set
                .rows
                .iter()
                .find(|r| matches!(r.cand.cls.as_deref(), Some("switch") | Some("chassis")));
            let downstream: u32 = set
                .rows
                .iter()
                .filter(|r| matches!(r.cand.cls.as_deref(), Some("ap") | Some("camera")))
                .map(|r| r.qty)
                .sum();
            if let Some(sw) = sw {
                if downstream > 0 {
                    let copper = sw.cand.supply.get("copper_ports").copied();
                    if let Some(f) = check_port_capacity(copper, sw.qty, 1, downstream) {
                        println!(
                            "  [{}] {}：{}",
                            f.code,
                            if f.severity == ictwb_consistency::Severity::Block { "拦" } else { "提示" },
                            f.detail
                        );
                        if f.severity == ictwb_consistency::Severity::Block {
                            blocked = true;
                        }
                    }
                }
            }
        }

        let devs: Vec<Deviation> = set
            .rows
            .iter()
            .filter_map(|r| {
                let x = r.headroom?;
                if x <= 1.2 {
                    return None;
                }
                Some(Deviation {
                    item: format!("{} 能力富余", r.label),
                    direction: Direction::Above,
                    magnitude: format!("约 {:.1} 倍需求", x),
                    basis: format!("综合分 {:.1}", r.score),
                    impact: "预算偏高，能力有余量".into(),
                    needs_human: false,
                })
            })
            .collect();
        // 自洽没过就不导出——UI 侧也没有绕过的口子（R-07 / D-430）
        let rows = match export_rows(&lines, &devs, !blocked) {
            Ok(r) => r,
            Err(e) => {
                println!("  不可交付（自洽校验未过）：{e:?}");
                continue;
            }
        };
        for r in &rows {
            println!("  {}", r.join(","));
        }
        for row in &set.rows {
            if let Some(n) = &row.note {
                println!("  [替代] {n}");
            }
        }
        println!("  合计单价 {:.2} / 合计成本 {:.2}", tot.price, tot.cost);
        sigs.push((set.tier.label(), set.signature()));
        if let Some(p) = &out_prefix {
            let path = format!("{p}-{}.csv", set.tier.key());
            let csv = rows.iter().map(|r| r.join(",")).collect::<Vec<_>>().join("\n");
            std::fs::write(&path, csv.as_bytes()).expect("写 CSV 失败");
            println!("  已写出 {path}");
        }
    }

    // 三档实际是不是三套——同单就要说（D-429 TIER_IDENTICAL）
    let uniq: std::collections::BTreeSet<&str> = sigs.iter().map(|(_, s)| s.as_str()).collect();
    if uniq.len() < sigs.len() {
        println!("\n注意：{} 套签名里有重复——库内合规型号不足以撑开三档。这是数据缺口，不是三档做好了。", sigs.len());
        for (t, s) in &sigs {
            println!("  {t}: {s}");
        }
    }

    // 校验清单：做了什么、没做什么，都摆在明面上。
    // 只写「未做」会让人以为做了的也没做；只写「已做」又会掩盖缺口。
    println!("\n**自洽校验执行情况**");
    println!("  已做：");
    println!("    · 必要子件与角色（组合型整机聚合、孤儿件识别）");
    println!("    · 端口数（电口 ≥ 需求）与机箱槽位/板卡端口");
    println!("    · PoE 整网预算（Σ受电 ≤ Σ预算）");
    println!("    · PoE 单口能力（单台要多少 vs 单口给多少）");
    println!("    · 品类准入（品类不符淘汰、判不出品类进待确认池）");
    println!("  未做（命中任一，方案不能当成品交付）：");
    println!("    · 上联链路与光模块配对（端口数够 ≠ 接得上）");
    println!("    · 授权 / License 齐套");
    println!("    · 机框电源侧冗余（D-228 默认不要求冗余，故未判）");
    println!("    · 管理网 / 无线控制器纳管可达性");
    println!("    · CAPWAP 隧道与漫游");
}
