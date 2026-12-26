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

use ictwb_consistency::{check_poe_budget, check_poe_port};
use ictwb_delivery::{
    append_export_audit, clear_stale_exports, deviation_note, export_paths, export_rows, export_rows_for,
    out_of_scope_extra_rows, plan_fingerprint, rollback_export_files, rows_to_csv, totals, validate_external_rows, write_export_file,
    Conformity, Deviation, Direction, ExportAuditRecord, ExportError, ExportView, FINGERPRINT_KIND_PLAN, GapDisposition, PriceNature,
};
use ictwb_ingest::plan::{
    apply_gateway_capacity, count_cases, decide_gateways, economy_cost_tolerance, has_poe_supply,
    is_optical_family, load_candidates,
    load_cases, load_cases_excluding, load_class, optical_filtered_count, parse_demand, pd_watts, plan_all_tiers_full,
    poe_layer_rows, pinned_no_poe_note, row_substituted, Cand, Demand, GatewayNeed, LineSpec,
};
use ictwb_match::{Kind, Requirement};
use ictwb_scoring::{Config, Expectation};

fn arg(flag: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
}

fn line(label: &str, class: &str, qty: u32, hard: Vec<Requirement>, expect: Vec<Expectation>) -> LineSpec {
    LineSpec {
        auto_added: false,
        label: label.into(),
        class: Some(class.into()),
        qty,
        hard,
        expect,
        models: Vec::new(),
        need_poe_budget: false,
        layer: None,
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
        optical_ok: false,
        legacy_ethernet: false,
            uplink_ports_reserved: None,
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

/// 证据不足的原因，按「哪个槽位缺、缺几台」汇总成人话。
///
/// 和 `nearest` 是一对：`nearest` 管「参数不够」，这里管「压根没这个参数」。
/// 前者该改需求，后者该补数据——说反了会让人白折腾一圈。
fn evidence_gaps(line: &LineSpec, cands: &[Cand]) -> Vec<String> {
    let zero_slots = zero_positive_selected_hard(line, cands);
    let mut by_slot: std::collections::BTreeMap<String, (usize, Vec<String>)> =
        std::collections::BTreeMap::new();
    let mut total = 0usize;
    for c in cands {
        if let (Some(w), Some(h)) = (&line.class, &c.cls) {
            if w != h {
                continue;
            }
        } else if line.class.is_some() {
            continue;
        }
        let j = ictwb_match::judge_all(&line.hard, &c.facts);
        if !j.blocked.is_empty() || j.needs_review.is_empty() {
            continue;
        }
        total += 1;
        for (slot, _) in &j.needs_review {
            let e = by_slot.entry(slot.clone()).or_insert((0, Vec::new()));
            e.0 += 1;
            if e.1.len() < 3 {
                e.1.push(c.sku.clone());
            }
        }
    }
    let mut out = Vec::new();
    for (slot, (n, samples)) in by_slot {
        let label = ictwb_ingest::plan::slot_label(&slot);
        let msg = if zero_slots.iter().any(|(s, _)| s == &slot) {
            // D-901 R-30 第二轮 B2：官网可能有原文（「固化 / 内置 / 有值」等），但硬约束只认
            // 明确「支持」，不能把这类槽位一律说成「官网没写或还没抓」。
            format!(
                "本层有 {total} 台因缺参没参与比较，其中 {n} 台缺「{label}」（例：{}）——库内暂无明确支持该参数的机型，不是官网没抓（详见下方说明）",
                samples.join("、")
            )
        } else {
            format!(
                // review 281 必修①：原来写「同品类 {total} 台里有 {n} 台缺」——total 是**本层因缺参
                // 没参与比较**的台数，不是品类总台数（库里 26 台网关，17 台有值），读起来像全品类都缺。
                "本层有 {total} 台因缺参没参与比较，其中 {n} 台缺「{label}」（例：{}）——官网没写或还没抓，补上再配",
                samples.join("、")
            )
        };
        out.push(msg);
    }
    out.truncate(3);
    out
}

/// D-901 R-30 第二轮 B2：找出「本层没有任何候选明确满足」的选定硬约束（含库内全 0、
/// 或本层品类无正例、或官网原文被硬 bool 严格规则判成非明确支持）。
fn zero_positive_selected_hard(line: &LineSpec, cands: &[Cand]) -> Vec<(String, f64)> {
    let mut out = Vec::new();
    for r in &line.hard {
        if ictwb_ingest::selected_constraints::label(&r.slot).is_none() {
            continue;
        }
        let Kind::AtLeast(need) = r.kind else { continue };
        if need <= 0.0 {
            continue;
        }
        let mut best = f64::NEG_INFINITY;
        for c in cands {
            match (&line.class, &c.cls) {
                (Some(w), Some(h)) if w == h => {}
                _ => continue,
            }
            if let Some(v) = c.supply.get(&r.slot).copied() {
                if v > best {
                    best = v;
                }
            }
        }
        if !(best >= need - 1e-9) {
            out.push((r.slot.clone(), need));
        }
    }
    out
}

/// 差得最少的几台：只统计「被硬约束否掉」的（证据不足的另有出口），
/// 差超过 3 项的不算「接近」，列出来只会干扰判断。
///
/// 排序**不能按价格**：第一版就踩了——「1392Gbps 的汇聚」筛空后，
/// 排在最前的是 42 元的 5 口小交换机（差 2 项、最便宜），等于把最没用的推荐摆在第一位。
/// 按「差几项 → 差距多大（缺额/需求的比例）」排，缺一半和缺一千倍不是一回事。
/// 返回（候选, 人话差异, **被卡的槽位 id**, 差多远）。
///
/// round 443（P2-442-1）：槽位 id 必须单独带出来。442 的归因句是拿「差异文案里有没有『端口合计』」
/// 认 port_budget 的——那四个字是 bin 侧 `slot_cn` 拼的显示词，等于让 core 的业务判断去吃 UI 文案，
/// 下次谁改文案，归因就静默消失，783 条用例一条都不会红。
fn nearest<'a>(line: &LineSpec, cands: &'a [Cand]) -> Vec<(&'a Cand, Vec<String>, Vec<String>, f64)> {
    let mut v: Vec<(&'a Cand, Vec<String>, Vec<String>, f64)> = cands
        .iter()
        .filter(|c| match (&line.class, &c.cls) {
            (Some(w), Some(h)) => w == h,
            (Some(_), None) => false,
            _ => true,
        })
        .filter_map(|c| {
            let j = ictwb_match::judge_all(&line.hard, &c.facts);
            if j.blocked.is_empty() || j.blocked.len() > 3 {
                return None;
            }
            let mut worst = 0.0_f64;
            for (_, vio) in &j.blocked {
                worst = worst.max(gap_ratio(vio));
            }
            Some((
                c,
                j.blocked.iter().map(|(s, v)| slot_diff(s, v)).collect(),
                j.blocked.iter().map(|(s, _)| s.to_string()).collect(),
                worst,
            ))
        })
        .collect();
    v.sort_by(|a, b| {
        a.1.len()
            .cmp(&b.1.len())
            // 元组加了槽位 id，「差多远」从下标 2 挪到 3——改元组别忘了这里。
            .then(a.3.partial_cmp(&b.3).unwrap_or(std::cmp::Ordering::Equal))
            .then(a.0.price.partial_cmp(&b.0.price).unwrap_or(std::cmp::Ordering::Equal))
    });
    v.truncate(3);
    v
}

/// 差多远：缺额相对需求的比例。`Below` 差 1 倍就是 0.5，差 1000 倍接近 1。
fn gap_ratio(v: &ictwb_match::Violation) -> f64 {
    match v {
        ictwb_match::Violation::Below { have, need } if *need > 0.0 => {
            ((need - have) / need).max(0.0)
        }
        ictwb_match::Violation::Above { have, limit } if *limit > 0.0 => {
            ((have - limit) / limit).max(0.0)
        }
        _ => 1.0,
    }
}

/// 数值按人看的方式打：1392.6400146484375 该写成 1392.64，0.75 就是 0.75。
fn num(v: f64) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() { "0".into() } else { s.to_string() }
}

/// 槽位名翻成人话——结果页给客户看，不能直接甩 `switch_capacity_gbps`。
fn slot_cn(s: &str) -> &str {
    match s {
        "copper_ports" => "电口数",
        "fiber_ports" => "光口数",
        "fiber_10g_ports" => "万兆光口数",
        "switch_capacity_gbps" => "交换容量(Gbps)",
        "forwarding_mpps" => "包转发率(Mpps)",
        "poe_budget_w" => "PoE 总功率(W)",
        "poe_port_w" => "单口 PoE(W)",
        "poe" => "PoE 供电",
        "layer3" => "三层能力",
        "uplink_speed" => "上联口速率",
        "uplink_media" => "上联介质",
        "mesh_managed_devices" => "最大可管理设备数量",
        "ap_capacity" => "带机量",
        // review 286 P3：汇总行改中文了，逐台那行还在甩槽位名，两行并排不一致。
        "client_capacity" => "推荐整机带终端数",
        // round 442：这张表漏了联合账槽位，结果页直接甩 `port_budget`——也正因为这样，
        // 「复用口插不下」的归因一直挂不上去（判断句是找「端口合计」四个字）。
        "port_budget" => "端口合计（电+光）",
        other => ictwb_ingest::plan::slot_label(other),
    }
}

fn slot_diff(slot: &str, v: &ictwb_match::Violation) -> String {
    let n = slot_cn(slot);
    match v {
        ictwb_match::Violation::Below { have, need } => {
            format!("{n} 要 ≥{}，它只有 {}", num(*need), num(*have))
        }
        ictwb_match::Violation::Above { have, limit } => {
            format!("{n} 要 ≤{}，它是 {}", num(*limit), num(*have))
        }
        ictwb_match::Violation::TierBelow { .. } => format!("{n} 速率档不够"),
        ictwb_match::Violation::Absent => format!("{n} 明确写着不支持"),
    }
}

fn line_of<'a>(label: &str, d: &'a Demand) -> &'a LineSpec {
    d.lines.iter().find(|l| l.label == label).expect("缺层必须能在需求里找到对应行")
}


/// D-570：把连接段打出来。**不可交付的单也打**——连接模型要报的「下联口不够」，
/// 恰恰出现在被 D-455 等更严的闸判死的单上；只在可交付时打印，等于它永远说不出话（round 217 审查）。
fn print_links(
    set: &ictwb_ingest::plan::PlanSet,
    reference_only: bool,
    demand: &Demand,
    cands: &[Cand],
    // 三档各调一次，同一条提醒不该在屏幕上出现三遍（review 273 建议④）。
    said: &mut std::collections::BTreeSet<String>,
) {
    let links = ictwb_ingest::link::build_links(set);
    if links.is_empty() {
        return;
    }
    // 判断「要不要标参考账」看的是**这档整体能不能交付**（`blocked` / 缺层），
    // 不是「各层齐不齐」——round 220 审查点的正是这类：层齐全但被 D-455 判死的单，
    // 才是最常出现「差 N 个」的地方，它反而没有任何标注。
    // review 259 建议①：这里改读 `is_deliverable`（结构完整 + 拓扑/按层闸同源），
    // 原来读 `is_complete()` 只看「每层有货」，layer 不够的单会被标成「连接：」正常账。
    if reference_only || !set.is_deliverable(demand, cands) {
        println!("  连接（本档不可交付，仅按已选机型算账）：");
    } else {
        println!("  连接：");
    }
    // round 319（review 310 旁的 P3）：某层没选出机型时，`build_links` 只拿**已选中**的行建边，
    // 于是「核心交换机」这层空着的时候，接线会打成「出口网关 → 接入交换机」——
    // 这条边现场根本不存在（接入层该挂在核心上）。缺层本身已经判了不可交付，
    // 但接线清单没有一句说明，客户照这条施工就接错了。这里把缺的那几层点出来，
    // 并声明下面的接线只是「把已选中的层连起来看账」。
    let mut unresolved: Vec<String> = Vec::new();
    for l in demand.lines.iter() {
        if !matches!(l.class.as_deref(), Some("switch") | Some("chassis")) {
            continue;
        }
        let got: u32 = set
            .rows
            .iter()
            .filter(|r| r.label == l.label)
            .map(|r| r.qty)
            .sum();
        if got == 0 && !unresolved.contains(&l.label) {
            unresolved.push(l.label.clone());
        }
    }
    if !unresolved.is_empty() {
        println!(
            "    · {} 这层没选出机型：下面的接线只把**已选中的层**连起来看账，缺的就是这一层——别照它施工",
            unresolved.join("、")
        );
    }
    // round 327（review 319 P3②）：上面那句只是「整体声明」，客户一眼看见的仍是那条
    // 「出口网关 → 接入交换机」的实在边。跨过了缺的那层，必须**就地**标出来，
    // 否则照清单施工就是接错。层位口径与 `build_links` / 网关账同一套。
    let rank_for = |label: &str| -> Option<u8> {
        let l = demand.lines.iter().find(|l| l.label == label)?;
        if matches!(l.class.as_deref(), Some("gateway") | Some("router")) {
            return Some(u8::MAX);
        }
        ictwb_ingest::plan::effective_layer(&l.label, l.layer.as_deref())
            .map(ictwb_ingest::plan::layer_rank)
    };
    let missing: Vec<(String, u8)> = unresolved
        .iter()
        .filter_map(|lbl| rank_for(lbl).map(|r| (lbl.clone(), r)))
        .collect();
    for l in ictwb_ingest::link::visible_links(&links) {
        let jumped: Vec<&str> = match (rank_for(&l.from), rank_for(&l.to)) {
            (Some(a), Some(b)) => missing
                .iter()
                .filter(|(_, r)| *r > b && *r < a)
                .map(|(s, _)| s.as_str())
                .collect(),
            _ => Vec::new(),
        };
        let mark = if jumped.is_empty() {
            String::new()
        } else {
            format!("（这条跨过了没选出的「{}」这层，暂挂）", jumped.join("、"))
        };
        println!(
            "    {} → {}（{} 个{}）{}",
            l.from, l.to, l.ports, l.port_kind, mark
        );
    }
    for msg in ictwb_ingest::link::check_links(set, &links) {
        if said.insert(msg.clone()) {
            println!("  {msg}");
        }
    }
    // round 321：上联**速率**账（D-455 只判「有没有通道」，判不了这一条是不是万兆）。
    for msg in ictwb_ingest::link::check_uplink_speed(set, &links) {
        if said.insert(msg.clone()) {
            println!("  {msg}");
        }
    }
    // 挂账「N 层共用一台网关」：网关自身也要算口，只在装不下时说。
    // review 275 必修②：写了 ≥2 台网关时，这套账只按第一台算（建边就只用 `gateways.first()`），
    // 18 个净口的两台网关会被报成「差 3 个」——真·假缺口。台数 > 1 时**不出缺口结论**，
    // 改由下面那句「只按第一台算、接法请人工确认」兜住。
    let gw_rows = set
        .rows
        .iter()
        .filter(|r| matches!(r.cand.cls.as_deref(), Some("gateway") | Some("router")))
        .count();
    if gw_rows <= 1 {
        // 库里最宽的网关净下联口（电口 + 光口 − 1 个上行），只用于改口「换网关有没有用」。
        // review 304 P2-1：这里原来按「电口 + 光口」取最宽，`downlink_per_unit` 也按含光口算，
        // 于是「换 11 个口那台就够」把 4 个光口算成了下联，换过去电口只剩 8（净 7）。统一取电口。
        let widest_gw = (ictwb_ingest::plan::gateway_widest_ports(&cands).0 - 1.0).max(0.0);
        for msg in
            ictwb_ingest::link::check_gateway_uplinks_with(&links, Some(widest_gw), gw_rows)
        {
            if said.insert(msg.clone()) {
                println!("  {msg}");
            }
        }
    }
    // review 274 建议②：网关这台连端口数都没登记时，上面那句「装得下」等于没算——
    // 一个口数都没有，账是空的。明说「算不出来」，不许静默当够。
    // 这也是「缺参误筛」的另一面：便宜的机型可能就因为这个参数缺着，连比较都没进。
    // review 276 建议②：缺参 / 净口 0 的检查要按**全部**网关行跑，不只第一条——
    // 客户写两台网关（一台主用一台备用）时，第二台缺参原来永远不报。
    // review 274 必修（P2 窄口）：净下联 = 0（有参数但只有 1 个口，上行占了）原来也静默——
    // `check_gateway_uplinks` 遇 `cap <= 0` 直接跳过，方案照出、连接行照写，物理上搭不起来。
    let mut seen_gw: std::collections::BTreeSet<String> = Default::default();
    for gw in set
        .rows
        .iter()
        .filter(|r| matches!(r.cand.cls.as_deref(), Some("gateway") | Some("router")))
    {
        if !seen_gw.insert(gw.label.clone()) {
            continue;
        }
        let down = downlink_total(&links, &gw.label);
        let has_ports = ["copper_ports", "fiber_ports", "fiber_10g_ports"]
            .iter()
            .any(|k| gw.cand.supply.contains_key(*k));
        // review 281 挂账（278 空转）：第二台网关在建边时就没进账，`down` 恒为 0，
        // 原来这里 `down < 1 → continue` 把它的「缺参」也一起跳过了——检查等于空转。
        // 现在：缺参不看 down（没数据就是没数据）；「净口 0」仍只在确实有下游时才有意义。
        if down < 1.0 && has_ports {
            continue;
        }
        let msg = if !has_ports {
            format!(
                "【连接】{} 这个型号没登记端口数（电口/光口都没有），下联口够不够算不出来——先补这台的口数参数，别再按「接得上」下单",
                gw.label
            )
        } else {
            let net = ictwb_ingest::link::downlink_per_unit(gw);
            if net > 0.0 {
                continue;
            }
            format!(
                "【连接】{} 只有 {:.0} 个口，扣掉 1 个上行后净下联 0 个——下面还要接 {down:.0} 台，这台插不下：换一台多口网关，或把下面几层改成串联 / 中间加一台交换机",
                gw.label,
                net + 1.0
            )
        };
        if said.insert(msg.clone()) {
            println!("  {msg}");
        }
    }
    // review 276 建议②的另一半：连接模型只按**第一台**网关建边（`build_links` 用 `gateways.first()`），
    // 客户写了第二台时它一条边都没有，端口自然永远不会被核。这层不是「没报」而是「没算」，
    // 明说，别让人以为第二台已经验过。
    if gw_rows > 1 {
        let msg = format!(
            "【连接】本单写了 {gw_rows} 台网关（出口/备用），连接账只按第一台算——其余台的端口没参与核算，接法（主备 / 双出口）请人工确认",
        );
        if said.insert(msg.clone()) {
            println!("  {msg}");
        }
    }
}

/// 网关这条边下面一共要接几台（所有以它为起点的边台数之和）。
fn downlink_total(links: &[ictwb_ingest::link::Link], label: &str) -> f64 {
    links
        .iter()
        .filter(|l| l.from == label && l.from_cls != "gateway_skip")
        .map(|l| l.ports)
        .sum()
}

/// 缺层原因：**只有这一套判断**，`detail` 只控制详略（首档展开逐台差项，后续档一行）。
///
/// round 252 必修（P2）：上一版把「首档详细版」和「后续档简版」写成了两段独立逻辑——
/// 首档按「品类未知 / 点名型号 / 型号为空」三分支走，后续档却直接用「品类池计数 + 最近邻」，
/// 于是点名型号不在库的单，后面会打出「117 台候选连差一点就够的都没有」：
/// 既和首档那句「点名了 X，不在库里」互相矛盾，那个 117 又是整个品类池、不是本层参与比较的池。
/// 现在两条路径共用这里，后续档也不说「见首档」——它自己就有理由。
/// round 438（P3-437-2）：缺层只报「没有」不给出路，客户只能干瞪眼。
/// 40G 是典型：库里只有 1 台带 2×40G，还得同时满足别的口数，十有八九配不出。
/// 这时直接算出「去掉 40G 要求能出哪台、多少钱」——40G 诉求多半是「将来要上」，
/// 客户要的是一个能先落地的型号，不是一句不可交付。
fn relief_without_40g(ln: &LineSpec, cands: &[Cand]) -> Option<(String, f64, f64)> {
    if !ln.hard.iter().any(|r| r.slot == "fiber_40g_ports") {
        return None;
    }
    let mut relaxed = ln.clone();
    relaxed.hard.retain(|r| r.slot != "fiber_40g_ports");
    let t = ictwb_ingest::plan::triage(&relaxed, cands);
    t.ok
        .iter()
        .min_by(|a, b| a.price.total_cmp(&b.price))
        .map(|c| (c.sku.clone(), c.price, c.cost))
}

