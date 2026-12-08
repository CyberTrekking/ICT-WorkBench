//! 端到端配单演示：需求 → 硬约束淘汰 → 打分排序 → 三档 → 交付表。
//!
//! 这是**第一次把六层串起来跑真数据**的入口，用 `.local/ictwb.db` 里的 537 个型号
//! 与已落库的参数（D-425 的 607 行）+ 角色分类（D-431 前一步 apply_roles）。
//!
//! 口径（与各层一致，不另起一套）：
//! - 硬约束只由 `match::judge` 判；**证据不足不淘汰**（D-105），单列进「待确认」；
//! - 排序只由 `scoring`，星标只 tie-break；
//! - 三档只由 `tier::compare`，同一硬约束集合，不放宽；
//! - 导出前过 `delivery`：自洽没过不许导；偏离六要素不全不许导。
//!
//! 用法：
//! `cargo run -p ictwb-ingest --bin plan_demo -- --db .local/ictwb.db [--demand d.json] [--out out.csv]`

use std::collections::BTreeMap;
use std::path::PathBuf;

use ictwb_delivery::{export_rows, totals, Deviation, Direction, Line};
use ictwb_match::{judge_all, Fact, Kind, Requirement};
use ictwb_scoring::{order, score, Config, Expectation, Input, Supply};
use ictwb_tier::{compare, Pick, Tier};

fn arg(flag: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
}

/// `schema::Grade` 与 `evidence::Grade` 目前是两个独立枚举（同一套语义两份定义）。
/// demo 里做显式转换，不做隐式 `as`——枚举顺序变动时应当编译失败而不是静默错位。
fn to_evidence(g: ictwb_schema::Grade) -> ictwb_evidence::Grade {
    match g {
        ictwb_schema::Grade::E0 => ictwb_evidence::Grade::E0,
        ictwb_schema::Grade::E1 => ictwb_evidence::Grade::E1,
        ictwb_schema::Grade::E1s => ictwb_evidence::Grade::E1s,
        ictwb_schema::Grade::E2 => ictwb_evidence::Grade::E2,
        ictwb_schema::Grade::E3 => ictwb_evidence::Grade::E3,
    }
}

fn grade_of(s: &str) -> ictwb_schema::Grade {
    match s {
        "E0" => ictwb_schema::Grade::E0,
        "E1" => ictwb_schema::Grade::E1,
        "E1-s" | "E1s" => ictwb_schema::Grade::E1s,
        "E2" => ictwb_schema::Grade::E2,
        _ => ictwb_schema::Grade::E3,
    }
}

#[derive(Clone)]
struct Cand {
    sku: String,
    /// 设备品类（`device-class.tsv` 给的）；`None` = 判不出（不猜，D-415）
    cls: Option<String>,
    price: f64,
    cost: f64,
    grade: ictwb_schema::Grade,
    supply: Supply,
    facts: Vec<Fact>,
    review: Vec<String>,
}

/// 需求文件：`{"title":..,"hard":[{"slot":..,"at_least":n|"at_most":n|"present":true}],
/// "expect":[{"slot":..,"demand":n}]}`
struct Demand {
    title: String,
    /// 要配的是什么设备（switch / gateway / ap / ac / bridge / chassis / board / engine）。
    /// 不填则不按品类过滤——但那样「8 口路由器」会顶掉「8 口交换机」，只在明确的
    /// 单品类选型里才该这么做。
    class: Option<String>,
    hard: Vec<Requirement>,
    expect: Vec<Expectation>,
}

fn parse_demand(text: &str) -> Result<Demand, String> {
    let v: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let title = v.get("title").and_then(|x| x.as_str()).unwrap_or("未命名需求").to_string();
    let class = v.get("class").and_then(|x| x.as_str()).map(String::from);
    let mut hard = Vec::new();
    for item in v.get("hard").and_then(|x| x.as_array()).cloned().unwrap_or_default() {
        let slot = item.get("slot").and_then(|x| x.as_str()).ok_or("hard 项缺 slot")?.to_string();
        let kind = if let Some(n) = item.get("at_least").and_then(|x| x.as_f64()) {
            Kind::AtLeast(n)
        } else if let Some(n) = item.get("at_most").and_then(|x| x.as_f64()) {
            Kind::AtMost(n)
        } else if item.get("present").and_then(|x| x.as_bool()).unwrap_or(false) {
            Kind::Present
        } else {
            return Err(format!("hard 项 {slot} 没有可识别的比较方式"));
        };
        hard.push(Requirement { slot, kind });
    }
    let mut expect = Vec::new();
    for item in v.get("expect").and_then(|x| x.as_array()).cloned().unwrap_or_default() {
        let slot = item.get("slot").and_then(|x| x.as_str()).ok_or("expect 项缺 slot")?.to_string();
        let demand = item.get("demand").and_then(|x| x.as_f64()).unwrap_or(0.0);
        expect.push(Expectation::new(&slot, demand));
    }
    Ok(Demand { title, class, hard, expect })
}

/// 引擎拿不到需求文件时用的两条内置样例（都不是真实型号，只是参数组合）。
fn demo_demands() -> Vec<Demand> {
    vec![
        Demand {
            title: "24 口全 PoE 接入（办公区）".into(),
            class: Some("switch".into()),
            hard: vec![
                Requirement { slot: "copper_ports".into(), kind: Kind::AtLeast(24.0) },
                Requirement { slot: "poe".into(), kind: Kind::AtLeast(24.0) },
            ],
            expect: vec![
                Expectation::new("copper_ports", 24.0),
                Expectation::new("poe", 24.0),
                Expectation::new("poe_budget_w", 370.0),
            ],
        },
        Demand {
            title: "8 口小场景接入（前台 / 小店）".into(),
            class: Some("switch".into()),
            hard: vec![Requirement { slot: "copper_ports".into(), kind: Kind::AtLeast(8.0) }],
            expect: vec![
                Expectation::new("copper_ports", 8.0),
                Expectation::new("poe", 4.0),
            ],
        },
    ]
}

/// 读品类旁表（`scripts/gen_device_class.py` 产出）。不放进库：它含真实型号，
/// 属本地数据（R-18），而且随时可由 dump 重新生成，没有落库的必要。
fn load_class(path: &str) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    let Ok(text) = std::fs::read_to_string(path) else {
        eprintln!("品类表读不到：{path}（不按品类过滤，仅按参数配）");
        return m;
    };
    for line in text.lines().skip(1) {
        let mut it = line.split('\t');
        if let (Some(model), Some(cls)) = (it.next(), it.next()) {
            m.insert(model.to_string(), cls.to_string());
        }
    }
    m
}

fn load(db: &ictwb_db::Db, classes: &BTreeMap<String, String>) -> Vec<Cand> {
    let conn = db.connection();
    let mut stmt = conn
        .prepare("SELECT sku_id, price, COALESCE(cost, price) FROM sku WHERE role = 'finished'")
        .expect("读 sku");
    let base: Vec<(String, f64, f64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .expect("query sku")
        .filter_map(Result::ok)
        .collect();

    let mut pstmt = conn
        .prepare(
            "SELECT sku_model, slot_id, norm_value, evidence_grade, verified, manual_entry
             FROM sku_param WHERE slot_id IS NOT NULL AND norm_value IS NOT NULL",
        )
        .expect("读 sku_param");
    let mut params: BTreeMap<String, Vec<(String, f64, ictwb_schema::Grade, bool, bool)>> =
        BTreeMap::new();
    for r in pstmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
            ))
        })
        .expect("query param")
        .filter_map(Result::ok)
    {
        if let Ok(val) = r.2.trim().parse::<f64>() {
            params.entry(r.0).or_default().push((r.1, val, grade_of(&r.3), r.4 != 0, r.5 != 0));
        }
    }

    base.into_iter()
        .map(|(sku, price, cost)| {
            let rows = params.remove(&sku).unwrap_or_default();
            let mut supply = Supply::new();
            let mut facts = Vec::new();
            let mut worst = ictwb_schema::Grade::E0;
            for (slot, val, grade, verified, manual) in rows {
                supply.entry(slot.clone()).or_insert(val);
                if grade > worst {
                    worst = grade;
                }
                facts.push(Fact { slot, value: Some(val), tier: None, grade: to_evidence(grade), manual_entry: manual, verified });
            }
            let cls = classes.get(&sku).cloned();
            Cand { sku, cls, price, cost, grade: worst, supply, facts, review: Vec::new() }
        })
        .collect()
}