fn explain_missing_layer(miss: &str, detail: bool, demand: &Demand, cands: &[Cand], gw: &GatewayNeed) {
    let Some(l) = demand.lines.iter().find(|l| &l.label == miss) else { return };
    // D-484：需求写的是库内根本没有的品类（GPON 光单元、监控摄像机这类外购设备）时，
    // 别说成「硬约束筛空」——那会让人去改参数、白折腾一圈。直接说清楚要外购。
    // review 298 P3：`fe_switch` / `media_converter` / `security` 是库内真有的品类（12 + 3 + 1 台），
    // 不在这个白名单里就会被当成「库里没有这个东西、要另行采购」。中文名走 `plan::cls_label`。
    let known = ["switch", "fe_switch", "ap", "gateway", "firewall", "chassis", "bridge", "ac", "board", "olt", "splitter", "onu", "optical_ap", "media_converter", "security", "cable"];
    if let Some(cls) = l.class.as_deref().filter(|c| !known.contains(c)) {
        println!(
            "    这层要的是「{}」品类，库里没有这个东西（当前只有交换机/AP/网关/机框/网桥/无线控制器/板卡，以及全光线的 OLT/分光器/ONU/光AP），属于要另行采购的物料，不是配单能给出来的",
            ictwb_ingest::plan::cls_label(cls)
        );
        return;
    }
    if !l.models.is_empty() {
        if detail {
            println!(
                "    这层点名了 {}：不在库里的话，写进替代表就能自动换掉（见 docs/替代关系怎么加.md），不用改代码",
                l.models.join(" / ")
            );
        } else {
            println!(
                "    本档这层同样：点名了 {}，库里配不出来（点名型号不在库，或替代表没自动替换）",
                l.models.join(" / ")
            );
        }
        return;
    }
    let ln = line_of(miss, demand);
    if detail {
        if let Some((sku, price, cost)) = relief_without_40g(ln, cands) {
            println!(
                "    ⚠ 这层写了 40G 光口，库里没有同时满足的机型：**去掉 40G 要求**就能出 {}（报价 {:.0} / 成本 {:.0} 元每台）。40G 若是将来要上，先按这台落地、40G 单独立项核；若要现在就上，只能外采或改机型池",
                sku, price, cost
            );
        }
    }
    let gaps = evidence_gaps(ln, cands);
    let near = nearest(ln, cands);
    if !detail {
        // 简版不是「另写一套」：它就是首档三种情况各自压缩成一句，一一对应。
        if !gaps.is_empty() {
            println!("    本档这层同样有 {} 处参数缺证据（补参后可能就够，明细见首档 ①）", gaps.len());
        }
        if let Some((c, diffs, _, _)) = near.first() {
            println!(
                "    本档这层同样不够：最接近的是 {}（差 {} 项：{}）；逐台明细在首档 ② 已列",
                c.sku,
                diffs.len(),
                diffs.first().cloned().unwrap_or_default()
            );
        }
        if gaps.is_empty() && near.is_empty() {
            println!("    本档这层同样空：同品类里既没有「差一点就够」的，也没有「数据不全」的（同首档结论）");
        }
        return;
    }
    // 「筛空了」这三个字本身就在误导：可能真是不够，也可能只是没数据。
    // 两种处境要做的事相反——一个改需求，一个补参数——所以先不下结论。
    println!("    这层没点名型号，先分清是「参数真的不够」还是「库里没这项数据」：");
    for (slot, need) in zero_positive_selected_hard(ln, cands) {
        let label = ictwb_ingest::plan::slot_label(&slot);
        println!(
            "      · 这层「{label}」库内暂无满足硬约束的机型（本层无明确支持，其他品类可能有；官网原文写「固化 / 内置 / 有值」等按硬约束只认明确“支持”的规则未计入；本单要 ≥{need:.0}）：按硬约束阻断，不是漏配；要么去掉这条要求或改需求，要么人工核实参数后再配"
        );
    }
    if !gaps.is_empty() {
        println!("      ① 数据不全（该补参数或人工核，**不要**去放宽需求）：");
        for g in &gaps {
            println!("      · {g}");
        }
    }
    let has_near = !near.is_empty();
    if has_near {
        println!("      ② 参数确实不够（这才是该放宽需求的那批）：");
        // 审查 283 建议①：**先把上限摆出来**。原来只说「差 1」，客户会以为补个参就好；
        // 实际上这层的登记上限可能就是 350，补到 351 根本补不出来——白跑一趟。
        if let Some((req, best)) = ln
            .hard
            .iter()
            .filter_map(|r| match r.kind {
                Kind::AtLeast(n) => {
                    let best = cands
                        .iter()
                        .filter(|c| c.cls.as_deref() == l.class.as_deref())
                        .filter_map(|c| c.supply.get(&r.slot).copied())
                        .fold(f64::NEG_INFINITY, f64::max);
                    (best.is_finite() && best + 1e-9 < n).then_some((r, best, n))
                }
                _ => None,
            })
            .max_by(|a, b| ((a.2 - a.1)).partial_cmp(&(b.2 - b.1)).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(r, best, _n)| (r.slot.clone(), best))
        {
            let need = ln
                .hard
                .iter()
                .find(|r| r.slot == req)
                .and_then(|r| match r.kind {
                    Kind::AtLeast(n) => Some(n),
                    _ => None,
                })
                .unwrap_or(0.0);
            let label = ictwb_ingest::plan::slot_label(&req);
            if zero_positive_selected_hard(ln, cands).iter().any(|(s, _)| s == &req) {
                // 上方已统一打印「库内暂无满足硬约束的机型」，不重复。
            } else if ictwb_ingest::selected_constraints::label(&req).is_some() {
                println!(
                    "      · 这层「{label}」库内暂无支持的机型（官网登记全为不支持 / 最高 {best:.0}，本单要 {need:.0}）：这条按硬约束阻断，不是漏配；要么去掉这条要求或改需求，要么等官网补型号 / 补参数"
                );
            } else {
                println!(
                    "      · 这层「{label}」官网登记的最高值就是 {best:.0}（本单要 {need:.0}）：补参补不到 {need:.0}，要么改需求，要么加第二台／换形态——补哪个字段走 `scripts/import_client_capacity.py`（官网「推荐整机带终端数」口径）"
                );
            }
        }
        for (c, diffs, slots, _) in near {
            // D-555（round 197 Q3）：整机上限卡住时给一条出路。
            // round 251 必修②：这行必须跟着本单的容量准入结论说话。
            // 原来是无条件写「本单没选那台网关」——锁定生效时同一屏上方正写着
            // 「已锁定为 X（不可替换）」，客户读到的就是自相矛盾。
            let way = {
                let need = ln
                    .hard
                    .iter()
                    .find(|r| r.slot == "onu_access_max")
                    .and_then(|r| match r.kind {
                        Kind::AtLeast(v) => Some(v),
                        _ => None,
                    });
                let with_gw = c.supply.get("onu_access_max_with_gateway").copied();
                match (gw, need, with_gw) {
                    // 锁定生效且就是这台网关：容量已计入，别再提「没选」。
                    (GatewayNeed::Locked { model: lm, .. }, Some(n), Some(g))
                        if c.gateway_model.as_deref().map_or(false, |m| m.eq_ignore_ascii_case(lm))
                            && g + 1e-9 >= n =>
                    {
                        format!("（备注：配套网关已锁定为 {lm}，容量已按 {g:.0} 台计入）")
                    }
                    // 锁的是别的网关（或这台容量仍不够）：两个型号不通用，说清为什么不能算。
                    (GatewayNeed::Locked { model: lm, .. }, Some(n), Some(g)) if g + 1e-9 >= n => {
                        let m = c.gateway_model.clone().unwrap_or_else(|| "另一台网关".into());
                        format!("（备注：这台配 {m} 可到 {g:.0} 台，本单容量准入锁的是 {lm}，两者不通用，不能按 {g:.0} 算）")
                    }
                    // 锁不成（报价单里没有 / 选不出成品）：不是「没选」，是选不了。
                    (GatewayNeed::Blocked { .. }, Some(n), Some(g)) if g + 1e-9 >= n => format!(
                        "（备注：官网写这台配专用网关可到 {g:.0} 台，够本单 {n:.0} 台；但该网关本单锁不成（理由见上方规则情况），只能按裸机算）"
                    ),
                    // 本单根本不需要锁：老文案此时是准确的（确实可选可不选）。
                    (_, Some(n), Some(g)) if g + 1e-9 >= n => format!(
                        "（备注：官网写这台配专用网关可到 {g:.0} 台，够本单 {n:.0} 台；本单没选那台网关，选了要另算钱）"
                    ),
                    // review 285 P3：够不够都要把「配网关能到多少」说出来——只写「它只有 400」，
                    // 客户会以为这层上限就是 400 去改需求；其实配网关能到 800（虽然仍不够 1000）。
                    (_, Some(n), Some(g)) if g > 0.0 && g > c.supply.get("onu_access_max").copied().unwrap_or(0.0) => format!(
                        "（备注：官网写这台配专用网关可到 {g:.0} 台，本单要 {n:.0} 台，**仍不够**——加第二台或改方案）"
                    ),
                    _ => String::new(),
                }
            };
            // round 442（P3-441-2）：端口合计不够而拒绝一台「有复用口」的机器时，必须把复用关系写出来，
            // 否则客户拿「24 光 + 8 电」一加就是 32，只会怀疑型号池筛错了。
            let combo_note = ictwb_ingest::plan::port_budget_note(
                &slots,
                c.supply.get("copper_ports").copied().unwrap_or(0.0),
                c.supply.get("fiber_ports").copied().unwrap_or(0.0),
                c.supply.get("combo_ports").copied().unwrap_or(0.0),
            )
            .unwrap_or_default();
            println!(
                "      · {}（{:.0} 元/台）差 {}：{}{}{}",
                c.sku,
                c.price,
                diffs.len(),
                diffs.join("；"),
                way,
                combo_note
            );
        }
    }
    if gaps.is_empty() && !has_near {
        println!("      同品类里既没有「差一点就够」的，也没有「数据不全」的——这层要么品类填错，要么库里确实没有这个品类");
    }
}

/// 层名是不是「核心 / 汇聚」（机框在这两层可用，不提示）。
///
/// round 428（收 424 nit）：原来用 `label.contains("核心")`，而层名是解析器从需求原文
/// 截出来的自由文本——「核心层接入」这种标签会被误豁免，把机框悄悄放进接入层。
/// 现在只认「核心 / 汇聚 / 核心层 / 汇聚层 / 核心交换机 / 汇聚交换机」这几种完整写法，
/// 后面必须紧跟边界（结尾、空格、×、括号），多一个字就不算。
fn layer_is_core_or_agg(label: &str) -> bool {
    // round 432（收 P3-428-1）：空格不能算边界——「核心 接入交换机」「核心层 接入交换机」
    // 都表示「核心层 + 接入层」，按空格截断会把接入层的机框提示吞掉。
    // 真正的边界只有三种：到结尾 / 紧跟 × or 括号 / 紧跟需求数字（「核心交换机 48口」）。
    fn boundary(rest: &str) -> bool {
        let r = rest.trim_start_matches(' ');
        if r.is_empty() || r.starts_with('×') || r.starts_with('（') || r.starts_with('(') {
            return true;
        }
        r.chars().next().is_some_and(|c| c.is_ascii_digit())
    }
    let t = label.trim_start();
    for kw in ["核心", "汇聚"] {
        let Some(rest) = t.strip_prefix(kw) else { continue };
        if boundary(rest) {
            return true;
        }
        if let Some(r2) = rest.strip_prefix("层") {
            if boundary(r2) {
                return true;
            }
            // round 432：`核心层交换机 48口` 是完整的核心层写法，原来「层」和「交换机」
            // 只能二选一，这种写法落到「不该豁免」那一侧，成了误报。
            if let Some(r3) = r2.strip_prefix("交换机") {
                if boundary(r3) {
                    return true;
                }
            }
        }
        if let Some(r3) = rest.strip_prefix("交换机") {
            if boundary(r3) {
                return true;
            }
        }
    }
    false
}

/// D-770：把导出失败原因翻成人能看懂的一句话（同时写进本机审计）。
/// D-773：导出失败/撤回时删不掉文件不再静默吞错，逐条打印提示。
fn withdraw_exports(paths: &[&str]) {
    for w in rollback_export_files(paths) {
        eprintln!("  ⚠ {w}");
    }
}

fn export_error_text(e: &ExportError) -> String {
    match e {
        ExportError::NotSelfConsistent => "阻断：自洽校验未过（不可交付）".into(),
        ExportError::Empty => "失败：本档没有可交付的行（空方案）".into(),
        ExportError::IncompleteDeviation { item, missing } => {
            format!("阻断：偏离没写全（{item} 缺 {}）", missing.join(" / "))
        }
        ExportError::ForbiddenExternalField { detail } => format!("阻断：对外白名单不通过（{detail}）"),
    }
}

/// D-770：本机 append-only 导出审计；写不进去要出声并让本次退出非零（不静默跳过）。
fn record_plan_audit(
    audit_path: &str,
    tier: &str,
    view: ExportView,
    fingerprint: &str,
    success: bool,
    reason: &str,
    audit_failed: &mut bool,
) {
    let rec = ExportAuditRecord {
        tier: tier.to_string(),
        view,
        fingerprint_kind: FINGERPRINT_KIND_PLAN.to_string(),
        fingerprint: fingerprint.to_string(),
        success,
        reason: reason.to_string(),
    };
    if let Err(e) = append_export_audit(audit_path, &rec) {
        eprintln!("本机导出审计写入失败：{e}（审计日志 {audit_path}）");
        *audit_failed = true;
    }
}