fn headroom(expect: &[Expectation], supply: &Supply) -> Option<f64> {
    let mut min: Option<f64> = None;
    for e in expect {
        if e.demand <= 0.0 {
            continue;
        }
        let s = *supply.get(&e.slot)?;
        let h = s / e.demand;
        min = Some(min.map_or(h, |m: f64| m.min(h)));
    }
    min
}

struct Triage {
    /// 硬约束全部满足，可以进三档
    ok: Vec<Cand>,
    /// 没被淘汰、但有关键项证据不足——**不进方案**，进补数据队列
    unsure: Vec<Cand>,
    /// 被可淘汰证据否掉
    blocked: usize,
}

/// 分流：满足 / 证据不足 / 淘汰。
///
/// **证据不足不许进方案**，这是本函数最容易写错的地方：D-105 只说「不能当不满足淘汰」，
/// 但把它放行就会被最便宜、什么数据都没有的型号拿下经济档——比淘汰更糟。
/// 正确去处是补数据队列（D-411「需求用到的参数必须有值」）。
fn triage(d: &Demand, cands: Vec<Cand>) -> Triage {
    let mut ok = Vec::new();
    let mut unsure = Vec::new();
    let mut blocked = 0;
    for mut c in cands {
        // 品类先判：端口数对得上但东西不对（路由器顶交换机、AP 顶接入），
        // 比参数差一点还难发现，所以放在最前面。
        let mut class_note = None;
        if let Some(want) = &d.class {
            match c.cls.as_deref() {
                Some(have) if have == want => {}
                Some(have) => {
                    c.review = vec![format!("品类是 {have}，不是 {want}")];
                    blocked += 1;
                    continue;
                }
                None => class_note = Some(format!("品类未定（需求要 {want}）")),
            }
        }
        let j = judge_all(&d.hard, &c.facts);
        if j.is_blocked() {
            blocked += 1;
            continue;
        }
        let mut notes: Vec<String> =
            j.needs_review.iter().map(|(s, u)| format!("{s}: {}", describe(u))).collect();
        if let Some(n) = class_note {
            notes.push(n);
        }
        if notes.is_empty() {
            ok.push(c);
        } else {
            c.review = notes;
            unsure.push(c);
        }
    }
    Triage { ok, unsure, blocked }
}

fn run(d: &Demand, cands: Vec<Cand>, cfg: &Config) -> (Triage, Vec<(Tier, Cand, f64, Option<f64>)>) {
    let t = triage(d, cands);
    let max_price = t.ok.iter().map(|c| c.price).fold(0.0_f64, f64::max);

    // 打分（只排不淘汰）
    let mut scored: Vec<(Cand, f64, Option<f64>)> = t
        .ok
        .iter()
        .map(|c| {
            let c = c.clone();
            let inp = Input {
                expect: &d.expect,
                supply: &c.supply,
                price: c.price,
                max_price,
                grade: c.grade,
                alt_cost: 0.0,
                weak_match: 0.0,
            };
            (c.clone(), score(&inp, cfg).total, headroom(&d.expect, &c.supply))
        })
        .collect();
    scored.sort_by(|a, b| {
        order(&(a.0.sku.clone(), dummy(a.1), false), &(b.0.sku.clone(), dummy(b.1), false))
    });

    // 三档各取第一名：同一合规集合，只换排序键（不放宽硬约束）
    let mut out = Vec::new();
    for tier in [Tier::Economy, Tier::Balanced, Tier::Performance] {
        let mut refs: Vec<&(Cand, f64, Option<f64>)> = scored.iter().collect();
        refs.sort_by(|a, b| {
            let pa = Pick::new(&a.0.sku, a.1, a.0.price, a.2);
            let pb = Pick::new(&b.0.sku, b.1, b.0.price, b.2);
            compare(tier, &pa, &pb).then_with(|| a.0.sku.cmp(&b.0.sku))
        });
        if let Some(best) = refs.first() {
            out.push((tier, best.0.clone(), best.1, best.2));
        }
    }
    (t, out)
}

fn dummy(v: f64) -> ictwb_scoring::Score {
    ictwb_scoring::Score { total: v, terms: vec![], unmet: vec![], over: vec![] }
}

fn describe(u: &ictwb_match::Unknown) -> String {
    match u {
        ictwb_match::Unknown::Missing => "官网没写这个参数".into(),
        ictwb_match::Unknown::NoValue => "有参数行但没有可用值".into(),
        ictwb_match::Unknown::NoVeto { grade } => format!("证据 {} 无淘汰权，须人工确认", grade.as_str()),
        ictwb_match::Unknown::NoTier => "有值但没有速率档".into(),
        ictwb_match::Unknown::Unregistered => "该槽位还没编号，不参与判定".into(),
    }
}