fn main() {
    // D-768：带 --out 时先把上一次同前缀的导出文件清干净；本次任何一步失败/跳过，
    // 都不会留下旧同名 CSV 被误当成本次结果。成功档位在下面重新原子写出。
    let out_prefix = arg("--out");
    if let Some(p) = &out_prefix {
        let mut keys: Vec<&str> = Vec::new();
        for t in ictwb_tier::Tier::all() {
            keys.push(t.key());
        }
        match clear_stale_exports(p, &keys) {
            Ok(removed) if removed > 0 => {
                println!("已清理上一次残留的导出文件 {removed} 个（本次未成功导出的档位不会留下旧结果）");
            }
            Ok(_) => {}
            Err(e) => {
                eprintln!("清理上一次残留导出文件失败：{e}；为防旧结果被误读，本次不导出");
                std::process::exit(1);
            }
        }
    }
    let audit_path = arg("--audit-log").unwrap_or_else(|| ".local/export-audit.jsonl".into());
    let mut audit_failed = false;
    let db_path = arg("--db").unwrap_or_else(|| ".local/ictwb.db".into());
    let registry = ictwb_registry::Registry::load(
        ictwb_ingest::paths::resolve_repo_relative("core/registry/slot-registry.yaml"),
    )
    .expect("登记表");
    let db = ictwb_db::Db::open(&db_path, &registry.to_schema()).expect("开库失败");
    // D-534：配置运行期读盘，来源必须打到结果页首行（round 186 P1：改盘上文件不生效还看不出来）
    let (cfg, cfg_src) = Config::load(arg("--config").as_deref());
    let classes = load_class(&arg("--class-file").unwrap_or_else(|| ".local/device-class.tsv".into()));
    // 品类表漂移提醒按品类记账（review 305 P3②）：同一句全会话只说一次。
    let mut drift_said: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();


    // D-485：库外物料（摄像机、GPON 光单元这类）不参与选型，但必须让客户看到，
    // 不然方案里悄悄少了 8 台摄像机，客户会以为含在里面。
    let out_of_scope: Vec<String> = arg("--demand")
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("out_of_scope").cloned())
        .and_then(|v| serde_json::from_value::<Vec<String>>(v).ok())
        .unwrap_or_default();

    // D-523：解析层的提示随 demand 带进来，必须在结果页出现，不能只在解析窗口一闪
    let parse_notes: Vec<String> = arg("--demand")
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("parse_notes").cloned())
        .and_then(|v| serde_json::from_value::<Vec<String>>(v).ok())
        .unwrap_or_default();
    if parse_notes.is_empty() {
        // D-524：字段缺失与「确实没有提示」要能分开读。旧格式 demand 没有这个字段，
        // 不能让它冒充「解析没问题」。
        let has_field = arg("--demand")
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .is_some_and(|v| v.get("parse_notes").is_some());
        if !has_field {
            println!("解析提示：（这份需求是旧格式 / 手工 JSON，没有解析提示字段——不代表解析没有问题）\n");
        }
    }
    if !parse_notes.is_empty() {
        println!("解析提示：");
        for n in &parse_notes {
            println!("  · {n}");
        }
        println!();
    }
    // round 548（T28 P3-542-1）：纯端口尾巴没挂到任何设备上时，原来只有解析提示里一句，
    // 翻到报价页的人看不到——现在单独占一块「缺口」，跟「超出库能力」「另需采购」并列。
    let unattached: Vec<String> = arg("--demand")
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("unattached_ports").cloned())
        .and_then(|v| serde_json::from_value::<Vec<String>>(v).ok())
        .unwrap_or_default();
    if !unattached.is_empty() {
        println!("【缺口】这几项写了口数、但没挂到任何设备上，**没计入报价**：");
        for u in &unattached {
            println!("  · {u}");
        }
        println!("  补一句「这 N 口给哪台」或单独写一行「N 台 … N 个口」，重出才有这段端口账。\n");
    }

    // round 518（T28 P1-516-1 的实质）：需求里**超出产品库能力**的项（100G/40G 这类没有槽位的速率）
    // 原来只在 parse_demand_text 的屏上打一行，`beyond_capacity` 这个字段到了方案页没人读——
    // 客户看到的就是一份只有网关的报价，以为交换机不用买。现在原样搬到结果页最前面。
    let beyond: Vec<String> = arg("--demand")
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("beyond_capacity").cloned())
        .and_then(|v| serde_json::from_value::<Vec<String>>(v).ok())
        .unwrap_or_default();
    if !beyond.is_empty() {
        println!("⚠ 这几项超出产品库能力，本单**没有配**（不是不用买，是库里没有对应槽位，须单独立项或换型号池）：");
        for b in &beyond {
            println!("  · {b}");
        }
        println!();
    }

    // round 519：需求解析放在提示打印**之后**——原来解析报错是个 `expect` panic，
    // 客户连「为什么没配」都看不到。现在：能选型的层一条都没有时，先把解析提示与超库清单说完，
    // 再明说这一单没得配，退出码 2（探针记 ERR，与「这句没出方案」同义）。
    let demand = match arg("--demand") {
        Some(p) => {
            let text = std::fs::read_to_string(&p).expect("需求文件读不到");
            match parse_demand(&text) {
                Ok(d) => d,
                Err(e) => {
                    println!("【这一单配不出来】{e}");
                    println!("（上面列的就是全部读出来的东西：能单独立项/另行选购的按那两张清单办，没有别的可配）");
                    std::process::exit(2);
                }
            }
        }
        None => demo(),
    };

    let mut cands = load_candidates(&db, &classes, demand.optical_ok);
    // review 297 必修②：判「库里到底有没有这个品类」必须用**全库**，不能用处理后的池子。
    // `filter_home_routers` 会把整类网关删掉，于是「库里全是家用路由」的单会打出
    // 「库里没有 gateway 品类的成品」——明明库里有一堆，只是这一单不许用。
    //
    // review 299 遗留 P3：上一版取的是 `load_candidates` 的返回，而它自己也有过滤——
    // `optical_ok == false` 时整族光机（onu / optical_ap / olt）根本不会出现在 cands 里，
    // 于是以太网单里如果有一层要光品类，就会说「库里没有」。改成直接数**品类表**：
    // 这张表已经只含成品（round 299 加的 role 过滤），且不受任何候选池过滤影响。
    // 台数由 `plan::count_class` 从品类表直接数（见该函数注释）。
    // D-575：家用路由器不进非家用场景 / 不进有线配单。
    // review 281 建议④：AP-only 这类本来就没有出口层的单，打「已排除 N 台」是噪声——
    // 只有这单真的会用到出口（有交换机 / OLT / 网关行）才说。
    let needs_outlet = demand.lines.iter().any(|l| {
        matches!(
            l.class.as_deref(),
            Some("gateway") | Some("router") | Some("switch") | Some("chassis") | Some("olt")
        )
    });
    for msg in ictwb_ingest::plan::filter_home_routers(&mut cands, &demand) {
        if needs_outlet || msg.contains("[注意]") || msg.contains("你点名的") {
            println!("{msg}");
        }
    }
    // D-544：族隔离不许静默。以太网单挡掉的易光整机必须说出来，否则用户以为库里没这些货。
    if !demand.optical_ok {
        let n = optical_filtered_count(&db);
        if n > 0 {
            println!(
                "· 按「以太网配单不使用易光产品」的口径，本次已排除 {n} 台易光/PON 整机（要出全光方案请在需求里写 optical: true）"
            );
        }
    }
    // review 298 必修①②：「百兆机不混池」这个口径不能静默。12 台百兆机被踢出 `switch`
    // 池之后，客户的「24 口百兆交换机 2 台」会默默涨成 698（百兆 5 口机 24 元/台的那种不再参与），
    // 输出里「百兆」一次都不出现，客户只会觉得「怎么贵了」。
    // 只有这单真会用到接入交换机才说，AP-only 的单不啰嗦。
    let has_access_line = demand.lines.iter().any(|l| {
        matches!(
            l.class.as_deref(),
            None | Some("switch") | Some("fe_switch")
        )
    });
    // 需求自己点名了百兆机（`class: fe_switch`）时，百兆池是参与的，不能再打「本次不选」
    let has_fe_line = demand.lines.iter().any(|l| l.class.as_deref() == Some("fe_switch"));
    if has_access_line {
        // review 302 P3③：台数以库里 `role=finished` 为真，表漂了就打一句「表该重生成」。
        let (n_fe, fe_drift) = ictwb_ingest::plan::count_class_in_db(&db, &classes, "fe_switch");
        if let Some(msg) = ictwb_ingest::plan::drift_notice("fe_switch", fe_drift) {
            if drift_said.insert("fe_switch".into()) {
                println!("· {msg}");
            }
        }
        let access_layers = demand
            .lines
            .iter()
            .filter(|l| matches!(l.class.as_deref(), None | Some("switch") | Some("fe_switch")))
            .count();
        let msg = if has_fe_line {
            ictwb_ingest::plan::fe_selected_notice(n_fe, access_layers > 1)
        } else if ictwb_ingest::plan::fe_would_pass_any_access_layer(&demand, &cands) {
            // review 302 P3①：百兆机本来就过不去这层硬约束的单，不必解释——否则 63% 的单都在读同一段。
            // review 302 P3②：判据不能只看标题，行名写「百兆接入交换机」的也要认。
            let mentions = ictwb_ingest::plan::demand_mentions_fe(&demand.title)
                || demand
                    .lines
                    .iter()
                    .any(|l| ictwb_ingest::plan::demand_mentions_fe(&l.label));
            ictwb_ingest::plan::fe_excluded_notice(n_fe, mentions)
        } else {
            None
        };
        if let Some(msg) = msg {
            println!("{msg}");
        }
    }
    // 机框装配材料：子件池 + 组合边。只在一层成品全灭时才会被用到（D-501）
    let rig = ictwb_ingest::plan::Rig::load(&db, &classes);
    println!("组合边 {} 条，子件 {} 个", rig.edges.len(), rig.parts.len());
    println!("=== {} ===", demand.title);
    // D-534：配置来源必须可见——用盘上的还是内嵌的，一眼能看出
    println!("权重配置：{cfg_src}");
    println!("成品候选 {} 个，需求 {} 层\n", cands.len(), demand.lines.len());
    if !out_of_scope.is_empty() {
        println!(
            "另外这几项库里没有、要给客户单列「另需采购」（不计入下面的配单）：{}\n",
            out_of_scope.join("、")
        );
    }

    // 规则要校验型号是否在库，所以把「已知事实」传进去
    let models: Vec<String> = cands.iter().map(|c| c.sku.clone()).collect();
    // 规则条件认**全部登记槽位**（含只给规则用的 scene / scene_area_band）——
    // 不能用判定白名单 REGISTERED_SLOTS，那里面刻意排除了 rule_only 槽位（D-419）。
    let slots: Vec<String> = registry.slots.iter().map(|s| s.id.clone()).collect();
    let known = ictwb_match::rule_text::Known { slots: &slots, models: &models };
    let mut demand = demand;
    // D-538：整单要 PoE 供电时，所有层都要求「会 PoE 的机型必须写得出总功率」，
    // 否则整网供电账算不出来、只能判不可交付（用户 2026-12-09 拍板：直接淘汰）。
    ictwb_ingest::plan::mark_poe_budget_required(&mut demand);
    if demand.rules.is_empty() {
        let lib = ictwb_ingest::plan::load_rules(&db);
        if !lib.is_empty() {
            println!("从库里取生效规则 {} 条", lib.len());
        }
        demand.rules = lib;
    }
    // 客户答了补参问题就把答案落进需求（N-173-5：此前只有"问"，没有"落"）
    if let Some(path) = arg("--answers") {
        match ictwb_ingest::ask::apply_answers(&mut demand, &path) {
            Ok(log) => {
                if !log.is_empty() {
                    println!("\n按客户回答补进需求：");
                    for l in log {
                        println!("  · {l}");
                    }
                }
            }
            Err(e) => {
                eprintln!("答案文件有问题：{e}");
                std::process::exit(2);
            }
        }
    }

    // 整网要落地就得有出口：客户没提不等于不要，补一层并标明是补的（D-449）
    // D-546：全光单先把 OLT / 分光器两级补出来，再补出口路由器——顺序不能反，
    // 否则 ensure_gateway 会按「只有 AP 层」去算网关端口，算出来的口径是错的。
    // review 260 建议②：被放开点名的层，除了顶部那段话，出价表后面还要再点一次名——
    // 1,999 换成 43,827 是 20 倍的差，只靠一段说明容易被漏读。
    let mut pin_dropped: Vec<(String, String)> = Vec::new();
    if let Some(msg) = ictwb_ingest::plan::expand_optical(&mut demand, &cands) {
        for part in msg.split("【点名被放开：").skip(1) {
            if let Some(body) = part.split('】').next() {
                if let Some((label, skus)) = body.split_once('|') {
                    pin_dropped.push((label.to_string(), skus.to_string()));
                }
            }
        }
        // 标记是内部传递用的（哪一层点名被放开），客户屏幕上不该出现。
        println!("{}", ictwb_ingest::plan::strip_internal_marks(&msg));
    }
    // review 284 必修①：**顺序不能反**——AC 先补，网关选型才能把「AC 占一个口」算进去。
    // 原来排在 ensure_gateway 之后，网关按「下游台数 + 1」刚好插满，AC 一到就差 1 个口。
    if std::env::args().all(|a| a != "--no-auto-gateway") {
        // D-358 / D-276②：AP ≥ 100 台单独配无线控制器，不足 100 台也要披露管理方式
        if let Some(msg) = ictwb_ingest::plan::ensure_wireless_controller(&mut demand, &cands) {
            println!("{msg}");
        }
        if let Some(msg) = ictwb_ingest::plan::ensure_gateway(&mut demand, &cands) {
            println!("{msg}");
        }
        // review 273 必修（P2）：自动补的网关要按库内真有的宽度封顶——
        // 库里最宽都不够时按最宽的配、并把话说明，不许拿一台插不下的机器去出价。
        if let Some(msg) = ictwb_ingest::plan::clamp_gateway_ports(&mut demand, &cands) {
            println!("{msg}");
        }
        // review 281 挂账（277 P2）：无线单没写接入交换机，上联怎么接没账，必须说
        if let Some(msg) = ictwb_ingest::plan::note_wireless_uplink_unmodelled(&demand) {
            println!("{msg}");
        }
        // round 525（D-661）：AP 层没写无线指标时，选型只在价格上比，必须说出来
        if let Some(msg) = ictwb_ingest::plan::note_ap_without_wireless_spec(&demand) {
            println!("{msg}");
        }
        // D-575：需求给了终端数，带机量进硬门槛
        if let Some(msg) = ictwb_ingest::plan::apply_terminal_capacity(&mut demand, Some(&cands)) {
            println!("{msg}");
        }
    }
    // D-823 / D-873：需求 JSON 的 ctx.wan_line_rates_mbps（逐条速率）按条落成出口网关端口门槛；无该键时兼容旧 ctx.wan_bandwidth_mbps 按单条处理。
    if let Some(msg) = ictwb_ingest::plan::apply_wan_bandwidth(&mut demand) {
        println!("{msg}");
    }

    // round 306（用户 2026-12-11 拍板，收 review 304 的裁定）：客户只写「出口网关」、不写端口要求时，
    // 也要按下游台数给这行补电口门槛——只写品类不等于放弃「接得下」。
    if let Some(msg) = ictwb_ingest::plan::require_ports_for_explicit_gateway(&mut demand, &cands) {
        println!("{msg}");
    }

    // D-490：有 AP/摄像头就要求交换机带 PoE（事实层约束，客户写「非POE」可关掉）
    if let Some(msg) = ictwb_ingest::plan::ensure_poe_need(&mut demand) {
        println!("{msg}");
    }

    // round 526（D-663）：有线层一条要求都没写，选型只在价格上比，必须说出来
    if let Some(msg) = ictwb_ingest::plan::note_wired_layer_without_requirement(&demand) {
        println!("{msg}");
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
    // 空转要说出来，不能静默（N-173-2）。库里明明有几百条、这一单却一条都用不上，
    // 用户看到的应该是这句话，而不是"案例功能好像没生效"的困惑。
    let total_cases = count_cases(&db);
    if cases.is_empty() && total_cases > 0 {
        println!(
            "案例库 {total_cases} 条，本单可用 0 条：现有案例全部来自 golden 评测集，\n  按规矩不拿考题当参考（想看加 --use-golden-cases）。客户成交案例进来后这里才会有东西。"
        );
    } else if !cases.is_empty() {
        println!("案例库可用 {}/{} 条", cases.len(), total_cases);
    }
    if !subs.is_empty() {
        println!("替代表 {} 个原型号", subs.len());
    }
    let (triages, mut sets, mut notices) =
        plan_all_tiers_full(&demand, &cands, &cfg, &known, Some(&subs), &cases, &rig);
    // D-870：「标配硬盘」→ 在选中的网关下补 1 个官网兼容硬盘配件行。
    notices.extend(ictwb_ingest::plan::append_expandable_storage_drive(
        &mut sets,
        &demand,
        &db,
    ));

    // review 303 P3①：漂移提醒只覆盖了百兆那一条路（上面 `fe_drift > 0` 那段），
    // 而 `[0 台可选]` 的台数走的也是「按库算」，表漂了却不提一句。
    // review 305 P3②：上一版把这段挂在 `if t.ok.is_empty()` 里——**只有这层恰好 0 台可选才说**。
    // 实测往表里加一行 `ZZ-FAKE-0002 gateway` 后跑 `r275_chain10`（网关层选得上），`[注意]` 出现 0 次；
    // 同一张表跑 `r261_pinsplit`（分光器层选不上）才 1 次。表漂是**品类表**的事，与这层选不选得上无关，
    // 所以在读表后按「本单提到过的品类」统一说一次，三档各层不重复。
    {
        let mut mentioned: Vec<String> = demand.lines.iter().filter_map(|l| l.class.clone()).collect();
        mentioned.sort();
        mentioned.dedup();
        for c in mentioned {
            let (_, drift) = ictwb_ingest::plan::count_class_in_db(&db, &classes, &c);
            if let Some(msg) = ictwb_ingest::plan::drift_notice(&c, drift) {
                if drift_said.insert(c) {
                    println!("· {msg}");
                }
            }
        }
    }
    for (i, t) in triages.iter().enumerate() {
        let l = &demand.lines[i];
        // review 283 必修②：层头的「证据不足」只数**品类对得上但缺参**的，
        // 品类未定的（全库，哪层都会出现一次）不进这个数——不然「出口网关 38 台」
        // 里 37 台根本不是网关，客户补完一台也进不来。
        let unsure_typed = t.unsure.iter().filter(|(c, _)| c.cls.is_some()).count();
        println!(
            "· {}（要 {} 台）→ 淘汰 {} / 证据不足 {} / 可选 {}",
            l.label,
            l.qty,
            t.blocked,
            unsure_typed,
            t.ok.len()
        );
        if t.ok.is_empty() {
            // D-495：优先挑**同品类**的候选来说。
            // 原来取 unsure 里的第一个，于是交换机层报「最接近的是某台网关」，
            // 用户照着这条去找型号会彻底走错门——那台网关连一个光口都没有。
            let same: Vec<&(ictwb_ingest::plan::Cand, Vec<String>)> = t
                .unsure
                .iter()
                .filter(|(c, _)| c.cls.as_deref() == l.class.as_deref())
                .collect();
            let undecided = t.unsure.iter().find(|(c, _)| c.cls.is_none());
            let pick: Option<&(ictwb_ingest::plan::Cand, Vec<String>)> =
                same.first().copied().or(undecided).or_else(|| t.unsure.first());
            // 全库同品类成品台数（过滤前拍的那份快照）。0 台 = 这个品类库里真的没有。
            // 漂移提醒已提到读表那一处按品类统一打（review 305 P3②），这里只取台数。
            let (lib_like, _lib_drift) = l
                .class
                .as_deref()
                .map(|c| ictwb_ingest::plan::count_class_in_db(&db, &classes, c))
                .unwrap_or((0, 0));
            match pick {
                Some((c, why)) => println!("    最接近的是 {}，但 {}", c.sku, why.join("；")),
                // 品类核对轮（round 297）实测到的假话：这一层 0 台可选时，原来无条件说
                // 「库里没有这个品类的成品」。可那一单是库里明明有 217 台网关、全被端口门槛
                // 淘汰了——客户照这句话会去补一个根本不缺的品类。
                // review 297 必修①②：台数原来取 `t.blocked`，而 `blocked` **含品类不符**
                // （triage 里第一件事就是品类不对就 blocked += 1），所以「88 台同品类全被
                // 硬约束淘汰」里至少 61 台根本不是这个品类；而且判「库里有没有」用的是过滤后
                // 的 `cands`，家用路由闸把整类网关删掉时会说「库里没有 gateway」。两处都改：
                // 台数取全库同品类台数，存在性也取全库。
                None => println!(
                    "    {}",
                    ictwb_ingest::plan::empty_layer_sentence(l.class.as_deref(), lib_like)
                ),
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
    // 点名被放开的提示按「层名 + 出的型号」去重，三档只说一次（review 262 建议②）。
    let mut pin_said: Vec<(String, String, String)> = Vec::new();
    // 连接账的提醒同样三档只留一份（review 273 建议④）。
    let mut link_said: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    // round 251 必修③：这里原来是一个**跨档共享**的布尔 `hint_shown`，于是第二、三档照样写
    // 「原因见下」，而下面已经没有原因了——句子指着空气。改成按**层名**记录：
    // 首档展开逐台差项，后面的档各给一行**本档自己的**理由（候选几台、最接近的差几项）。
    let mut expanded: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    // round 438（P3-437-3）：超配/降档只在一档说一次，但**必须说**。
    let mut over_said: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut warranty_said = false;
    // round 251 必修②：容量准入的结论要拿到结果页来用。不同步这一步，同一屏会出现
    // 「已锁定为 X（不可替换）」和「本单没选那台网关，选了要另算钱」两句并存。
    // round 255（P1）：**按层**拿结论，不再是「整单一个」。两级 OLT 的单子里，
    // 汇聚层的结论套到接入层上，就会出现「这层说不需要锁、那层说不锁就买不到」。
    let gw_by_layer: std::collections::BTreeMap<String, GatewayNeed> =
        decide_gateways(&demand.lines, &cands)
            .into_iter()
            .map(|(i, d)| (demand.lines[i].label.clone(), d))
            .collect();
    for set in &sets {
        println!("--- {}档 ---", set.tier.label());
        // D-525：盒式需求、库里没有能配的盒式机时给的框式参考，必须置顶说清楚。
        // 不写这一行，客户看到的就是「要盒式、给框式」，还以为引擎配错了。
        let form_ref: Vec<&str> = set
            .rows
            .iter()
            .filter(|r| {
                r.cand.supply.contains_key("form_ref_only")
                    && !r.cand.supply.contains_key("pin_clash")
                    && !r.cand.supply.contains_key("pin_retired")
            })
            .map(|r| r.label.as_str())
            .collect();
        // round 342：同样是框式参考，「库里真缺盒式机」和「点名与硬约束打架把池子清空」
        // 是两种原因——后者库里明明有盒式机，说成「库里没有」就是把客户往错方向引。
        let pin_clash: Vec<&str> = set
            .rows
            .iter()
            .filter(|r| {
                r.cand.supply.contains_key("pin_clash") && !r.cand.supply.contains_key("pin_retired")
            })
            .map(|r| r.label.as_str())
            .collect();
        // round 343（review 342 P3-342-1）：点名机型已停售和「点名与硬约束冲突」是两回事，
        // 结果页不许再套同一句「点名的型号达不到这行硬约束」。
        let pin_retired: Vec<&str> = set
            .rows
            .iter()
            .filter(|r| r.cand.supply.contains_key("pin_retired"))
            .map(|r| r.label.as_str())
            .collect();
        if !form_ref.is_empty() {
            println!(
                "  ⚠【形态与需求不符 · 仅供参考】{}：需求是盒式，库里没有能配的盒式机，本档给的是框式装配。需客户明确同意才可交付，不同意就改需求或另行采购。",
                form_ref.join(" / ")
            );
        }
        if !pin_retired.is_empty() {
            println!(
                "  ⚠【点名型号已停售 · 仅供参考】{}：点名的型号已停售，替代表换的那台过不了这行硬约束；库里另有盒式机满足——本档的框式装配只是参考，按替代表重写这行或撤掉点名就能按盒式重出。需客户明确同意才可交付。",
                pin_retired.join(" / ")
            );
        }
        if !pin_clash.is_empty() {
            println!(
                "  ⚠【点名与硬约束冲突 · 仅供参考】{}：点名的型号达不到这行硬约束，库里另有盒式机满足——本档的框式装配只是参考，撤掉点名或放宽硬约束就能按盒式重出。需客户明确同意才可交付。",
                pin_clash.join(" / ")
            );
        }
        if !set.is_structurally_complete() {
            // 缺层就是缺层，不许用别的东西顶（R-09）
            if set.missing.is_empty() {
                println!("  [阻断][INCOMPLETE_ASSEMBLY] 不可交付：方案里有配件/子件但没有对应整机");
            } else {
                // D-390：只有硬约束凑不够的层才升级为 HARD_CONSTRAINT_MISS；
                // 库里没有该类（如 camera）或需求本身没写硬约束时，用通用缺口语义，
                // 不把「库外品类」说成「硬约束凑不够」造成自相矛盾。
                let hard_missing = set.missing.iter().any(|lbl| {
                    demand.lines.iter().any(|l| l.label == *lbl && !l.hard.is_empty())
                });
                if hard_missing {
                    println!(
                        "  [阻断][HARD_CONSTRAINT_MISS] 不可交付：{} 这 {} 层没选出机型（原因见本档下面的说明）",
                        set.missing.join(" / "),
                        set.missing.len()
                    );
                } else {
                    println!(
                        "  [缺口][NO_CANDIDATE] 不可交付：{} 这 {} 层没选出机型（原因见本档下面的说明）",
                        set.missing.join(" / "),
                        set.missing.len()
                    );
                }
            }
            // D-512：孤儿（子件在、父整机不在）是**另一类**不可交付，不能混进「缺层」里说
            for o in &set.orphans {
                println!("    {o}");
            }
            // 缺层最常见的原因藏在需求里：点名的型号不在库 / 被硬约束全刷掉。
            // 只报「缺」不给下一步，用户只能干瞪眼——把能做的两条路直接写出来。
            for miss in &set.missing {
                // round 252 必修：详略两档走**同一个函数**，不再各写一套判断。
                let detail = !expanded.contains(miss);
                if detail {
                    expanded.insert(miss.clone());
                }
                // 差集必须按**回填后**的有效值算：锁定生效时 onu_access_max 已经是配套容量，
                // 再拿裸机的 400 去算「差 2」，等于把已经解决的那一项又数了一遍（769 应当差 1）。
                // 回填按**本层**的结论做一份副本：不把别的层的锁定结论混进来。
                let layer_gw = gw_by_layer
                    .get(miss)
                    .cloned()
                    .unwrap_or(GatewayNeed::NotNeeded);
                let mut view: Vec<Cand> = cands.clone();
                if let GatewayNeed::Locked { model, need, .. } = &layer_gw {
                    apply_gateway_capacity(&mut view, model, *need);
                }
                explain_missing_layer(miss, detail, &demand, &view, &layer_gw);
            }
            // 不可交付也要给连接账：缺的那层确实没机型，但**其它层之间的账**照样能算，
            // 「下面要 24 个口、这台只有 23 个」这类话客户正需要（round 217 审查点出的哑火）。
            if out_prefix.is_some() {
                let fp = plan_fingerprint(&set.delivery_lines(), &[]);
                let reason = if set.missing.is_empty() {
                    "阻断：方案里有配件/子件但没有对应整机".to_string()
                } else {
                    format!("阻断：{} 层没选出机型", set.missing.join(" / "))
                };
                record_plan_audit(&audit_path, set.tier.key(), ExportView::Internal, &fp, false, &reason, &mut audit_failed);
                record_plan_audit(&audit_path, set.tier.key(), ExportView::External, &fp, false, &reason, &mut audit_failed);
            }
            print_links(set, true, &demand, &cands, &mut link_said);
            continue;
        }
        // round 438（P3-437-3）：选中的机型口数远超需求时必须出声（D-585 收线的本意）。
        for r in &set.rows {
            if !over_said.insert(r.label.clone()) {
                continue;
            }
            if let Some(ln) = demand.lines.iter().find(|l| l.label == r.label) {
                if let Some(n) = ictwb_ingest::plan::port_over_note(ln, &r.cand) {
                    println!("  · 端口富余：{}", n);
                }
            }
        }
        let mut lines = set.delivery_lines();
        // D-493：光模块按光口数配齐（客户写了「满配光模块」才配，没写就只报数不猜链路）
        let mut mod_notes: Vec<String> = Vec::new();
        let mod_high = append_modules(&mut lines, &set, &demand, &db, &mut mod_notes);
        // D-714（round 558）：安全设备的特征库/入侵防御授权随整机带出来。
        let mut lic_notes: Vec<String> = Vec::new();
        append_licenses(&mut lines, &set, &demand, &db, &mut lic_notes);
        for n in &lic_notes {
            println!("  [授权] {n}");
        }
        // D-759：项目质保年限不等于授权年限。只写「质保 3 年 / 三年质保」时仍按 1 年配，
        // 但必须出声说明并列出同型号 3 年版包成本（库里没有就如实说没有）。
        if !warranty_said {
            warranty_said = true;
            if let Some(n) = warranty_years(&demand.title) {
                if requested_license_years(&demand, "") != Some(n) {
                    let mut packs: Vec<String> = Vec::new();
                    for r in &set.rows {
                        let (_, longer) = pick_license(&db, &r.cand.sku);
                        let hit = longer
                            .iter()
                            .find(|(_, _, _, y)| *y == format!("{n} 年"));
                        match hit {
                            Some((sku, _price, cost, _)) => packs.push(format!(
                                "{} {sku}×{} 成本 {:.0} 元（共 {:.0} 元）",
                                r.cand.sku,
                                r.qty,
                                cost,
                                cost * f64::from(r.qty))
                            ),
                            None => packs.push(format!("{} 库里未找到 {} 年版授权包（需人工补）", r.cand.sku, n)),
                        }
                    }
                    if packs.is_empty() {
                        packs.push(format!("本档未选整机，无法查 {} 年版授权包", n));
                    }
                    println!(
                        "  [授权] 项目质保 {n} 年 ≠ 授权年限：本报价授权仍按默认 1 年配；需要对齐可选 {n} 年版授权包（{}）",
                        packs.join("；")
                    );
                }
            }
        }
        let tot = totals(&lines);
        // D-546：全光拓扑四级链（路由器 → OLT → 分光器 → ONU/光AP）必须接得上。
        // 任一条件不满足，这一档不能当成品交付——分光口不够/下联口不够，
        // 现场就是插不上，跟参数差一点不是一个性质。
        if demand.optical_ok {
            let reserved = demand.uplink_ports_reserved.unwrap_or(2.0);
            if let Some(n) = ictwb_ingest::plan::optical_uplink_note(&set, reserved) {
                println!("  {n}");
            }
            // review 258 建议②：交付判据只留一处——`deliverability_blockers` 同时含
            // 全光四级链（check_optical_topo）与按层买够不够（check_splitter_layer_need），
            // 将来任何 JSON/API 出口读 `PlanSet::is_deliverable` 也是这一份，不再各写一套。
            let blockers =
                ictwb_ingest::plan::deliverability_blockers(&set, &demand, &cands);
            if !blockers.is_empty() {
                for t in &blockers {
                    println!("  ⚠【全光拓扑不成立】{t}");
                }
                println!("  本档不能当成品交付：请补分光器/OLT，或减少点位。");
                // 全光拓扑不成立也要给连接账：这一档最常见的根因就是「分光器下联口取不到值」，
                // 连接模型那句「参数里没取到下联口数，先补这个参数」恰恰是客户最需要的（round 222）。
                if out_prefix.is_some() {
                    let fp = plan_fingerprint(&set.delivery_lines(), &[]);
                    let reason = "阻断：全光拓扑不成立（分光器/OLT 下联口接不上）";
                    record_plan_audit(&audit_path, set.tier.key(), ExportView::Internal, &fp, false, reason, &mut audit_failed);
                    record_plan_audit(&audit_path, set.tier.key(), ExportView::External, &fp, false, reason, &mut audit_failed);
                }
                print_links(set, true, &demand, &cands, &mut link_said);
                continue;
            }
        }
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
        // 有交换层、也有要靠网线供电的下游，就必须算这一笔——
        // **不知道负载不等于够用**（R-11：取不到值即 POWER_UNKNOWN）。
        // 之前这里是 `if let Some(load)`，负载没写就整段跳过：既不拦也不提示，
        // 一份 130 台 AP 的方案可以一路绿灯出去。这是静默漏检，本轮修掉（N-173-4）。
        let powered_downstream: u32 = demand
            .lines
            .iter()
            .filter(|l| matches!(l.class.as_deref(), Some("ap") | Some("camera")))
            .map(|l| l.qty)
            .sum();
        // D-490（N-174-1/2）：三件事必须分开。
        //   ① 这些下游**要不要电**：是产品事实，不是客户偏好的表达——AP/摄像头
        //      有 `poe_in_w` 就说明它靠网线供电。客户只说"30 台 AP"时没提 PoE，
        //      不等于这些 AP 不用电（把"信息缺失"读成"事实为假"就是上一版的毛病）。
        //   ② **用多少瓦**：优先取方案里选中型号的 `poe_in_w × 台数`（真值），
        //      取不到才退回客户声明的总功率、再退回摄像头的 8W 估计，并把依据打出来。
        //   ③ 客户**明说不走 PoE**（需求里的"非POE"）时才按声明跳过校验，留一个出口。
        let explicitly_no_poe = demand
            .ctx
            .get("poe")
            .map(|v| v == "false")
            .unwrap_or(false);
        let mut fact_load = 0.0f64;
        let mut fact_detail: Vec<String> = Vec::new();
        let mut fact_all_known = true;
        let mut has_power_fact = false;
        for r in &set.rows {
            if !matches!(r.cand.cls.as_deref(), Some("ap") | Some("camera")) {
                continue;
            }
            // D-541：受电功率与整机最大功耗同义不同名，缺前者用后者，两者都无才算不知道
            match pd_watts(&r.cand.supply) {
                Some(w) => {
                    fact_load += w * f64::from(r.qty);
                    has_power_fact = true;
                    // round 337（收 review ROUND 335–336 必修 2）：预算现在是按**这台机型**的真实功率摊的，
                    // 但结果页只写「合计 240 W」，看不出这个数来自哪台——一旦规则或档位把 6 W 的机型换成
                    // 18 W 的，客户和审查都发现不了。这里把「型号 6 W/台 × 40 台」记下来写进结论。
                    fact_detail.push(format!("{} {w:.0} W/台 × {} 台", r.cand.sku, r.qty));
                }
                None => fact_all_known = false,
            }
        }
        let wants_poe = demand
            .lines
            .iter()
            .any(|l| l.hard.iter().any(|r| r.slot == "poe"))
            || demand.ctx.contains_key("load_type");
        if has_switch_layer
            && powered_downstream > 0
            && !wants_poe
            && !has_power_fact
            && demand.poe_load_w.is_none()
        {
            println!(
                "  提示：这单有 {powered_downstream} 台无线/摄像头，但没说要不要网线供电。按不供电算；要走 PoE 就补一句合计多少瓦"
            );
        }
        if has_switch_layer
            && powered_downstream > 0
            && (has_power_fact || wants_poe || demand.poe_load_w.is_some())
            && !explicitly_no_poe
        {
            let mut supply = 0.0;
            let mut supplied = true;
            // D-491：把「单台能给多少」也记下来。预算不够时只报一句"差多少瓦"，
            // 客户还是不知道该加几台、还是该换机型——这两件事能直接算出来。
            let mut per_unit: Vec<(f64, u32, String)> = Vec::new();
            for r in &set.rows {
                if !matches!(r.cand.cls.as_deref(), Some("switch") | Some("chassis")) {
                    continue;
                }
                if let Some(w) = r.cand.supply.get("poe_budget_w") {
                    supply += w * f64::from(r.qty);
                    per_unit.push((*w, r.qty, r.label.clone()));
                } else if r.cand.supply.contains_key("poe") {
                    // 会 PoE 但预算没写：算不出来，按未知处理
                    supplied = false;
                }
            }
            // round 338（收 337 挂账）：337 让「点名了型号的行」豁免 PoE 筛选与分摊，
            // 好处是点名一写不再整单判死；代价是「点名一台不带 PoE 的交换机、又把 AP 挂它下面」
            // 会静默通过。这里把话说明白：这行没有 PoE，挂在它下面的受电设备取不到电。
            {
                let layer = poe_layer_rows(&demand);
                let mut warned: Vec<String> = Vec::new();
                for i in layer {
                    let line = &demand.lines[i];
                    if line.models.is_empty() {
                        continue;
                    }
                    let row = set.rows.iter().find(|r| r.label == line.label);
                    let Some(row) = row else { continue };
                    // round 339（收 338 P3-338-2）：判「带不带 PoE」要看数值，不能只看有没有这个键。
                    // 库里明确「不带 PoE」的交换机会写 `poe = 0`，contains_key 会把它们当成带 PoE，
                    // 提示正好在最该响的那一类机型上哑掉。与淘汰判据共用 `has_poe_supply`。
                    let has_poe = has_poe_supply(&row.cand);
                    if !has_poe {
                        // round 344（收 review 341 P3-341-1）：判据搬到结构化事件上。
                        // 原来靠 note 里「按替代表换为」这串中文反推：文案改一个字就静默失效，
                        // 单测也会跟着一起错。现在只看行上的 `sub_to` 是否就是实选那台。
                        let replaced = row_substituted(row);
                        warned.push(pinned_no_poe_note(
                            &line.label,
                            &line.models,
                            &row.cand.sku,
                            replaced,
                        ));
                    }
                }
                if !warned.is_empty() {
                    println!(
                        "  [POE_PINNED_NO_POE] 提示：{}。带终端的那一层里这台取不到电——如果 {} 台无线/摄像头里有一部分挂在这台下面，它们只能改挂到带 PoE 的那一层；或把这行换成带 PoE 的机型（点位不变、只换供电）",
                        warned.join("；"),
                        powered_downstream
                    );
                }
            }
            // 需求侧取数顺序：型号真值 → 客户声明 → 都没有就报未知
            // 机型多了就别全列，免得一句话糊成一片；3 种以内点名，超过就说几种
            fact_detail.sort();
            fact_detail.dedup();
            let detail_txt = if fact_detail.is_empty() {
                String::new()
            } else if fact_detail.len() <= 2 {
                format!("（{}）", fact_detail.join("、"))
            } else {
                format!("（{} 种机型，明细见 BOM 的功耗项）", fact_detail.len())
            };
            let (need, basis) = if has_power_fact && fact_all_known {
                (
                    Some(fact_load),
                    format!("按所选型号参数合计 {fact_load:.0} W{detail_txt}"),
                )
            } else if let Some(w) = demand.poe_load_w {
                let b = if demand
                    .ctx
                    .get("poe_load_basis")
                    .map(|x| x == "assumed_8w_per_camera")
                    .unwrap_or(false)
                {
                    format!("按摄像头 {w:.0} W 估（假设，可改）")
                } else {
                    format!("按你给的合计 {w:.0} W")
                };
                (Some(w), b)
            } else if has_power_fact {
                (
                    Some(fact_load),
                    format!("部分型号取不到功率，按已知部分 {fact_load:.0} W 算（偏低，请核）"),
                )
            } else {
                (None, "型号参数里没有受电功率".to_string())
            };
            // round 589（用户 2026-12-15 拍板「只出声、不改预算」）：客户写明的每台 AP 功率
            // 和所选机型参数差得多时，必须说出来——否则就是拿客户没写过的低功率证明「预算够」。
            // 判据：客户合计 > 机型合计 × 1.2 且绝对差 > 1 W（差一成以内算同一量级，不吵）。
            // 预算口径不变，仍是机型参数。
            if let Some(need_w) = need {
                let qty_s = demand.ctx.get("ap_stated_qty");
                let per_s = demand.ctx.get("ap_stated_per_w");
                if let (Some(q), Some(pw)) = (qty_s, per_s) {
                    if let (Ok(q), Ok(pw)) = (q.parse::<u32>(), pw.parse::<f64>()) {
                        let stated = pw * q as f64;
                        if need_w > 0.0 && stated > need_w * 1.2 + 1.0 {
                            println!(
                                "  [POE_STATED_DIFF] 提示：你写的是 {q} 台 AP、每台 {pw:.0} W（合计 {stated:.0} W），但所选机型按参数只算 {need_w:.0} W——本方案仍按机型参数计（口径：只出声、不改预算）。下单前请核 AP 型号是否真是 {pw:.0} W 级；若确实是，PoE 预算要按 {stated:.0} W 复核"
                            );
                        }
                    }
                }
            }
            // D-541：受电功率取不到时用的是整机最大功耗（同义不同名），必须让看结果的人知道数是怎么来的
            let fallback_models: Vec<String> = {
                let mut v: Vec<String> = set
                    .rows
                    .iter()
                    .filter(|r| matches!(r.cand.cls.as_deref(), Some("ap") | Some("camera")))
                    .filter(|r| r.cand.supply.get("poe_in_w").copied().unwrap_or(0.0) <= 0.0)
                    .filter(|r| r.cand.supply.get("power_max_w").copied().unwrap_or(0.0) > 0.0)
                    .map(|r| r.cand.sku.clone())
                    .collect();
                v.sort();
                v.dedup();
                v
            };
            if !fallback_models.is_empty() {
                println!(
                    "  （受电功率按整机最大功耗计：{}。这些机型官网没写受电标准，\n    整机最大功耗就是它的受电需求——同义不同名，不是猜的）",
                    fallback_models.join("、")
                );
            }
            let f = check_poe_budget(if supplied { Some(supply) } else { None }, need);
            match f {
                Some(f) => {
                    println!(
                        "  [{}] {}：{}",
                        f.code,
                        if f.severity == ictwb_consistency::Severity::Block { "拦" } else { "提示" },
                        f.detail
                    );
                    if f.code == "POWER_UNKNOWN" {
                        println!(
                            "    这份方案要给 {powered_downstream} 台设备走网线供电（{basis}），但供电侧算不出来。\n    要么换一台带 PoE 的接入交换机，要么确认这些设备不走网线供电。"
                        );
                    }
                    if f.code == "POE_BUDGET_SHORT" {
                        // 参考机型取「台数最多的那一层」（现场就是接入层）；
                        // 取「预算最大的那台」会指到核心去，建议就变成"核心要 9 台"，那是错话。
                        if let (Some(need_w), Some((best_per, best_qty, best_label))) = (
                            need,
                            per_unit
                                .iter()
                                .max_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))),
                        ) {
                            let now = *best_qty;
                            if *best_per > 0.0 {
                                let need_units = (need_w / best_per).ceil() as u32;
                                if need_units > now {
                                    // round 328：这单可能根本没有接入层（终端直接压在汇聚上），
                                    // 再喊「接入层」会让人以为漏写了一行。一律说「带终端的那一层」。
                                    println!(
                                        "    按每台 {best_per:.0} W 算（参考「{best_label}」），带终端的那一层至少要 {need_units} 台（现在 {now} 台）；也可以换 PoE 预算更大的机型。"
                                    );
                                } else {
                                    println!("    可以换 PoE 预算更大的接入交换机，或把接入拆成更多台分摊。");
                                }
                            }
                        }
                    }
                    if f.severity == ictwb_consistency::Severity::Block {
                        blocked = true;
                    }
                }
                None => {
                    // round 335（用户 2026-12-12 拍板「优先用真实受电功率」，并要求把临界值说出来）：
                    // 口径改成真实功率后，省钱和省风险贴得很近——余量不足两成时单独点一句，
                    // 免得「够」这个字让客户以为还有富余（上电峰值、线损、后期加机器都吃这点余量）。
                    let thin = need.map(|n| n > 0.0 && supply < n * 1.2).unwrap_or(false);
                    if thin {
                        let n = need.unwrap_or(0.0);
                        println!(
                            "  [POE_MARGIN_THIN] 提示：{basis}，供给 {supply:.0} W——余量只有 {:.0}%（不到两成），上电峰值 / 后期加机器要留意；要更稳就换 PoE 预算更大的一档",
                            (supply - n) / n * 100.0
                        );
                    }
                    println!("  PoE 预算够：{basis} ≤ 供给 {supply:.0} W");
                }
            }
        }

        // 单口 PoE 能力：大功率 AP 挂在只给 15W 的口上，整机预算再够也是起不来
        {
            let max_pd = set
                .rows
                .iter()
                .filter(|r| r.cand.cls.as_deref() == Some("ap"))
                .filter_map(|r| pd_watts(&r.cand.supply))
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

        // 端口账：标称电口数不等于能给下游用的口数（上联要占口）。
        //
        // D-490（N-174-1）：判据改成「落点 + 接入合计」双判，两条都成立才放行。
        // 引擎没有拓扑，所以按**台数最少的交换层**近似核心/汇聚（现场就是一两台核心、
        // 若干台接入），其余层当接入层，下游（AP/摄像头）挂在接入层上。
        //   · 落点：端口最多的那一层要能独自装下全部下游（保证这单有个能直挂的层）；
        //   · 接入合计：所有接入层（非核心层）的可用口合计 ≥ 下游台数。
        // 只看「最大层」会放过「48 口核心 + 4×8 接入 + 30 台 AP」——核心 47≥30 通过，
        // 可 AP 实际只能挂接入层，28 口装 30 台，现场插不下（p6b）。
        // 只看「逐层都判」会把「48 口核心 + 6×24 接入 + 130 台 AP」拦死——核心不挂终端（p1）。
        // 单层需求时两种写法退化成同一条：这一层自己必须装得下。
        {
            // review 292 P2：这本账原来只数 AP / 摄像头，**不认无线控制器**——
            // 13 台 9 口机（净 8/台 = 104 口）+ 104 台 AP + 自动补 1 台 AC，
            // AC 要第 105 个口，`check_links` 那本层间账算进去了、这本 PORT_SHORT 账没算，
            // 结果一句提示都没有、方案当成品交付（`t292_acport`）。
            // AC 有交换层时挂交换机（与 `ensure_gateway` 的 `ac_units`、`link.rs` 的建边同口径），
            // 所以这里把 AC 台数并进下游；纯 AP 单没有 sw_layers，整段直接跳过，不受影响。
            let terminals: u32 = set
                .rows
                .iter()
                .filter(|r| matches!(r.cand.cls.as_deref(), Some("ap") | Some("camera")))
                .map(|r| r.qty)
                .sum();
            let controllers: u32 = set
                .rows
                .iter()
                .filter(|r| r.cand.cls.as_deref() == Some("ac"))
                .map(|r| r.qty)
                .sum();
            let downstream: u32 = terminals + controllers;
            if downstream > 0 {
                // (台数, 可用口, 电口合计, 标签)
                let mut sw_layers: Vec<(u32, f64, f64, String)> = Vec::new();
                for row in &set.rows {
                    if !matches!(row.cand.cls.as_deref(), Some("switch") | Some("chassis")) {
                        continue;
                    }
                    if let Some(c) = row.cand.supply.get("copper_ports") {
                        let total = c * f64::from(row.qty);
                        let usable = total - f64::from(row.qty);
                        sw_layers.push((row.qty, usable, total, row.label.clone()));
                    }
                }
                if !sw_layers.is_empty() {
                    // round 328（自查造单 `t328_ap_on_agg`）：核心 1 + 汇聚 4 + 200 台 AP，
                    // 需求里**没有接入层**，200 台终端全压在 4 台汇聚上。提示只喊「接入层至少要 20 台」，
                    // 客户回头找「接入层」那一行——单里并没有。多层单缺接入层、且真的装不下时，先把这件事说出来
                    // （装得下就不说，否则每个「核心 + 汇聚 + 20 台 AP」的健康单都会多一句废话）。
                    let no_access_row = !demand.lines.iter().any(|l| {
                        matches!(l.class.as_deref(), Some("switch") | Some("chassis"))
                            && ictwb_ingest::plan::effective_layer(&l.label, l.layer.as_deref())
                                == Some("access")
                    });
                    let mut said_missing_access = false;
                    // 核心 = 台数最少的层；台数并列时取口数多的那层当核心
                    let mut order: Vec<usize> = (0..sw_layers.len()).collect();
                    order.sort_by(|&a, &b| {
                        sw_layers[a]
                            .0
                            .cmp(&sw_layers[b].0)
                            .then_with(|| sw_layers[b].2.partial_cmp(&sw_layers[a].2).unwrap_or(std::cmp::Ordering::Equal))
                    });
                    let core = order[0];
                    let core_usable = sw_layers[core].1;
                    let core_label = &sw_layers[core].3;
                    // 接入层合计：只有一层时就是它自己
                    let access_total: f64 = if sw_layers.len() == 1 {
                        core_usable
                    } else {
                        order[1..].iter().map(|&i| sw_layers[i].1).sum()
                    };
                    let best_usable = sw_layers.iter().map(|x| x.1).fold(f64::MIN, f64::max);
                    // review 294 P1：控制器只吃它挂的那一层的口，不能拿「终端 + 控制器」
                    // 去比两个不同分母（核心独装 / 接入合计）——两层单里「核心 141 口 + 接入 115 口
                    // + 115 台 AP + 控制器挂核心」会被误拦，提示还自打脸。
                    // 挂哪一层 = 口最多的那层（`link.rs` 建边同一规则）。
                    let host_is_core = (sw_layers[core].1 - best_usable).abs() < 1e-9;
                    let (widest_need, access_need) = ictwb_ingest::link::port_needs(
                        terminals,
                        controllers,
                        host_is_core,
                    );
                    // review 295 P3 ②：「最大的一层」原来打的是 `core_label`——核心 1×9 口 +
                    // 接入 5×24 口的单，会出现「最大的一层「核心交换机」可用 115 口」，
                    // 115 是接入层的口。取**实际最宽那一行**的标签。
                    let widest_idx = (0..sw_layers.len())
                        .max_by(|&a, &b| {
                            sw_layers[a]
                                .1
                                .partial_cmp(&sw_layers[b].1)
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                        .unwrap_or(0);
                    let widest_label = &sw_layers[widest_idx].3;
                    // round 330（自查造单 `t330b_ap100_short1`）：只报「差 1 口」，客户不知道下一步该干什么。
                    // 按这一层现在这台机型的「每台净口数」把「至少要几台」算出来——能算就写，
                    // 算不出来（机型没登记电口）就闭嘴，不猜。
                    let add_units = |label: &str, usable: f64, qty: u32, need: u32| {
                        if qty == 0 || need == 0 {
                            return;
                        }
                        let per = usable / f64::from(qty);
                        if per <= 0.0 {
                            return;
                        }
                        let units = (f64::from(need) / per).ceil() as u32;
                        if units > qty {
                            println!(
                                "    按「{label}」现在这台机型算（每台净 {per:.0} 口），这一层至少要 {units} 台才装得下（现在 {qty} 台）；或者换口更多的机型，把台数压回来"
                            );
                        }
                    };
                    let d = f64::from(widest_need);
                    if best_usable + 1e-9 < d {
                        // review 295 P3 ①：没有控制器时别再写「（含控制器 0 台）」。
                        let ac_hint = if controllers > 0 {
                            format!("（含控制器 {controllers} 台）")
                        } else {
                            String::new()
                        };
                        // 没有任何一层能独自装下：连落点都没有，这条优先报
                        println!(
                            "  [PORT_SHORT] 拦 · 端口账：最大的一层「{widest_label}」可用 {best_usable:.0} 口（已扣每台 1 口上联），下游要 {widest_need} 台{ac_hint}"
                        );
                        add_units(
                            widest_label,
                            sw_layers[widest_idx].1,
                            sw_layers[widest_idx].0,
                            widest_need,
                        );
                        if no_access_row && terminals > 0 && sw_layers.len() >= 2 && !said_missing_access {
                            println!(
                                "    这单没有单独的接入层：{terminals} 台终端直接压在交换层上，要装下只能把带终端那一层的台数加够，或另加一行接入交换机"
                            );
                            said_missing_access = true;
                        }
                        blocked = true;
                    } else if access_total + 1e-9 < f64::from(access_need) {
                        let d = f64::from(access_need);
                        let access_names: Vec<&str> = if sw_layers.len() == 1 {
                            vec![core_label.as_str()]
                        } else {
                            order[1..].iter().map(|&i| sw_layers[i].3.as_str()).collect()
                        };
                        println!(
                            "  [PORT_SHORT] 拦 · 端口账：下游要挂接入层（{}），可用 {access_total:.0} 口（已扣上联），要 {access_need} 台，差 {:.0} 口——核心层口再多也替不了",
                            access_names.join(" / "),
                            d - access_total
                        );
                        // 接入层可能有多行：按各行合计的「每台净口数」估要加几台（加权，不按单行猜）
                        {
                            let acc_idx: Vec<usize> = if sw_layers.len() == 1 {
                                vec![core]
                            } else {
                                order[1..].to_vec()
                            };
                            let qty: u32 = acc_idx.iter().map(|&i| sw_layers[i].0).sum();
                            let usable: f64 = acc_idx.iter().map(|&i| sw_layers[i].1).sum();
                            add_units(
                                if access_names.len() == 1 { access_names[0] } else { "接入层各行合计" },
                                usable,
                                qty,
                                access_need,
                            );
                        }
                        if no_access_row && terminals > 0 && sw_layers.len() >= 2 && !said_missing_access {
                            println!(
                                "    这单没有单独的接入层：{terminals} 台终端直接压在交换层上，要装下只能把带终端那一层的台数加够，或另加一行接入交换机"
                            );
                            said_missing_access = true;
                        }
                        blocked = true;
                    }
                }
            }
        }

        // 上联通道（D-455）：端口账只保证下游插得下，不保证两层之间接得上。
        // round 540（收 T28 P2-535-1）：判据换成连接表的**真实父边**（`link::uplink_findings`）。
        // 原来这段拿 `set.rows` 的相邻两行当上下层，与 `build_links` 是两套拓扑：只把一行
        // 「弱电交换机」放到最前面，经济档就被判 `UPLINK_NONE` 不可交付；挪到第 5 位就正常出，
        // 而连接表里根本没有那条边。现在没有父边就不判。
        for f in ictwb_ingest::link::uplink_findings(set) {
            println!(
                "  [{}] {}：{}↔{} {}",
                f.code,
                if f.blocked { "拦" } else { "提示" },
                f.up,
                f.down,
                f.detail
            );
            if f.blocked {
                blocked = true;
            }
        }

        let mut devs: Vec<Deviation> = set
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
        // review 302 建议④：**网关净下联口不够也是偏离**，不能只活在【连接】那行散文里。
        // 同一份输出里「板卡超配」走正规偏离、「网关差 4 个口」只在括号里——客户导出表格后
        // 只看得到前者。两边同源：口径取自 `link::gateway_port_shortfalls`，与提示句同一个函数。
        {
            let links = ictwb_ingest::link::build_links(set);
            // 与上面【连接】那行同源：只取电口（review 304 P2-1）。
            let widest_gw = (ictwb_ingest::plan::gateway_widest_ports(&cands).0 - 1.0).max(0.0);
            // review 304 P2-2：≥2 台网关的单拓扑没定，不判口够不够（判据数计划行，不能数 links）。
            let gw_rows = set
                .rows
                .iter()
                .filter(|r| matches!(r.cand.cls.as_deref(), Some("gateway") | Some("router")))
                .count();
            for (from, cap, uplinks, wider_ok) in
                ictwb_ingest::link::gateway_port_shortfalls(&links, Some(widest_gw), gw_rows)
            {
                devs.push(Deviation {
                    item: format!("{from} 下联口缺口"),
                    direction: Direction::Below,
                    magnitude: format!(
                        "净下联 {cap:.0} 个，要接 {uplinks:.0} 台（差 {:.0} 个）",
                        uplinks - cap
                    ),
                    // 别写「已按最宽选」——这台可能不是最宽的那台（实测有 4 口的选中），
                    // 断言没发生的事比不说更糟。只陈述两个数：这台几个口、库里最宽几个口。
                    basis: format!(
                        "本单这台净下联 {cap:.0} 个口，库里最宽的网关净下联 {widest_gw:.0} 个口"
                    ),
                    impact: match wider_ok {
                        Some(w) => format!(
                            "换净下联 {w:.0} 个口的那台就够；不换的话下游要改串联或中间加一台交换机"
                        ),
                        None => {
                            "本单能选的网关都装不下：下游要改串联，或中间加一台交换机".to_string()
                        }
                    },
                    needs_human: true,
                });
            }
        }
        // D-528（用户 2026-12-09 定「算，交付页标注」）：千兆光口靠万兆口插千兆模块顶上。
        // 这不是缺陷（万兆口速率向下兼容），但客户清单里「千兆光口 24」和实物口型不一致，
        // 不标出来就是让人到货才发现插的是降速模块。
        for row in &set.rows {
            let Some(n) = row.cand.supply.get("gig_via_10g").copied().filter(|v| *v > 0.0) else {
                continue;
            };
            let n40 = row.cand.supply.get("gig_via_40g").copied().unwrap_or(0.0);
            if n40 > 0.0 {
                println!(
                    "  [降速] {} 千兆光口不足：{:.0} 个用万兆口插千兆模块、{:.0} 个用 40G 口拆 4×10G 再降速——端口数是够的，但高速口被占用，且需额外配 40G 转 4×10G 拆分线",
                    row.label, n - n40, n40
                );
            } else {
                println!(
                    "  [降速] {} 千兆光口不足，其中 {:.0} 个靠万兆口插千兆模块承担——端口数是够的，但实际是降速使用，接线与选模块时按万兆口算",
                    row.label, n
                );
            }
            devs.push(Deviation {
                item: format!("{} 千兆光口降速使用", row.label),
                direction: Direction::Below,
                magnitude: {
                    let n40 = row.cand.supply.get("gig_via_40g").copied().unwrap_or(0.0);
                    if n40 > 0.0 {
                        format!("{:.0} 个千兆光口由万兆口降速承担，另有 {:.0} 个由 40G 口拆 4×10G 承担", n - n40, n40)
                    } else {
                        format!("{n:.0} 个千兆光口由万兆口降速承担")
                    }
                },
                basis: "官网该机型千兆 SFP 光口数不足，万兆口向下兼容千兆模块；40G 口可按 4×10G 拆分".into(),
                impact: "端口满足但占用万兆口；后续要上万兆链路时这些口已被占用".into(),
                needs_human: false,
            });
        }
        // D-525：容量 / 转发率排第三，不进淘汰线，但缺口必须记账。
        // 用户拍板的口径：差 2 倍以内直接配、写偏离；超过 2 倍仍配盒式（不自动换框式），
        // 但要醒目提示「性能缺口大，建议改框式求确认」。
        for l in &demand.lines {
            let Some(row) = set.rows.iter().find(|r| r.label == l.label) else { continue };
            for e in &l.expect {
                // D-899：交换机功能类软约束是布尔项（支持/不支持），不是容量数值；
                // 行内 note 已统一写「[偏离] 软约束未满足」，这里不能再按容量算倍数/建议改框式。
                if ictwb_ingest::plan::is_soft_feature_slot(&e.slot) {
                    continue;
                }
                // D-561（round 200 Q2，P1 侧门）：这里原来只放行「交换容量 / 包转发率」两项，
                // 其它期望项（比如「上联 2 个万兆」）**取不到值就彻底沉默**——
                // ONU 明明没有独立万兆上联位，却被选中、交付页一个字不提。
                // 现在所有期望项都要有落点：满足不说、差的写偏离、取不到值写「无法核实」。
                let perf_pair =
                    e.slot == "switch_capacity_gbps" || e.slot == "forwarding_mpps";
                let (Some(have), true) = (row.cand.supply.get(&e.slot).copied(), e.demand > 0.0)
                else {
                    continue;
                };
                if have + 1e-9 >= e.demand {
                    continue;
                }
                let ratio = e.demand / have.max(1e-9);
                if ratio <= 2.0 {
                    continue;
                }
                devs.push(Deviation {
                    item: format!("{} {}缺口", row.label, slot_cn(&e.slot)),
                    direction: Direction::Below,
                    magnitude: format!("{ratio:.1} 倍（需求 ≥{:.0}，实配 {:.0}）", e.demand, have),
                    basis: "性能排第三优先级：形态与端口先满足，容量不淘汰只记账".into(),
                    impact: "性能缺口大，重载下可能成为瓶颈；建议改框式，需与客户确认".into(),
                    needs_human: true,
                });
            }
        }
        // D-496：**端口规格超出需求，必须注明**（D-019 / R-10）。
        // p6b 实测：需求写「8 口接入交换机」，30 台 AP 用 4 台 8 口机装不下（28 口 < 30），
        // 引擎换成 16 口机解决了容量——这个做法本身没错，但**它比客户写的规格大了一档**，
        // 招标里「8 口」往往是写死的，不注明就等于偷偷改了客户的规格书。
        for row in &set.rows {
            // D-525 / round 183 P2：装配产物的「端口规格」偏离由「板卡超配」负责，
            // 两条同时出就是同一件事报两遍（案例 8 同一层出了两条 12.0 倍）。
            if row.cand.assembly.is_some() {
                continue;
            }
            let Some(l) = demand.lines.iter().find(|l| l.label == row.label) else { continue };
            // round 320（三园区自查造单 `t320_campus`）：这条偏离的意思是「客户在标书里写死了 8 口，
            // 我们给了 16 口」——可网关那行的「要几口」根本不是客户写的：
            // 要么整行是引擎补的（`auto_added`），要么口数是 `require_ports_for_explicit_gateway`
            // 按「下游台数 + 1 个上行」倒算出来的。拿引擎自己算出来的 3 口去比库里的 5 口，
            // 就变成「1.7 倍、需人工确认」——健康单上凭空一条偏离，还占人工确认的位置。
            // 网关/路由器品类本身只有固定几档口数，1.7 倍没有降价空间，不该进偏离。
            if l.auto_added
                || matches!(row.cand.cls.as_deref(), Some("gateway") | Some("router"))
            {
                continue;
            }
            let need = l.hard.iter().find_map(|r| match r.kind {
                Kind::AtLeast(v) if r.slot == "copper_ports" => Some(v),
                _ => None,
            });
            let (Some(need), Some(sup)) = (need, row.cand.supply.get("copper_ports").copied())
            else {
                continue;
            };
            if need > 0.0 && sup / need > 1.5 {
                devs.push(Deviation {
                    item: format!("{} 端口规格", row.label),
                    direction: Direction::Above,
                    magnitude: format!("{:.1} 倍（需求 {need:.0} 口，配 {sup:.0} 口）", sup / need),
                    basis: "选型结论：硬约束只要求 ≥N 口，引擎按下游容量选了更大的机型".into(),
                    impact: "口数用不满、价格偏高；若招标/清单写死了口数，这属于偏离规格".into(),
                    needs_human: true,
                });
            }
        }
        // D-525 / round 183 P2：免主控原来只在装配说明里写一句，不进偏离、不进门禁。
        // 反过来「多买 24 个电口」却要【需人工确认】——轻重倒了。
        // 免主控是拿「业务板兼管理」换价钱，业务板坏了整机失管，必须让客户看见并签字。
        for row in &set.rows {
            if !row.cand.no_engine {
                continue;
            }
            devs.push(Deviation {
                item: format!("{} 免独立主控", row.label),
                // round 184 P2-3：这是**少配**（低于常规配置），不是「高于需求」。
                // 方向标错会让审阅人以为这一项是能力富余，恰好把风险看反。
                direction: Direction::Below,
                magnitude: "少配 1 块主控（管理功能由业务板承担，官网参数无独立管理槽）".into(),
                basis: "机箱官网「模块插槽」原值只有电源与业务板槽".into(),
                impact: "省一块主控的钱；代价是业务板故障时整台设备失管，现场要有备板".into(),
                needs_human: true,
            });
        }
        // D-524（round 182 P1）：板卡超配原来是装配说明里的一句话——同一次输出里
        // 「板卡超配 6.5 倍」出现 4 次，`[偏离]` 0 条、`需人工确认` 0 条；
        // 而 2 倍端口超配是正规偏离。同一个「超配」不能有两套登记方式：
        // 板卡按整块买、降不了档，客户清单若写死口数这就是偏离规格，必须走同一条路。
        for row in &set.rows {
            for (slot, need, total) in &row.cand.over {
                let cn = match slot.as_str() {
                    "copper_ports" => "电口",
                    "copper_gige_ports" => "千兆电口",
                    "fiber_ports" => "千兆光口",
                    "fiber_10g_ports" => "万兆光口",
                    other => other,
                };
                devs.push(Deviation {
                    item: format!("{} 板卡超配", row.label),
                    direction: Direction::Above,
                    magnitude: format!(
                        "{:.1} 倍（{cn}：单台需求 {need:.0} 口、单台板卡 {total:.0} 口）",
                        total / need
                    ),
                    basis: "线卡按整块出货，没有更小规格的板可选".into(),
                    impact: "口数用不满、价格偏高；若招标/清单写死了口数，这属于偏离规格".into(),
                    needs_human: true,
                });
            }
        }
        // D-770 / D-828：给交付行补齐客户栏位（满足情况 / 偏离说明 / 缺口处置）；价格性质、其余缺口与找谁要仍内部留痕。
        // 行序与 set.rows 一一对应；模块/授权等追加行保持默认「满足 / 准价」。
        for (i, row) in set.rows.iter().enumerate() {
            let Some(l) = lines.get_mut(i) else { break };
            let matched: Vec<&Deviation> = devs
                .iter()
                .filter(|d| {
                    let it = d.item.trim();
                    it == row.label || it.starts_with(&format!("{} ", row.label))
                })
                .collect();
            l.deviation_note = matched
                .iter()
                .map(|d| deviation_note(d))
                .collect::<Vec<_>>()
                .join("；");
            let is_est = demand
                .lines
                .iter()
                .find(|d| d.label == row.label)
                .is_some_and(|d| !d.auto_added && d.hard.is_empty() && d.expect.is_empty());
            l.price_nature = if is_est {
                PriceNature::Estimate
            } else {
                PriceNature::Exact
            };
            let has_alt = row.sub_to.is_some()
                || row.note.as_deref().is_some_and(|n| n.contains("替代"));
            let downgraded = matched
                .iter()
                .any(|d| d.item.contains("降速") || d.item.contains("缺口"));
            let needs_human = matched.iter().any(|d| d.needs_human);
            let note_like = row.note.is_some()
                || row.label.starts_with("按整网常规补的")
                || demand
                    .lines
                    .iter()
                    .find(|d| d.label == row.label)
                    .is_some_and(|d| d.auto_added);
            let (gap, who) = if has_alt {
                (Some(GapDisposition::HasAlternative), "售前确认是否改用替代型号")
            } else if downgraded {
                (Some(GapDisposition::Downgraded), "客户确认是否接受降档")
            } else if needs_human || is_est {
                (Some(GapDisposition::Pending), "客户确认")
            } else if note_like {
                (Some(GapDisposition::Note), "售前复核")
            } else {
                (None, "")
            };
            l.gap_disposition = gap;
            l.who_to_ask = who.to_string();
            l.conformity = if !matched.is_empty() {
                Conformity::Deviated
            } else if is_est || matches!(gap, Some(GapDisposition::Pending)) {
                Conformity::Pending
            } else {
                Conformity::Satisfied
            };
        }
        // 自洽没过就不导出——UI 侧也没有绕过的口子（R-07 / D-430）
        let rows = match export_rows(&lines, &devs, !blocked) {
            Ok(r) => r,
            Err(e) => {
                // round 518（T28 P2-516-3）：原来不管哪种导出错误都打成「自洽校验未过」。
                // `Empty`（本单所有行都是待定/没有可配的行）根本不是自洽问题——这样写等于
                // 把「还没定价」说成「方案接不上」，客户和工程师都会照错的方向去查。
                match &e {
                    ictwb_delivery::ExportError::Empty => {
                        println!("  本档没有可交付的行：这一单的项都还没法定价（见上面「未计入报价」/待定清单），不是自洽校验没过");
                    }
                    ictwb_delivery::ExportError::NotSelfConsistent => {
                        println!("  不可交付（自洽校验未过）");
                    }
                    ictwb_delivery::ExportError::IncompleteDeviation { item, missing } => {
                        println!("  不可交付（偏离没写全）：「{item}」缺 {}", missing.join(" / "));
                    }
                    ictwb_delivery::ExportError::ForbiddenExternalField { detail } => {
                        println!("  不可交付（对外白名单不通过）：{detail}");
                    }
                }
                if out_prefix.is_some() {
                    let fp = plan_fingerprint(&lines, &devs);
                    let reason = export_error_text(&e);
                    record_plan_audit(&audit_path, set.tier.key(), ExportView::Internal, &fp, false, &reason, &mut audit_failed);
                    record_plan_audit(&audit_path, set.tier.key(), ExportView::External, &fp, false, &reason, &mut audit_failed);
                }
                // 连接账照样打：自洽没过往往正是「接不上」或「口不够」，客户要看的就是这句
                print_links(set, true, &demand, &cands, &mut link_said);
                continue;
            }
        };
        for r in &rows {
            println!("  {}", r.join(","));
        }
        for row in &set.rows {
            if let Some(n) = &row.note {
                // 组合型整机与「替代表换过型号」是两码事，别混成一个标签
                let tag = if n.contains("组合型整机") { "[装配]" } else { "[替代]" };
                if n.contains("软约束未满足") {
                    println!("  {n}");
                } else {
                    println!("  {tag} {n}");
                }
            }
        }
        for n in &mod_notes {
            println!("  [光模块] {n}");
        }
        // round 444（P3-427-3）：复用口进结果页。被**选中**的整机只要有复用口，就把真实物理口数写出来；
        // 以前这句只在「被端口合计淘汰」时出现，客户买了之后翻说明书才发现口数对不上。
        for row in &set.rows {
            let combo = row.cand.supply.get("combo_ports").copied().unwrap_or(0.0);
            let combo10g = row.cand.supply.get("combo_10g_ports").copied().unwrap_or(0.0);
            if let Some(line) = ictwb_ingest::plan::port_ledger_line(
                row.cand.supply.get("copper_ports").copied().unwrap_or(0.0),
                row.cand.supply.get("fiber_ports").copied().unwrap_or(0.0),
                combo,
                combo10g,
            ) {
                println!("  [端口账] {}：{}", row.label, line);
            }
            // round 543（收 T28 round 535 的 Combo 裁定第②条）：需求没提复用口时，
            // 这台机器上还没派上用场的复用口必须写在页面上——否则等于静默丢弃
            // （客户以为 16 电口就是全部，其实还有 4 个能当电口或光口用）。
            // 反过来，需求写了复用口、这台却一个都没登记，也不能沉默。
            // 两段都放在 `if let` 外面：没有 [端口账] 行时（这台没登记复用口）同样要说。
            let wants_combo = demand
                .lines
                .iter()
                .find(|l| l.label == row.label)
                .map(|l| {
                    let in_hard = l
                        .hard
                        .iter()
                        .any(|h| h.slot == "combo_ports" || h.slot == "combo_10g_ports");
                    let in_expect = l
                        .expect
                        .iter()
                        .any(|e| e.slot == "combo_ports" || e.slot == "combo_10g_ports");
                    in_hard || in_expect
                })
                .unwrap_or(false);
            if wants_combo && combo <= 0.0 && combo10g <= 0.0 {
                println!(
                    "  [端口账] {}：需求写了复用口，但这台的复用口数**库里没登记**——没参与选型，装机前要按官网核实际有几个",
                    row.label
                );
            }
            if !wants_combo && combo > 0.0 {
                println!(
                    "  [端口账] {}：还有 {combo:.0} 个千兆复用口**本单没用上**（需求没写要复用口）——可当电口或光口，二选一，别当成额外电口算",
                    row.label
                );
            }
            if !wants_combo && combo10g > 0.0 {
                println!(
                    "  [端口账] {}：还有 {combo10g:.0} 个万兆复用口**本单没用上**（需求没写要复用口）——可当万兆电口或万兆光口，二选一",
                    row.label
                );
            }
        }
        // D-517：可降项（非招标单的交换容量 / 包转发率）不淘汰，但账必须写清楚：
        // 要求多少、实配多少、差多少。不写这一行，就等于偷偷把客户的指标降了。
        for l in &demand.lines {
            let Some(row) = set.rows.iter().find(|r| r.label == l.label) else {
                continue;
            };
            for e in &l.expect {
                // D-899：交换机功能类软约束已由行内 note 写偏离，不再按容量口径打「无法核实」。
                if ictwb_ingest::plan::is_soft_feature_slot(&e.slot) {
                    continue;
                }
                // D-561（round 200 Q2，P1 侧门）：这一循环原来只放行「交换容量 / 包转发率」两项，
                // 其它期望项（典型如「上联 2 个万兆」）连打印都不进——ONU 没有独立万兆上联位，
                // 被选中后交付页一个字不提。现在所有期望项都要有落点：
                // 满足不说 → 差多少写偏离 → 取不到值写「无法核实」，不允许沉默。
                if e.demand <= 0.0 {
                    continue; // 没写要求值就不算期望项，别造噪声
                }
                let perf_pair =
                    e.slot == "switch_capacity_gbps" || e.slot == "forwarding_mpps";
                let cn = slot_cn(&e.slot);
                // round 488（review 487 P3-487-2，P2）：端口类期望是**整单合计**，实配是**单台**——
                // 拿合计去比单台，10 台 × 24 口（240 口）会报「要求 ≥240、实配 24、缺口 10 倍」。
                // 端口槽位一律按「单台 × 台数」比；容量 / 转发率仍是单台指标，不乘。
                let have = row.cand.supply.get(&e.slot).copied().map(|h| {
                    if e.slot.ends_with("_ports") {
                        h * (row.qty.max(1) as f64)
                    } else {
                        h
                    }
                });
                match have {
                    Some(have) if e.demand > 0.0 && have + 1e-9 < e.demand => {
                        let ratio = e.demand / have.max(1e-9);
                        if ratio > 2.0 {
                            println!(
                                "  ⚠【醒目】{} {}：要求 ≥{:.0}，实配 {:.0}（差 {:.0}，缺口 {:.1} 倍）——性能缺口大，建议改框式，需与客户确认",
                                row.label,
                                cn,
                                e.demand,
                                have,
                                e.demand - have,
                                ratio
                            );
                        } else {
                            println!(
                                "  [可降] {} {}：要求 ≥{:.0}，实配 {:.0}（差 {:.0}，缺口 {:.1} 倍）——2 倍以内直接配，不是废标线就可以接受",
                                row.label,
                                cn,
                                e.demand,
                                have,
                                e.demand - have,
                                ratio
                            );
                        }
                    }
                    None => {
                        if perf_pair {
                            println!(
                                "  [可降] {} {}：要求 ≥{:.0}，这台官网没有这项数据——请人工核对",
                                row.label, cn, e.demand
                            );
                        } else {
                            // 非性能项取不到值，不能当成「满足」，也不能当成「差多少」——
                            // 按 D-561 通例：一律写「无法核实」，让人去看。
                            println!(
                                "  [无法核实] {} {}：要求 ≥{:.0}，这台官网没有这项数据——满足与否判断不了，请人工核对",
                                row.label, cn, e.demand
                            );
                        }
                    }
                    _ => {}
                }
            }
        }
        // D-496：偏离不打印就等于没注明——用户看不到，导出表里也只有列名没有值
        for d in &devs {
            println!(
                "  [偏离] {}：{}（依据：{}）。影响：{}{}",
                d.item,
                d.magnitude,
                d.basis,
                d.impact,
                if d.needs_human { "【需人工确认】" } else { "" }
            );
        }
        // round 424：机框被选进非核心层（接入 / 汇聚）必须出声。
        // 422 摘掉作废行之后，16 台「≥44 光口」的接入层最后只剩机框方案，成本翻到 38 万；
        // 报告当时只有一行装配说明，客户看不到「这层原本该买固定口机、现在买的是一台台机框」。
        // 不是不让选——是没有固定机可选时的兜底，必须写清代价并给出人工确认的口子。
        // round 425（收 P3-423-1）：只点「这层是机框」不够——审查方要的是量级与建议，
        // 客户得一眼看出「这层花了多少、比固定机贵几倍、该补采什么」。倍数只在能给出
        // 本层固定口机参考价时才算（拿同层需求口数去引擎池里找最便宜的固定机）；
        // 算不出就只说成本，不编倍数。
        let chassis_rows: Vec<&ictwb_ingest::plan::PlanRow> = set
            .rows
            .iter()
            .filter(|r| r.cand.assembly.is_some())
            .filter(|r| !layer_is_core_or_agg(&r.label))
            .collect();
        if !chassis_rows.is_empty() {
            let mut parts: Vec<String> = Vec::new();
            for r in &chassis_rows {
                let layer_cost = r.cand.cost * f64::from(r.qty);
                // 本层需求口数：从同名需求行的硬约束里取光口/电口最大值，用于说清「缺多大的固定机」
                let need = demand
                    .lines
                    .iter()
                    .find(|l| l.label == r.label)
                    .map(|l| {
                        l.hard
                            .iter()
                            .filter(|h| h.slot == "fiber_ports" || h.slot == "fiber_10g_ports")
                            .filter_map(|h| match h.kind {
                                ictwb_match::Kind::AtLeast(n) => Some(n),
                                _ => None,
                            })
                            .fold(0.0_f64, f64::max)
                    })
                    .unwrap_or(0.0);
                let mut one = format!(
                    "{}×{}，该层成本 {:.0} 元",
                    r.label, r.qty, layer_cost
                );
                if need > 0.0 {
                    one.push_str(&format!(
                        "（需要 ≥{need:.0} 个光口，库里没有能真正给到的固定口机，所以要 {} 台机框）",
                        r.qty
                    ));
                }
                parts.push(one);
            }
            println!(
                "  ⚠【需人工确认】这些层选到机框（组合型整机）：{}——机框+板卡按整机容量选中，\
                 成本与部署形态都和固定口机不同（要插板、占机柜）；接受就按此出，\
                 不接受请补采固定口数够的机型，或让客户把光口需求改成模块化扩展",
                parts.join("；")
            );
        }
        // round 187 P1：成本未知的层不能静默按 0 混进合计——那等于把未知当已知。
        let cost_unknown: Vec<&str> = lines
            .iter()
            .filter(|l| l.unit_cost <= 0.0)
            .map(|l| l.layer.as_deref().unwrap_or("（未命名层）"))
            .collect();
        // round 437（P3-435-1）：合计成本里不含 25G/40G/100G 模块价，合计这一行必须自己说，
        // 不能让读者从提示区去猜（提示区可能被折叠，合计这一行永远在第一屏）。
        let high_tag = if mod_high > 0 {
            format!("（**不含** {mod_high} 个 25G/40G/100G 光口的模块价）")
        } else {
            String::new()
        };
        if cost_unknown.is_empty() {
            println!(
                "  合计单价 {:.2} / 合计成本 {:.2}{high_tag}",
                tot.price, tot.cost
            );
        } else {
            println!(
                "  合计单价 {:.2} / 合计成本 {:.2}（另有 {} 层成本未知、未计入：{}）",
                tot.price,
                tot.cost,
                cost_unknown.len(),
                cost_unknown.join("、")
            );
            println!(
                "  ⚠ 这些层在报价单里没有成本价，合计成本**不含**它们——不能拿这个合计当成交价依据；补上成本价再重跑"
            );
        }
        for (label, skus) in &pin_dropped {
            // review 262 建议②（一半）：客户把别的层也写成同名（比如 AP 行也叫「OLT」），
            // 按 label 找第一条会撞到那个品类，点时说出的是 AP 型号——先认光层的行。
            let row = set
                .rows
                .iter()
                .find(|r| &r.label == label && r.cand.cls.as_deref() == Some("olt"))
                .or_else(|| set.rows.iter().find(|r| &r.label == label));
            let Some(row) = row else { continue };
            // 另一半：这行提示是三档各打一次，同一（层名, 出的型号）说一遍就够；
            // 三档真的出了不同型号时各说各的，不许拿首档那句代表全部。
            // review 272 建议①：去重再带上「点名清单」——同一层同一型号理论上不会对应两份
            // 点名，但多层单修好之后真可能出现「同名层、不同点名都被换成同一台」，那时只按
            // (层名, 型号) 去重会把第二种点名吞掉。
            let key = (label.clone(), row.cand.sku.clone(), skus.clone());
            if pin_said.contains(&key) {
                continue;
            }
            pin_said.push(key);
            println!(
                "  ⚠ {} 这行出的是 {}，不是你点的型号（你点的是 {}）——这行价格与你预期可能差很多，下单前请确认。",
                label, row.cand.sku, skus.replace(',', " / ")
            );
        }
        // D-570（连接模型，plans/040）：谁接谁、占几个口。只呈现与校验，不改选型与计价。
        print_links(set, blocked, &demand, &cands, &mut link_said);
        // D-522：经济档换了口径，不写这句就等着被问「为什么没挑最便宜的」
        if set.tier == ictwb_tier::Tier::Economy {
            // D-540（用户 2026-12-09 拍板「恢复容差本意」）：容差带内按综合分挑更贴合的机型，
            // 带外才强制按成本；报价始终只在结果页展示、不参与任何比较（R-32 / D-257 / D-343）。
            let tol_pct = economy_cost_tolerance(&cfg) * 100.0;
            println!(
                "  （经济档先圈出「成本比最低成本高出不超过 {tol_pct:.1}%」的机型，\
                 在这一圈里挑**更贴合需求**的那台；出了这一圈就只认便宜。\
                 报价只在结果页展示、不参与任何比较。容差取自 config/weights.json，改值走 D-117）"
            );
        }
        sigs.push((set.tier.label(), set.signature()));
        if let Some(p) = &out_prefix {
            let (path, ext_path) = export_paths(p, set.tier.key());
            let csv = rows_to_csv(&rows);
            let fp = plan_fingerprint(&lines, &devs);
            // 先把两个视图都算出来（同一组守卫，均通过导出函数）；对外追加库外自购行后复核白名单。
            let ext_result = match export_rows_for(&lines, &devs, !blocked, ExportView::External) {
                Ok(mut er) => {
                    er.extend(out_of_scope_extra_rows(&out_of_scope));
                    match validate_external_rows(&er) {
                        Ok(()) => Ok(er),
                        Err(detail) => Err(ExportError::ForbiddenExternalField { detail }),
                    }
                }
                Err(e) => Err(e),
            };
            match write_export_file(&path, &csv) {
                Err(e) => {
                    // 内部写失败：清理本档可能存在的任何文件，避免半份/旧结果被误读。
                    println!("  未写出本档导出文件（写内部 CSV 失败：{e}）；不留下旧结果");
                    withdraw_exports(&[&path, &ext_path]);
                    record_plan_audit(&audit_path, set.tier.key(), ExportView::Internal, &fp, false, &format!("写内部 CSV 失败：{e}"), &mut audit_failed);
                    record_plan_audit(&audit_path, set.tier.key(), ExportView::External, &fp, false, "内部核价写失败，未尝试对外报价", &mut audit_failed);
                }
                Ok(()) => {
                    println!("  已写出 {path}（内部核价，含成本价）");
                    record_plan_audit(&audit_path, set.tier.key(), ExportView::Internal, &fp, true, "已写出内部核价 CSV", &mut audit_failed);
                    match ext_result {
                        Ok(ext_rows) => {
                            let ext_csv = rows_to_csv(&ext_rows);
                            match write_export_file(&ext_path, &ext_csv) {
                                Ok(()) => {
                                    println!("  已写出 {ext_path}（对外报价，不含成本价）");
                                    record_plan_audit(&audit_path, set.tier.key(), ExportView::External, &fp, true, "已写出对外报价 CSV", &mut audit_failed);
                                }
                                Err(e) => {
                                    // 对外写失败：撤回本档内部文件，避免只留半套/旧结果。
                                    println!("  未写出对外报价（写对外 CSV 失败：{e}）；已撤回本档导出文件，不留下旧结果");
                                    withdraw_exports(&[&path, &ext_path]);
                                    record_plan_audit(&audit_path, set.tier.key(), ExportView::External, &fp, false, &format!("写对外 CSV 失败：{e}"), &mut audit_failed);
                                }
                            }
                        }
                        Err(e) => {
                            println!("  未写出对外报价（内部导出已成功，但对外视图守卫失败：{e:?}）");
                            withdraw_exports(&[&ext_path]);
                            let reason = export_error_text(&e);
                            record_plan_audit(&audit_path, set.tier.key(), ExportView::External, &fp, false, &reason, &mut audit_failed);
                        }
                    }
                }
            }
        }
    }

    // D-504：工程单里的「交换容量 X / 包转发率 Y」常是从招标模板整段抄来的，
    // 真实要求只有端口数和 PoE。引擎必须按字面卡（不许自作主张放宽），但**要把代价摆出来**：
    // 不卡这两项能省多少钱、换成哪台。否则客户只看到贵一倍的报价，不知道钱花在哪一项上。
    // 实测：案例 11 卡着「396Gbps/110Mpps」是 42.8 万，松掉这两项是 25.2 万（人工成品 20.9 万）。
    let has_capacity_hard = demand.lines.iter().any(|l| {
        l.hard.iter().any(|r| r.slot == "switch_capacity_gbps" || r.slot == "forwarding_mpps")
    });
    if has_capacity_hard && sets[0].is_structurally_complete() && sets[0].rows.len() == demand.lines.len() {
        let loose_lines: Vec<LineSpec> = demand
            .lines
            .iter()
            .map(|l| LineSpec {
                auto_added: false,
                label: l.label.clone(),
                class: l.class.clone(),
                qty: l.qty,
                hard: l
                    .hard
                    .iter()
                    .filter(|r| r.slot != "switch_capacity_gbps" && r.slot != "forwarding_mpps")
                    .cloned()
                    .collect(),
                expect: l.expect.clone(),
                models: l.models.clone(),
                need_poe_budget: false,
                layer: l.layer.clone(),
            })
            .collect();
        let loose = Demand {
            title: demand.title.clone(),
            lines: loose_lines,
            rules: demand.rules.clone(),
            ctx: demand.ctx.clone(),
            poe_load_w: demand.poe_load_w,
            optical_ok: demand.optical_ok,
            legacy_ethernet: demand.legacy_ethernet,
            uplink_ports_reserved: demand.uplink_ports_reserved,
        };
        let (_, loosesets, _) =
            plan_all_tiers_full(&loose, &cands, &cfg, &known, Some(&subs), &cases, &rig);
        if loosesets[0].rows.len() == sets[0].rows.len() {
            // 合计必须与列出来的明细**同一批行**。第一版把「换机型就累加」和
            // 「价差 ≥1000 才列」混在一起，于是打印的合计比明细多算了几万（审查 T14 抓的）。
            let mut sum_strict = 0.0;
            let mut sum_loose = 0.0;
            let mut items: Vec<String> = Vec::new();
            // 放宽后反而更贵的也要说：钱不是只能省，也可能多花。
            let mut dearer: Vec<String> = Vec::new();
            for (a, b) in sets[0].rows.iter().zip(loosesets[0].rows.iter()) {
                if a.cand.sku == b.cand.sku {
                    continue;
                }
                let strict = a.cand.price * f64::from(a.qty);
                let loose_p = b.cand.price * f64::from(b.qty);
                let gap = strict - loose_p;
                if gap >= 1000.0 {
                    sum_strict += strict;
                    sum_loose += loose_p;
                    items.push(format!(
                        "{}：现按交换容量/包转发率选 {}（{:.0} 元/台）；不卡这两项可换 {}（{:.0} 元/台）",
                        a.label, a.cand.sku, a.cand.price, b.cand.sku, b.cand.price
                    ));
                } else if -gap >= 1000.0 {
                    dearer.push(format!(
                        "{}：{}（{:.0} 元/台）→ {}（{:.0} 元/台），贵 {:.0}",
                        a.label,
                        a.cand.sku,
                        a.cand.price,
                        b.cand.sku,
                        b.cand.price,
                        -gap
                    ));
                }
            }
            if !items.is_empty() {
                println!("\n[可降] 这几层的「交换容量 / 包转发率」如果是模板抄来的、实际只要求端口和供电，可以便宜这么多：");
                for i in &items {
                    println!("  · {i}");
                }
                // 招标单里两率是废标线：可以告诉用户「放宽能省多少」当参考，
                // 但绝不能教他「把这两项从需求里去掉」——一边说这是废标线一边教人删，是自相矛盾。
                let bid_locked = demand.lines.iter().any(|l| {
                    l.hard
                        .iter()
                        .any(|r| r.slot == "switch_capacity_gbps" || r.slot == "forwarding_mpps")
                });
                if bid_locked {
                    println!(
                        "  这 {} 层合计 {:.0} → {:.0}，省 {:.0} 元（只算上面列出的层）。\
                         注意：这几层写的是招标口径，容量/转发是废标线，**不能删**——上面的差价只是「如果不是废标线能省多少」的参考",
                        items.len(),
                        sum_strict,
                        sum_loose,
                        sum_strict - sum_loose
                    );
                } else {
                    println!(
                        "  这 {} 层合计 {:.0} → {:.0}，省 {:.0} 元（只算上面列出的层）。引擎不会替你放宽——要按精细算就把这两项从需求里去掉",
                        items.len(),
                        sum_strict,
                        sum_loose,
                        sum_strict - sum_loose
                    );
                }
            }
            if !dearer.is_empty() {
                println!("\n[可降] 这几层反过来：不卡容量/转发，库里反而只能选更贵的（说明放宽不一定省钱）：");
                for i in &dearer {
                    println!("  · {i}");
                }
            }
        }
    }

    // D-532（2026-12-09 用户当场拍板「引擎不改，另列便宜机型+差价」）：
    // 小交换机写的「上行 4 个 2.5GE 光口」多半是设备规格抄来的——人工成品按电口配、
    // 光口不够只在偏离表里写一句（案例 11 十几层都是这么做的）。引擎仍按字面卡，
    // 但必须把「只按电口能换哪台、差几个光口、差多少钱」摆出来，别让人自己回去翻 537 个型号。
    let has_fiber_hard = demand.lines.iter().any(|l| {
        l.hard
            .iter()
            .any(|r| r.slot == "fiber_ports" || r.slot == "fiber_10g_ports")
    });
    if has_fiber_hard && sets[0].is_structurally_complete() && sets[0].rows.len() == demand.lines.len() {
        let no_fiber_lines: Vec<LineSpec> = demand
            .lines
            .iter()
            .map(|l| LineSpec {
                auto_added: false,
                label: l.label.clone(),
                class: l.class.clone(),
                qty: l.qty,
                hard: l
                    .hard
                    .iter()
                    .filter(|r| r.slot != "fiber_ports" && r.slot != "fiber_10g_ports")
                    .cloned()
                    .collect(),
                expect: l.expect.clone(),
                models: l.models.clone(),
                need_poe_budget: false,
                layer: l.layer.clone(),
            })
            .collect();
        let no_fiber = Demand {
            title: demand.title.clone(),
            lines: no_fiber_lines,
            rules: demand.rules.clone(),
            ctx: demand.ctx.clone(),
            poe_load_w: demand.poe_load_w,
            optical_ok: demand.optical_ok,
            legacy_ethernet: demand.legacy_ethernet,
            uplink_ports_reserved: demand.uplink_ports_reserved,
        };
        let (_, nfsets, _) =
            plan_all_tiers_full(&no_fiber, &cands, &cfg, &known, Some(&subs), &cases, &rig);
        if nfsets[0].rows.len() == sets[0].rows.len() {
            let mut sum_strict = 0.0;
            let mut sum_loose = 0.0;
            let mut items: Vec<String> = Vec::new();
            for (idx, (a, b)) in sets[0]
                .rows
                .iter()
                .zip(nfsets[0].rows.iter())
                .enumerate()
            {
                if a.cand.sku == b.cand.sku {
                    continue;
                }
                let strict = a.cand.price * f64::from(a.qty);
                let loose_p = b.cand.price * f64::from(b.qty);
                let gap = strict - loose_p;
                if gap < 1000.0 {
                    continue;
                }
                // 该层必须真有电口需求（≥8）：只有光口、没有电口的层，去掉光口就
                // 没有任何端口约束，会换出 42 元的 5 口小机（案例 1 实测）。
                let has_copper_need = demand
                    .lines
                    .get(idx)
                    .is_some_and(|l| {
                        l.hard.iter().any(|r| {
                            r.slot == "copper_ports"
                                && matches!(r.kind, ictwb_match::Kind::AtLeast(n) if n >= 8.0)
                        })
                    });
                // 只对**接入层小交换机**给这个选项：核心/汇聚的光口是主线需求，
                // 去掉光口比价毫无意义（框式机箱还会被拿去和盒式机比，差出几十万）。
                let is_edge_switch = a.cand.cls.as_deref() == Some("switch")
                    && !a.label.contains("核心")
                    && !a.label.contains("汇聚");
                // 差几个光口：需求（千兆 + 万兆，取该层 hard 里的下限）减去这台实配的对应口数
                let want_fiber: f64 = demand
                    .lines
                    .get(idx)
                    .map(|l| {
                        l.hard
                            .iter()
                            .filter(|r| {
                                r.slot == "fiber_ports" || r.slot == "fiber_10g_ports"
                            })
                            .map(|r| match r.kind {
                                ictwb_match::Kind::AtLeast(n) => n,
                                _ => 0.0,
                            })
                            .sum()
                    })
                    .unwrap_or(0.0);
                let got_fiber = b.cand.supply.get("fiber_ports").copied().unwrap_or(0.0)
                    + b.cand.supply.get("fiber_10g_ports").copied().unwrap_or(0.0);
                let short_n = (want_fiber - got_fiber).max(0.0);
                if !is_edge_switch || !has_copper_need || short_n < 1.0 {
                    continue;
                }
                let short = format!("差 {:.0} 个光口", short_n);
                sum_strict += strict;
                sum_loose += loose_p;
                items.push(format!(
                    "{}：现按光口选 {}（{:.0} 元/台）；只按电口可换 {}（{:.0} 元/台，{}，{} 台省 {:.0}）",
                    a.label, a.cand.sku, a.cand.price, b.cand.sku, b.cand.price, short, a.qty, gap
                ));
            }
            if !items.is_empty() {
                println!("\n[可省] 这几层的「上行光口」如果是设备规格抄来的、实际只要电口，可以换更便宜的（差的光口要自己认）：");
                for i in &items {
                    println!("  · {i}");
                }
                println!(
                    "  这 {} 层合计 {:.0} → {:.0}，省 {:.0} 元。引擎不会替你放宽——要按这个配，就把该层的光口要求从需求里去掉或改成「上联 ≥2 口」",
                    items.len(),
                    sum_strict,
                    sum_loose,
                    sum_strict - sum_loose
                );
            }
        }
    }

    // 三档实际是不是三套——同单就要说（D-429 TIER_IDENTICAL）
    let uniq: std::collections::BTreeSet<&str> = sigs.iter().map(|(_, s)| s.as_str()).collect();
    // review 284 建议③：**只有两档相同时，别再说「三档是同一套」**。
    // 实测 `d572-400` 是均衡 / 性能两档相同、经济档不同，屏幕却写「三档是同一套」，
    // 客户拿去跟人对账时对不上。按实际重复的档位说。
    let dup_tiers: Vec<String> = {
        use std::collections::BTreeMap;
        let mut by_sig: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for (tier, sig) in &sigs {
            by_sig.entry(sig.as_str()).or_default().push(tier.to_string());
        }
        by_sig
            .values()
            .filter(|v| v.len() > 1)
            .map(|v| format!("{} 档", v.join(" / ")))
            .collect()
    };
    // review 290 建议②：只说「其中 X / Y 相同」，客户还得自己拿三减二去推哪档不同。
    // 重复组之外剩下的那档直接点名：「均衡档和性能档是一套，经济档不同——按两套核」。
    let lone_tiers: Vec<&str> = {
        use std::collections::BTreeMap;
        let mut cnt: BTreeMap<&str, usize> = BTreeMap::new();
        for (tier, sig) in &sigs {
            *cnt.entry(sig.as_str()).or_insert(0) += 1;
        }
        sigs.iter()
            .filter(|(_, sig)| cnt.get(sig.as_str()).copied().unwrap_or(0) == 1)
            .map(|(tier, _)| *tier)
            .collect()
    };
    let same_desc = if dup_tiers.len() == 1
        && !lone_tiers.is_empty()
        && lone_tiers.len() + dup_tiers[0].matches('/').count() + 1 == sigs.len()
    {
        let dup = dup_tiers[0].replace(" / ", "档和").replace(" 档", "");
        let dup = format!("{dup}档");
        let lone = lone_tiers.join("、");
        format!("{dup}出的是一套清单，{lone}档不同；对账按两套核")
    } else if dup_tiers.len() == 1 && dup_tiers[0].matches('/').count() + 1 == sigs.len() {
        format!("{}是同一套清单（三档实际只有一套）", dup_tiers[0])
    } else if !dup_tiers.is_empty() {
        format!("其中{}是同一套清单", dup_tiers.join("、"))
    } else {
        "三档是同一套清单".to_string()
    };
    // 「你点的型号被换掉」这句话由 `expand_optical` 在放开点名时当场打印（见「你点的 X 最多 N 台…」）；
    // 这里只负责**不再宣称**「只能按你点的出」——下面的 `pinned` 要求最终出行确实在点名型号里。
    let rows_for = |label: &str| -> Vec<&str> {
        sets.iter()
            .flat_map(|s| s.rows.iter())
            .filter(|r| r.label == label)
            .map(|r| r.cand.sku.as_str())
            .collect()
    };
    if uniq.len() < sigs.len() {
        // D-798：机框层「性能档升一档」本身就是三档相同的一种正当原因，先把它认出来，
        // 不然会落进下面「排序键挑出同一台」的归因里，把有意的档差说成没区分度。
        let chassis_upshift = triages.iter().any(|t| {
            t.ok.iter()
                .any(|c| c.supply.get("chassis_grade").copied().unwrap_or(0.0) >= 1.0)
        });
        // 归因要说准：三档同单有两个完全不同的原因，说错就是误导。
        // ① 规则把各档都收敛到同一台（规则负责选谁，这是它的正常作用）；
        // ② 合规候选本来就撑不开（数据缺口）。
        let rule_rewrites: Vec<&String> = notices.iter().filter(|n| n.contains("换为")).collect();
        // ③ 客户自己点了型号（结果页改方案后再重算就走这条）——这既不是规则也不是数据缺口。
        // review 259 必修：原来只判「这层有没有写 models」，于是点名的小机型被抬门槛顶掉、
        // 换成 7006M 机框后，末行照样宣称「引擎只能按你点的出」——同屏两套话。
        // 现在要求「最终这几档在这一层出的，确实就是点名型号之一」才敢这么说。
        // review 283 必修①：**系统自动补的行不算「你点名」**。原判只认 `models` 非空，
        // 而补 AC / 补网关时会把选中的型号写进 `models`（给后续校验用），于是客户从没点过，
        // 屏幕却说「因为你在这些层点名了型号」，还教人「把指定型号去掉」——去掉一行都不知道在哪。
        // round 308（review 306 P3②）：改为结构化标记 `LineSpec::auto_added`——
        // 标签是客户可见文案，改一个字就会把补出来的行当成客户点名；
        // 标签仍带「按整网常规补的」是给客户看的，判断不再依赖它。
        let auto_added = |l: &&LineSpec| l.auto_added;
        let pinned: Vec<&str> = demand
            .lines
            .iter()
            .filter(|l| !auto_added(l))
            .filter(|l| !l.models.is_empty())
            .filter(|l| {
                let got = rows_for(&l.label);
                !got.is_empty() && got.iter().all(|sku| l.models.iter().any(|m| m == sku))
            })
            .map(|l| l.label.as_str())
            .collect();
        if !pinned.is_empty() {
            println!(
                "\n注意：{}。因为你在这些层点名了型号（{}），引擎只能按你点的出。",
                same_desc,
                pinned.join("、")
            );
            println!(
                "  想看成三档的差别，把这些层里的指定型号去掉，让引擎自己选；点名型号仍会被完整校验（端口、供电、上联都照查）。"
            );
        } else if !rule_rewrites.is_empty() && rule_rewrites.len() >= sigs.len() {
            println!(
                "\n注意：{}。不是三档没做，是规则把各档都换成了同一台：",
                same_desc
            );
            for n in &rule_rewrites {
                println!("  {n}");
            }
            println!(
                "  想让三档拉开：收窄这条规则的适用条件（现在只按场景匹配），或把它停用；引擎本身的淘汰与排序是分开在跑的。"
            );
        } else if chassis_upshift {
            println!(
                "\n注意：{}。框式层按口径取档（D-798）：经济 / 均衡用最低成本的可装配机框，性能档升一档机框（不是最高档）；不会为了「让三档看起来不同」去跳档。",
                same_desc
            );
        } else {
            // 归因再细分一层：同单到底是「这层只有一台合规」还是「有几台，但三档排序键挑出同一台」。
            // 前者是数据缺口（补型号才解决）；后者是排序没区分度（补软期望 / 调权重才解决）。
            // 说错方向会让人去补一堆没用的型号。
            let thin: Vec<String> = triages
                .iter()
                .enumerate()
                .filter(|(_, t)| t.ok.len() <= 1)
                .map(|(i, t)| format!("{}（可选 {} 台）", demand.lines[i].label, t.ok.len()))
                .collect();
            if thin.len() == triages.len() {
                let chassis_only = !thin.is_empty()
                    && triages
                        .iter()
                        .enumerate()
                        .all(|(i, t)| t.ok.len() > 1 || demand.lines[i].class.as_deref() == Some("chassis"));
                if chassis_only {
                    println!(
                        "\n注意：{}。框式层只展示成本最低的可装配机框（库内没有第二台可装配机框，性能档也无档可升）；不是三档没做。",
                        same_desc
                    );
                } else {
                    println!(
                        "\n注意：{}。每一层都只有 ≤1 台合规型号，这是**数据缺口**（补型号才解决），不是三档没做。",
                        same_desc
                    );
                }
            } else {
                // review 291 P2-1：这条分支原来按 `sigs.len()` 打「三档有 3 套签名重复」——
                // 打的是**档数**，不是重复套数；`d572-400`（146,783 / 154,582 / 154,582）
                // 三档其实是两套，屏幕却说 3 套，正是 290 要修的那个「对账对不上」。
                println!(
                    "\n注意：{}。不是没合规型号可选，是这些层的三档排序键挑出了同一台：",
                    same_desc
                );
                if !thin.is_empty() {
                    println!("  其中确实只有一台可选的层：{}", thin.join("、"));
                }
                println!(
                    "  想让三档拉开：给这几层补一条「希望更好」的要求（如更高速率 / 更宽裕供电），或收窄档位权重（D-103，要走决策纪律）。"
                );
            }
        }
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
    println!("    · 上联通道（两层之间有没有共同可用的光口/余电口，D-455）");
    println!("    · 光模块配齐（客户写「满配光模块」时按每口一个配，D-493；没写就只报光口数）");
    println!("  未做（命中任一，方案不能当成品交付）：");
    println!("    · 光模块的波长与单多模配对（D-493 只按速率（万兆/千兆）配单模模块，波长和单多模要按现场光纤类型人工确认）");
    println!("    · 授权 / License 齐套");
    println!("    · 机框电源侧冗余（D-228 默认不要求冗余，故未判）");
    println!("    · 管理网 / 无线控制器纳管可达性");
    println!("    · CAPWAP 隧道与漫游");
    // round 542（收 T28 P3-529-2）：某层写了端口数、可这品类一台都没登记这项参数时，
    // 那条硬约束被摘掉才出得来方案——**接不接得上从来没验过**。只在上方一行提示里说，
    // 等于把「没验」混进「已验证」；这一项必须出现在「不能当成品交付」里。
    if notices.iter().any(|n| n.contains("**都没有登记")) {
        println!("    · 有层写了端口数，可这品类里一台都没登记该参数（见上方「都没有登记」那条）：这些口接不接得上**没验过**，不能当已满足");
    }
    if audit_failed {
        eprintln!("本机导出审计写入失败：已停止，避免出现无记录的导出");
        std::process::exit(1);
    }
}

/// D-493：把光模块按光口数量配进方案。
///
/// 口径来自人工成品（案例 3）：16 台 × 4 个万兆光口 = 64 个万兆单模模块 × 1000 元
/// = 64,000 元，占整单 38%。原先把「满配光模块等全套」当成一句废话丢掉，
/// 报价单就凭空少了六万四——客户拿去投标会直接亏在这。
///
/// 两条线分开：
/// - 客户写了「满配光模块 / 配齐光模块 / 光模块全套」→ 每个光口配一个（`ctx.modules=full`）；
/// - 没写 → **不猜**。整网要几个模块取决于实际链路怎么走（案例 8 人工只配了 5 个），
///   引擎没有拓扑，猜多猜少都是错的；只报光口总数，让现场按链路自己定。
///
/// 速率按口分：`fiber_10g_ports` 配万兆模块，其余光口配千兆。波长与单多模**不判**，
/// 默认单模（10 km，现场最常见），这一点写进「未做的校验」。
/// 授权是不是这台机器「该带的那一条」：同型号、标准 1 年、多合一。
///
/// D-714（round 558）：库里的授权 SKU 有两类写法，必须分清——
/// - `-LIS-1Y`（多合一：入侵防御 + 防病毒 + 应用识别，甚至带 URL/威胁情报）——这是要带的那条；
/// - `-APP-LIS-1Y` / `-AV-LIS-1Y` / `-IPS-LIS-1Y`（单功能）——只买一项，整机买回去还是缺授权；
/// - `-LIS-1Y*3`（3 年包）——年限不同，不能当 1 年用（数量乘错就白花钱）。
/// 另有一类是威胁情报/RTI 这类可选增强，默认不带。
fn license_code_ok(model: &str, code: &str) -> bool {
    let up = code.to_uppercase();
    if !up.starts_with(&model.to_uppercase()) {
        return false;
    }
    if !up.ends_with("-LIS-1Y") {
        return false;
    }
    // round 560（T28 P1-558-1）：漏了 `-AI`（AI 检测未知威胁）和 `-WAF`，两个都是**单功能**。
    // 案例1 的 `NBW7000-10-AI-LIS-1Y`（1360）比同型号三合一 `-IAA-LIS-1Y`（3560）便宜，
    // 按成本升序必中 AI 那条，而提示还写着「入侵防御/防病毒装完就停在出厂版本」——
    // AI 这条恰恰不解决 IPS/AV，报价单看着齐套、交付后库照样停更。
    const SINGLE: [&str; 7] = [
        "-APP-LIS", "-AV-LIS", "-IPS-LIS", "-URL-LIS", "-RTI", "-AI-LIS", "-WAF-LIS",
    ];
    if SINGLE.iter().any(|k| up.contains(k)) {
        return false;
    }
    true
}

/// 这条授权到底保什么。防火墙和上网行为管理不是一回事：
/// 防火墙是入侵防御/防病毒/应用识别，上网行为管理是应用识别 + URL 分类库，
/// 对 UAC 说「入侵防御特征库停更」是把话说反了（round 560，T28 P1-558-1）。
fn license_scope(cls: &str) -> &'static str {
    if cls == "uac" {
        "应用识别与 URL 分类库"
    } else {
        "入侵防御/防病毒特征库"
    }
}

/// 给安全设备（防火墙 / 上网行为管理）配特征库授权。
///
/// D-714（round 558，案例5）：人工成品里防火墙带 3 条「入侵防御、防病毒」授权（3 年 × 1214），
/// 引擎的 BOM 里一条都没有——客户拿到的是一台装上去就停止更新的防火墙，而报价单上完全看不出来。
/// 现行口径「授权默认 1 年」，所以这里按 1 年配（每台一条），年限要长的由客户说，
/// 提示里直接把 3 年包的型号与成本写出来，不替他决定。
///
/// 只对 `firewall` / `uac` 生效：交换机的 RTI 这类是可选增强，不在默认供货范围里。
fn append_licenses(
    lines: &mut Vec<ictwb_delivery::Line>,
    set: &ictwb_ingest::plan::PlanSet,
    demand: &Demand,
    db: &ictwb_db::Db,
    notes: &mut Vec<String>,
) -> u32 {
    let mut added = 0u32;
    for r in &set.rows {
        let cls = r.cand.cls.as_deref().unwrap_or("");
        if !matches!(cls, "firewall" | "uac") {
            continue;
        }
        let (best, longer) = pick_license(db, &r.cand.sku);
        // round 570：原文自己写了年限（`含3年IPS和防病毒授权`）就按它配，不能一律按 1 年配完
        // 只在提示里说「要 3 年可换」——客户拿到的是 1 年，报价单看着齐套、第二年就停更。
        let want = requested_license_years(demand, &r.label);
        let want_long = want.map(|n| n >= 3).unwrap_or(false);
        if want_long {
            // 原文要 N 年：先找 N 年那条；没有再找比 N 长的里年数最小的；最后才拿现有的。
            let n = want.unwrap_or(0);
            let exact = longer
                .iter()
                .find(|t| t.3.starts_with(&n.to_string()) && !t.3.starts_with(&format!("{n}0")))
                .cloned();
            let chosen = exact.or_else(|| longer.iter().cloned().min_by_key(|t| t.3.clone()));
            if let Some((sku, price, cost, yrs)) = chosen {
                let qty = r.qty;
                let mut l = ictwb_delivery::Line::new(&sku, qty, price, cost, ictwb_schema::Grade::E2);
                l.layer = Some(format!("{}（特征库授权）", r.label));
                l.source = Some(format!(
                    "报价单 + 同型号授权 SKU（按原文 {} 年）",
                    want.unwrap_or(0)
                ));
                lines.push(l);
                added += 1;
                let mut tail = String::new();
                if let (Some(n), y) = (want, yrs) {
                    if !y.starts_with(&n.to_string()) {
                        tail = format!(
                            "；库里只有 {y} 包，原文要 {n} 年——不够的部分要补 {n} 年 SKU 或按年续买"
                        );
                    }
                }
                notes.push(format!(
                    "「{}」原文要 {} 年特征库授权，已按 {yrs}包 {sku}×{qty}（成本 {cost:.0} 元/台，共 {:.0} 元）配置{}",
                    r.label,
                    want.unwrap_or(0),
                    cost * qty as f64,
                    tail
                ));
            } else {
                // 要长年限、库里却只有 1 年包：仍按 1 年配（不能让 BOM 空着），但必须说清不够。
                match best {
                    Some((sku, price, cost)) => {
                        let qty = r.qty;
                        let mut l =
                            ictwb_delivery::Line::new(&sku, qty, price, cost, ictwb_schema::Grade::E2);
                        l.layer = Some(format!("{}（特征库授权）", r.label));
                        l.source = Some("报价单 + 同型号授权 SKU（库里无长年限包，按 1 年）".into());
                        lines.push(l);
                        added += 1;
                        notes.push(format!(
                            "「{}」原文要 {} 年特征库授权，库里没有它的长年限包——只按 1 年 {sku}×{qty}（成本 {cost:.0} 元/条）配了，第 {n} 年起的续费要人工补",
                            r.label,
                            want.unwrap_or(0),
                            n = want.unwrap_or(0) + 1
                        ));
                    }
                    None => notes.push(format!(
                        "「{}」原文要 {} 年特征库授权，但库里没有它的任何特征库授权 SKU——**授权没配**，装机前要人工补",
                        r.label,
                        want.unwrap_or(0)
                    )),
                }
            }
            continue;
        }
        match best {
            Some((sku, price, cost)) => {
                let qty = r.qty;
                let mut l = ictwb_delivery::Line::new(&sku, qty, price, cost, ictwb_schema::Grade::E2);
                // 层名沿用原层，客户一眼看得出这条授权是给谁的；再补一句「随整机」。
                l.layer = Some(format!("{}（特征库授权）", r.label));
                l.source = Some("报价单 + 同型号授权 SKU（D-714，默认 1 年）".into());
                lines.push(l);
                added += 1;
                let mut tail = String::new();
                if let Some((t_sku, _t_price, t_cost, yrs)) = longer.first() {
                    tail = format!(
                        "；要 {yrs}可换 {t_sku}（成本 {t_cost:.0} 元/台），比按年续买便宜时更划算"
                    );
                }
                notes.push(format!(
                    "「{}」带 1 年特征库授权 {sku}×{qty}（成本 {cost:.0} 元/条，共 {:.0} 元）——不买这条，这台设备的{}装完就停在出厂版本{}",
                    r.label,
                    cost * qty as f64,
                    license_scope(cls),
                    tail
                ));
            }
            None => {
                // 库里没有 1 年多合一授权时，不能只说「没有」——长年限包要如实点名（round 560）。
                match longer.first() {
                    Some((t_sku, _t_price, t_cost, yrs)) => notes.push(format!(
                        "「{}」是安全设备，库里没有它的 1 年多合一特征库授权，只有 {yrs}包 {t_sku}（成本 {t_cost:.0} 元/台）——\
                         按「授权默认 1 年」的口径**没有自动配**，要买请点名这条，或补 1 年 SKU 入库",
                        r.label
                    )),
                    None => notes.push(format!(
                        "「{}」是安全设备，但库里没有它的特征库授权 SKU——**授权没配**，装机前要人工补一条，\
                         别当成已含在整机价里",
                        r.label
                    )),
                }
            }
        }
    }
    added
}

/// D-759：只认项目质保年限（`质保 3 年` / `质保3年` / `三年质保` / `3年质保`），不把授权年限算进来。
fn warranty_years(title: &str) -> Option<u8> {
    fn zh_num(s: &str) -> Option<u8> {
        let n: u32 = match s {
            "一" => 1,
            "二" => 2,
            "三" => 3,
            "四" => 4,
            "五" => 5,
            "六" => 6,
            "七" => 7,
            "八" => 8,
            "九" => 9,
            "十" => 10,
            _ => return s.parse::<u8>().ok(),
        };
        if (1..=99).contains(&n) { Some(n as u8) } else { None }
    }
    fn digits_before(chars: &[char], end: usize) -> Option<u8> {
        let mut j = end;
        let mut num = String::new();
        while j > 0 {
            let p = chars[j - 1];
            let is_digit = p.is_ascii_digit()
                || matches!(p, '一' | '二' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十');
            if !is_digit || num.chars().count() >= 2 {
                break;
            }
            num.insert(0, p);
            j -= 1;
        }
        if num.is_empty() { None } else { zh_num(&num) }
    }
    fn digits_after(chars: &[char], start: usize) -> Option<u8> {
        let mut j = start;
        let mut num = String::new();
        while j < chars.len() {
            let p = chars[j];
            let is_digit = p.is_ascii_digit()
                || matches!(p, '一' | '二' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十');
            if !is_digit || num.chars().count() >= 2 {
                break;
            }
            num.push(p);
            j += 1;
        }
        if num.is_empty() { None } else { zh_num(&num) }
    }
    let compact: Vec<char> = title.chars().filter(|c| !c.is_whitespace()).collect();
    let text: String = compact.iter().collect();
    let pos_list: Vec<usize> = text.match_indices("质保").map(|(i, _)| text[..i].chars().count()).collect();
    for pos in pos_list {
        // 质保[期][数]年
        let mut k = pos + 2;
        if k < compact.len() && compact[k] == '期' { k += 1; }
        if let Some(n) = digits_after(&compact, k) {
            let mut y = k;
            while y < compact.len() && (compact[y].is_ascii_digit() || matches!(compact[y], '一' | '二' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十')) { y += 1; }
            if y < compact.len() && compact[y] == '年' { return Some(n); }
        }
        // [数]年质保
        if pos > 0 && compact[pos - 1] == '年' {
            if let Some(n) = digits_before(&compact, pos - 1) { return Some(n); }
        }
    }
    None
}

/// 原文自己写的授权年限（`含3年IPS和防病毒授权` / `5年特征库`）。round 570。
///
/// 只认「数字或中文数字 + 年」且前面 12 字内有授权语境（授权 / 特征库 / IPS / 病毒 / URL / 入侵）；
/// 认不出就返回 None，走既有的「授权默认 1 年」。
fn requested_license_years(demand: &Demand, label: &str) -> Option<u8> {
    let mut texts: Vec<&str> = vec![label];
    texts.push(demand.title.as_str());
    for t in texts {
        let chars: Vec<char> = t.chars().collect();
        for (i, c) in chars.iter().enumerate() {
            if *c != '年' || i == 0 {
                continue;
            }
            // 往前取数字（阿拉伯或中文数字最多两位）
            let mut j = i;
            let mut num = String::new();
            while j > 0 {
                let p = chars[j - 1];
                let is_digit = p.is_ascii_digit()
                    || matches!(p, '一' | '二' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十');
                if !is_digit || num.chars().count() >= 2 {
                    break;
                }
                num.insert(0, p);
                j -= 1;
            }
            if num.is_empty() {
                continue;
            }
            let from = j.saturating_sub(12);
            let ctx: String = chars[from..j].iter().collect();
            let licish = ["授权", "特征库", "IPS", "ips", "病毒", "URL", "入侵", "license", "License"]
                .iter()
                .any(|k| ctx.contains(k) || t.contains(k))
                && ["授权", "特征库", "IPS", "ips", "病毒", "URL", "入侵"]
                    .iter()
                    .any(|k| ctx.contains(k) || t[..].contains(k));
            if !licish {
                continue;
            }
            let n: u32 = match num.as_str() {
                "一" => 1,
                "二" => 2,
                "三" => 3,
                "四" => 4,
                "五" => 5,
                "六" => 6,
                "七" => 7,
                "八" => 8,
                "九" => 9,
                "十" => 10,
                s => s.parse().unwrap_or(0),
            };
            if (1..=10).contains(&n) {
                return Some(n as u8);
            }
        }
    }
    None
}

/// 长年限包（3 年 / 5 年）。三种写法都出现过，不能只认 `-LIS-1Y*3`：
/// `-LIS-3Y`、`-IAA-LIS-3Y`、`-IATAU-LIS-5Y`（round 560，T28 P1-558-1 实测案例1 认不出）。
fn license_years(code: &str) -> Option<&'static str> {
    let up = code.to_uppercase();
    if up.ends_with("-LIS-1Y*3") || up.ends_with("-LIS-3Y") {
        return Some("3 年");
    }
    if up.ends_with("-LIS-5Y") {
        return Some("5 年");
    }
    None
}

/// 挑授权：同型号、标准 1 年、多合一；顺带把长年限包的型号与成本带出来给提示用。
///
/// 返回 `(1 年多合一, 库里最便宜的长年限包)`。第二个值在**没有** 1 年多合一授权时也要返回——
/// 原来 `best.map(...)` 一短路就把三年包丢了，提示还会硬说「库里没有它的特征库授权 SKU」，
/// 而客户明明能在库里看到 3 年那条（round 560，T28 P1-558-1）。
fn pick_license(
    db: &ictwb_db::Db,
    model: &str,
) -> (
    Option<(String, f64, f64)>,
    Vec<(String, f64, f64, &'static str)>,
) {
    let conn = db.connection();
    let Ok(mut st) = conn.prepare(
        "select sku_id, price, cost from sku \
         where role = 'license' and sku_id like ?1 \
         order by (case when cost is null or cost <= 0 then 1 else 0 end), cost asc, sku_id asc",
    ) else {
        return (None, Vec::new());
    };
    let pat = format!("{model}%LIS%");
    let Ok(mut rows) = st.query_map([pat.as_str()], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, f64>(1)?,
            r.get::<_, f64>(2)?,
        ))
    }) else {
        return (None, Vec::new());
    };
    let mut best: Option<(String, f64, f64)> = None;
    let mut longer: Vec<(String, f64, f64, &'static str)> = Vec::new();
    while let Some(Ok((sku, price, cost))) = rows.next() {
        if license_code_ok(model, &sku) {
            if best.as_ref().map(|b| cost < b.2).unwrap_or(true) {
                best = Some((sku, price, cost));
            }
        } else if let Some(y) = license_years(&sku) {
            // 长年限包**全部收下**：客户要 3 年时不能因为 5 年那条更贵/更晚出现就把它顶掉。
            longer.push((sku, price, cost, y));
        }
    }
    // 同一句话里可能同时有 3 年与 5 年两条，按成本升序，方便调用方挑。
    longer.sort_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal));
    (best, longer)
}

fn append_modules(
    lines: &mut Vec<ictwb_delivery::Line>,
    set: &ictwb_ingest::plan::PlanSet,
    demand: &Demand,
    db: &ictwb_db::Db,
    notes: &mut Vec<String>,
) -> u32 {
    let (mut ten, mut gig, mut high) = (0u32, 0u32, 0u32);
    let mut no_port_data: Vec<String> = Vec::new();
    for r in &set.rows {
        if !matches!(r.cand.cls.as_deref(), Some("switch") | Some("chassis")) {
            continue;
        }
        // round 433（P1-口径-1）：`fiber_ports` 是**千兆光口**，不是「总光口数」。
        // 端口账一直按分槽比（fiber_ports 对千兆需求、fiber_10g 对万兆需求），
        // 原来的 `total = fiber_ports; gig = total − ten` 在「4 个千兆 + 4 个万兆」的单上
        // 会让一台只有 4 个万兆口的机器同时顶掉 4 千兆 + 4 万兆（同一批口卖两次），
        // 而全程不出声。这里改成三个槽各算各的：千兆 = fiber_ports，万兆 = fiber_10g，
        // 25/40/100G 不配模块（库里没有对应模块价），只在提示里说清。
        let q = f64::from(r.qty);
        let port = |slot: &str| {
            r.cand
                .supply
                .get(slot)
                .map(|v| (v * q).round() as u32)
        };
        let g = port("fiber_ports");
        let t = port("fiber_10g_ports").unwrap_or(0);
        // round 435（收 ROUND 433 最强反对）：25G/40G/100G 口**没有模块价**，append_modules 一直
        // 只数千兆/万兆，于是「口在方案里、钱没算」且不出声。这里把高倍口也数出来，只出声、不编价：
        // 库内 sku 里没有任何 25G/40G 模块，硬写价格等于造假。
        let h = port("fiber_40g_ports").unwrap_or(0);
        match g {
            Some(g) => {
                ten += t;
                gig += g;
                high += h;
            }
            None => {
                // 千兆槽取不到：万兆/40G 的口还是能数出来，但**不能拿它冒充千兆**
                // （423 的回退当时把分项之和当总数，正好是这次要改掉的错）。
                ten += t;
                high += h;
                if t == 0 {
                    no_port_data.push(r.label.clone());
                } else {
                    no_port_data.push(format!("{}（只数到万兆 {} 个）", r.label, t));
                }
            }
        }
    }
    if high > 0 {
        notes.push(format!(
            "这些交换层含 25G/40G/100G 光口 {high} 个：库里没有这一档的模块价，**这部分光模块未计价**——请按现场模块型号与货期人工补价（口数已计入端口账，不会当千兆/万兆重复算）。若这些口用于顶万兆需求，现场要 40G 模块 + MPO→4×LC 分线（或 4×SFP+ DAC），且对端交换机必须支持端口拆分——按「4 个万兆口」销量不代表插上就能跑"
        ));
    }
    if ten + gig == 0 {
        if !no_port_data.is_empty() {
            notes.push(format!(
                "这些交换层的光口数取不到（官网没这两项），光模块没法算：{}——请人工补参或按现场确认",
                no_port_data.join("、")
            ));
        }
        return high;
    }
    if !no_port_data.is_empty() {
        notes.push(format!(
            "这些交换层只数到万兆/40G 口、千兆光口数取不到，千兆模块未计入：{}——请人工补参或按现场确认",
            no_port_data.join("、")
        ));
    }

    let full = demand.ctx.get("modules").map(|v| v == "full").unwrap_or(false);
    let explicit = explicit_module_need(&demand.title);
    let price_of = |t: bool| {
        pick_module(db, t, false)
            .map(|(_, p, _)| format!("{p:.0} 元"))
            .unwrap_or_else(|| "库里无货".into())
    };
    if !full && explicit.is_none() {
        notes.push(format!(
            "整单光口：万兆 {ten} 个、千兆 {gig} 个{}。客户没写「满配光模块」，**模块未计入报价**——\
             按实际链路定数（万兆单模 {} / 千兆单模 {} 一个），要满配请把这句话写进需求",
            if high > 0 {
                format!("、25G/40G/100G {high} 个（库里无该档模块价）")
            } else {
                String::new()
            },
            price_of(true),
            price_of(false)
        ));
        return high;
    }

    let (ten_need, gig_need, ten_mm, gig_mm) = if full {
        (ten, gig, false, false)
    } else {
        explicit.unwrap_or((0, 0, false, false))
    };
    if !full && ten_need + gig_need > 0 {
        notes.push(format!(
            "需求行内明确写了光模块数量：万兆 {ten_need} 个、千兆 {gig_need} 个（D-299），已补子件，不按全部光口满配"
        ));
    }
    for (is_ten, n, name, mm) in [
        (true, ten_need, "万兆", ten_mm),
        (false, gig_need, "千兆", gig_mm),
    ] {
        if n == 0 {
            continue;
        }
        if let Some((sku, price, cost)) = pick_module(db, is_ten, mm) {
            let mut l = ictwb_delivery::Line::new(&sku, n, price, cost, ictwb_schema::Grade::E2);
            l.layer = Some(format!("光模块（{name}，随交换机配）"));
            l.source = Some(if full {
                "报价单 + 按光口数满配（D-493）".into()
            } else {
                "报价单 + 行内明确配置（D-299）".into()
            });
            lines.push(l);
            notes.push(format!(
                "{name}{}光模块 {n} 个（{}，单价 {price:.0} 元）",
                if mm { "多模" } else { "单模" },
                if full { "按每个光口一个满配" } else { "按需求行内数量" }
            ));
        } else {
            notes.push(format!(
                "{name}光口 {n} 个，但库里没有匹配的{name}{}模块，未配——请人工补一条模块型号",
                if mm { "多模" } else { "单模" }
            ));
        }
    }
    high
}

/// D-299：需求行内写「配置 N 个千兆/万兆光模块」时，按明确数量补子件；
/// 返回 (万兆数量, 千兆数量, 万兆是否多模, 千兆是否多模)。
/// 逐段按速率词定位，只读取该速率词到「模块」之间的单/多模，避免混合句互相污染。
fn explicit_module_need(title: &str) -> Option<(u32, u32, bool, bool)> {
    let chars: Vec<char> = title.chars().filter(|c| !c.is_whitespace()).collect();
    let mut ten = 0u32;
    let mut gig = 0u32;
    let mut ten_mm = false;
    let mut gig_mm = false;
    let mut i = 0usize;
    while i < chars.len() {
        let (rate_ten, rate_len) = if chars[i..].starts_with(&['万', '兆']) {
            (Some(true), 2)
        } else if chars[i..].starts_with(&['千', '兆']) {
            (Some(false), 2)
        } else {
            (None, 0)
        };
        let Some(is_ten) = rate_ten else { i += 1; continue; };
        let j = i + rate_len;
        // 该速率词之后 8 字内必须出现「模块」，否则是电口/普通端口语境
        let mut k = j;
        let mut mod_pos = None;
        while k + 1 < chars.len() && k < j + 8 {
            if chars[k] == '模' && chars[k + 1] == '块' { mod_pos = Some(k); break; }
            if matches!(chars[k], '，' | ',' | '。' | '；' | ';' | '配' | '和' | '及') { break; }
            k += 1;
        }
        let Some(mp) = mod_pos else { i = j; continue; };
        // 数量：速率词前的数字，允许隔着 个/只/块
        let mut b = i;
        while b > 0 && matches!(chars[b - 1], '个' | '只' | '块') { b -= 1; }
        let mut st = b;
        while st > 0 && chars[st - 1].is_ascii_digit() { st -= 1; }
        let count: u32 = chars[st..b].iter().collect::<String>().parse().unwrap_or(0);
        if count > 0 {
            let between: String = chars[j..mp].iter().collect();
            let mm = between.contains("多模");
            if is_ten { ten += count; ten_mm |= mm; } else { gig += count; gig_mm |= mm; }
        }
        i = mp + 2;
    }
    if ten == 0 && gig == 0 {
        return None;
    }
    Some((ten, gig, ten_mm, gig_mm))
}

/// 挑模块：只按速率（万兆/千兆）+ 单模筛，取**成本**最低的一个。
/// 售价只展示、不参与比较（D-542，用户口径）；成本缺失的项排最后，不许拿售价顶。
/// 排除「分光 / ONU / OLT」——那些是无源分光系统里的模块，不是两端互换的通用光模块。
fn pick_module(db: &ictwb_db::Db, ten_gig: bool, multimode: bool) -> Option<(String, f64, f64)> {
    let pat = match (ten_gig, multimode) {
        (true, false) => "%万兆单模%",
        (true, true) => "%万兆多模%",
        (false, false) => "%千兆单模%",
        (false, true) => "%千兆多模%",
    };
    let conn = db.connection();
    let mut st = conn
        .prepare(
            "select sku_id, price, cost from sku \
             where role in ('subassembly','accessory') \
               and note like ?1 \
               and note not like '%分光%' and note not like '%ONU%' and note not like '%OLT%' \
             order by (case when cost is null or cost <= 0 then 1 else 0 end), cost asc, sku_id asc limit 1",
        )
        .ok()?;
    st.query_row([pat], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?, r.get::<_, f64>(2)?))
    })
    .ok()
}

#[cfg(test)]
mod license_pick_tests {
    use super::{license_code_ok, license_years};

    #[test]
    fn only_the_multi_in_one_one_year_license_is_picked() {
        let m = "ACME-WALL 100-S";
        // 该带的那条：同型号、1 年、多合一
        assert!(license_code_ok(m, "ACME-WALL 100-S-LIS-1Y"));
        // 单功能（只买一项，整机还是缺授权）
        assert!(!license_code_ok(m, "ACME-WALL 100-S-APP-LIS-1Y"));
        assert!(!license_code_ok(m, "ACME-WALL 100-S-IPS-LIS-1Y"));
        assert!(!license_code_ok(m, "ACME-WALL 100-S-URL-LIS-1Y"));
        // 可选增强（威胁情报）
        assert!(!license_code_ok(m, "ACME-WALL 100-S-RTI-LIS-1Y"));
        // 3 年包：年限不同，不能当 1 年用
        assert!(!license_code_ok(m, "ACME-WALL 100-S-LIS-1Y*3"));
        // 单功能：AI 检测未知威胁 / WAF（round 560，T28 P1-558-1 实测漏排这两条）
        assert!(!license_code_ok(m, "ACME-WALL 100-S-AI-LIS-1Y"));
        assert!(!license_code_ok(m, "ACME-WALL 100-S-WAF-LIS-1Y"));
        // 多合一系列（IAA / IATAU）不能被 "-AI-LIS" 误伤
        assert!(license_code_ok(m, "ACME-WALL 100-S-IAA-LIS-1Y"));
        assert!(license_code_ok(m, "ACME-WALL 100-S-IATAU-LIS-1Y"));
        // 别的型号
        assert!(!license_code_ok(m, "ACME-WALL 200-S-LIS-1Y"));
    }

    /// round 560：长年限包的三种写法都要认（原来只认 `-LIS-1Y*3`，案例1 的 IAA-3Y 认不出）。
    #[test]
    fn long_term_packs_are_recognised_in_all_three_spellings() {
        assert_eq!(license_years("ACME-WALL 100-S-LIS-1Y*3"), Some("3 年"));
        assert_eq!(license_years("ACME-WALL 100-S-IAA-LIS-3Y"), Some("3 年"));
        assert_eq!(license_years("ACME-WALL 100-S-IATAU-LIS-5Y"), Some("5 年"));
        assert_eq!(license_years("ACME-WALL 100-S-IAA-LIS-1Y"), None);
        // 1 年的多合一不能被当成 3 年
        assert_eq!(license_years("ACME-WALL 100-S-LIS-1Y"), None);
    }
}

#[cfg(test)]
mod layer_name_tests {
    use super::layer_is_core_or_agg;

    #[test]
    fn 层级豁免只认完整写法_不误豁免核心层接入() {
        for ok in [
            "核心",
            "汇聚",
            "核心层",
            "汇聚层",
            "核心交换机",
            "汇聚交换机",
            "核心层交换机 48口",
            "核心交换机 48口",
            "汇聚×2",
        ] {
            assert!(layer_is_core_or_agg(ok), "应豁免：{ok}");
        }
        // round 432（P3-428-1）：空格后面接实词 = 另一个层，不许豁免
        for bad in [
            "核心层接入",
            "核心层接入交换机 24口",
            "核心 接入交换机 24口",
            "核心层 接入交换机 24口",
            "汇聚层 接入交换机 24口",
            "汇聚接入",
            "接入交换机",
            "核心接入",
        ] {
            assert!(!layer_is_core_or_agg(bad), "不该豁免：{bad}");
        }
    }
}

#[cfg(test)]
mod review_contract_fix_tests {
    use super::{explicit_module_need, warranty_years};

    #[test]
    fn warranty_years_accepts_spaced_and_chinese_spellings() {
        for s in [
            "24口交换机 1台 质保3年",
            "24口交换机 1台 质保 3 年",
            "24口交换机 1台 三年质保",
            "24口交换机 1台 3年质保",
            "24口交换机 1台 质保期三年",
        ] {
            assert_eq!(warranty_years(s), Some(3), "{s}");
        }
        assert_eq!(warranty_years("24口交换机 1台"), None, "没写质保不许出声");
        assert_eq!(warranty_years("24口交换机 1台 3年授权"), None, "授权年限不是质保");
    }

    #[test]
    fn explicit_module_need_keeps_single_and_multimode_per_rate() {
        let (ten, gig, ten_mm, gig_mm) = explicit_module_need(
            "24口交换机 1台 配置2个千兆多模光模块 配置2个万兆单模光模块",
        )
        .expect("两条显式模块都要认");
        assert_eq!((ten, gig, ten_mm, gig_mm), (2, 2, false, true));
        let (ten, gig, ten_mm, gig_mm) = explicit_module_need(
            "24口交换机 1台 配置2个万兆多模光模块 配置2个千兆单模光模块",
        )
        .expect("两条显式模块都要认");
        assert_eq!((ten, gig, ten_mm, gig_mm), (2, 2, true, false));
        assert_eq!(explicit_module_need("24口交换机 1台"), None);
    }
}