fn main() {
    let db_path = arg("--db").unwrap_or_else(|| ".local/ictwb.db".into());
    let registry =
        ictwb_registry::Registry::load(PathBuf::from("core/registry/slot-registry.yaml")).expect("登记表");
    let db = ictwb_db::Db::open(&db_path, &registry.to_schema()).expect("开库失败");
    let cfg = Config::default();

    let demands = match arg("--demand") {
        Some(p) => vec![parse_demand(&std::fs::read_to_string(&p).expect("需求文件读不到")).expect("需求格式错")],
        None => demo_demands(),
    };
    let out_path = arg("--out");
    let classes = load_class(&arg("--class-file").unwrap_or_else(|| ".local/device-class.tsv".into()));

    for d in &demands {
        let cands = load(&db, &classes);
        let total_finished = cands.len();
        let (t, picked) = run(d, cands, &cfg);
        println!("=== {} ===", d.title);
        println!(
            "成品候选 {total_finished} 个 → 硬约束淘汰 {} / 证据不足 {} / 可判定 {}",
            t.blocked,
            t.unsure.len(),
            t.ok.len()
        );

        if t.ok.is_empty() {
            if t.unsure.is_empty() {
                println!("没有候选满足硬约束——这是能力缺口，不是「没有需求」。");
            } else {
                // 有产品但没数据：这是补参队列，不是「配不出来」。两者必须分开说。
                println!("{} 个型号可能是对的，但关键参数官网没写，无法判定（D-411：需求用到的必须有值）：", t.unsure.len());
                for c in t.unsure.iter().take(5) {
                    println!("   - {}（{}）", c.sku, c.review.join("；"));
                }
                println!("   处置：进补参队列补数据后重跑，不做猜测（D-415）。");
            }
            println!();
            continue;
        }

        let mut lines = Vec::new();
        let mut devs = Vec::new();
        for (tier, c, s, h) in &picked {
            let mut l = Line::new(&c.sku, 1, c.price, c.cost, c.grade);
            l.layer = Some(format!("{}档", tier.label()));
            l.source = Some("报价单 + 官网参数".into());
            lines.push(l);
            if let Some(x) = h {
                if *x > 1.2 {
                    devs.push(Deviation {
                        item: format!("{}档能力富余", tier.label()),
                        direction: Direction::Above,
                        magnitude: format!("约 {:.1} 倍需求", x),
                        basis: format!("综合分 {s:.1}"),
                        impact: "预算偏高，能力有余量".into(),
                        needs_human: false,
                    });
                }
            }
        }
        let tot = totals(&lines);
        let rows = export_rows(&lines, &devs, true).expect("这组输入应当可导出");
        let csv = rows.iter().map(|r| r.join(",")).collect::<Vec<_>>().join("\n");
        println!("{csv}");
        println!("合计单价 {:.2} / 合计成本 {:.2}", tot.price, tot.cost);
        for (tier, c, s, h) in &picked {
            println!(
                "  {}档 → {} | 综合分 {:.1} | 单价 {:.0} | 证据 {} | 富余 {}",
                tier.label(),
                c.sku,
                s,
                c.price,
                c.grade.as_str(),
                h.map(|x| format!("{x:.2}x")).unwrap_or_else(|| "未知".into())
            );
        }

        // 三档撞成同一个型号要明说：那是「这个需求只有一种解法」，不是三档做好了（D-429 TIER_IDENTICAL）
        let sig: Vec<String> = picked.iter().map(|(tier, c, _, _)| format!("{}={}", tier.key(), c.sku)).collect();
        let uniq: std::collections::BTreeSet<&str> = picked.iter().map(|(_, c, _, _)| c.sku.as_str()).collect();
        if uniq.len() < picked.len() {
            println!("  注意：{uniq_count} 种型号撑起三档（{sig_join}）——当前 strain 内只有这些合规可选，非三档失效", uniq_count = uniq.len(), sig_join = sig.join(" / "));
        }

        if let Some(p) = &out_path {
            std::fs::write(p, csv.as_bytes()).expect("写出 CSV 失败");
            println!("已写出 {p}");
        }
        println!();
    }
}
