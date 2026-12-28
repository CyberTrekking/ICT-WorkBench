//! 机框装配：把「机箱 + 线卡 + 引擎 + 电源」拼成一台可交付整机（D-501）。
//!
//! 为什么需要它：库里 6 槽机箱 + 3 块 16 口万兆线卡就能满足「48 个万兆口」，
//! 但选型只从 `role='finished'` 的整机里挑，机箱本身没有端口、板卡又不能当成品
//! （R-06），于是这类需求永远报「缺机框式核心」——**是能力缺口，不是数据缺口**。
//!
//! 边界（审查 T13 定的）：
//! - 能力值**现算**：端口数取线卡自己的官网参数（D-498 已入库），不许手填、不许抄型号名；
//! - 关系取 `composition_edge`（fits_chassis / engine_for / requires），不靠型号前缀猜；
//! - 缺槽位数就**明说没校验**，不拿一个假设值冒充事实；
//! - 只在普通整机候选被硬约束全部淘汰时才尝试，正常单子不受影响。

use std::collections::BTreeMap;

use ictwb_match::Kind;
use ictwb_schema::Grade;
use ictwb_scoring::Supply;

use crate::plan::{Cand, LineSpec};

/// 一条组合边（从 `composition_edge` 读出的最小投影）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edge {
    pub parent: String,
    pub child: String,
    pub relation: String,
    /// 子件的种类（`board` / `psu` / `engine` / 空）。
    /// D-553：判「谁是机框」时要用它——库里有 5 条方向写反的 `fits_chassis` 边
    /// （把一台 6 槽局端当成 4 口卡的「板」），只看关系不看种类会把方向错的数据当真。
    pub part_kind: String,
}

impl Edge {
    pub fn new(parent: &str, child: &str, relation: &str) -> Self {
        Self { parent: parent.into(), child: child.into(), relation: relation.into(), part_kind: String::new() }
    }

    pub fn with_kind(parent: &str, child: &str, relation: &str, part_kind: &str) -> Self {
        Self {
            parent: parent.into(),
            child: child.into(),
            relation: relation.into(),
            part_kind: part_kind.into(),
        }
    }
}

/// 端口类槽位——装配只解决「这一层要多少口」。
///
/// D-551（round 194 审查 P1）：原来只有三类以太网口，**分光口不在其中**。
/// 后果不是小事：全光单的 OLT 层，`port_needs` 返回空 → 装配整个跳过 →
/// 机框按「自己写的整机最大分光口数」当成品参与比价，200 点位单经济档
/// 报出的是一台没插业务卡、没配电源的空机框（2,330 元），实际要配卡+电源
/// 是 6,330 元，比整机 3,360 贵一倍——空壳价赢了比价，选型结论是反的。
const PORT_SLOTS: [&str; 5] = ["copper_ports", "copper_gige_ports", "fiber_ports", "fiber_10g_ports", "pon_split_ports"];

/// 装配出来的一台整机。
struct Build {
    /// 这组装配对应的机箱型号。原来靠「价格相加等于 best.price」反查，
    /// 改成按成本排序后价格不再唯一，反查会挑错机箱（round 187 同族问题），故直接记录。
    chassis: String,
    boards: Vec<(String, u32)>,
    engine: Option<String>,
    psu: Option<String>,
    price: f64,
    cost: f64,
    supply: Supply,
    note: String,
    /// 板卡超配的槽位（槽位 / 需求 / 板卡合计），交给结果页生成偏离。
    over: Vec<(String, f64, f64)>,
    /// 这台机箱在**可降项（expect）**上差几项（D-524）。
    /// 装配不能只按便宜挑：案例 11 的核心要求容量 68.2Tbps（可降项），
    /// 1U 双槽机箱只有 758Gbps，差 90 倍——放开 1U 机箱后它比大机箱便宜，
    /// 只按价格挑就会把「能满足」的方案换成「差 90 倍但不吭声」的方案。
    expect_miss: usize,
}

/// 需求里这一层要的端口数（槽位 → 下限）。没有端口需求就返回空，不装配。
fn port_needs(line: &LineSpec) -> BTreeMap<String, f64> {
    let mut m = BTreeMap::new();
    for r in &line.hard {
        if !PORT_SLOTS.contains(&r.slot.as_str()) {
            continue;
        }
        if let Kind::AtLeast(n) = r.kind {
            if n > 0.0 {
                m.insert(r.slot.clone(), n);
            }
        }
    }
    m
}

fn qty_for(need: f64, per: f64) -> Option<u32> {
    if per <= 0.0 {
        return None;
    }
    Some((need / per).ceil() as u32)
}

/// 取某机箱在某种关系下的**对端**型号。
///
/// 实测（2026-12-09，112 条边）两个方向都存在：
/// - `fits_chassis` 写成「板卡 → 机箱」（parent 是板卡，child 是机箱）；
/// - `engine_for` / `requires` 写成「机箱 → 子件」（parent 是机箱）。
/// 所以按对端取，不假定方向；机箱自己在两端任一端都能对上。
fn peers<'a>(chassis: &str, relation: &str, edges: &'a [Edge]) -> Vec<&'a str> {
    edges
        .iter()
        .filter(|e| e.relation == relation)
        .filter_map(|e| {
            if e.parent == chassis {
                Some(e.child.as_str())
            } else if e.child == chassis {
                Some(e.parent.as_str())
            } else {
                None
            }
        })
        .collect()
}

/// 按端口需求挑板卡组合。
///
/// 贪心：每个槽位挑「单板该槽位最大」的那块，按 `ceil(需求/单板)` 定块数。
/// 同一块板被两个槽位选中时取较大的块数（不是相加：一块板同时提供电口和光口）。
fn pick_boards(
    line: &LineSpec,
    chassis: &str,
    parts: &BTreeMap<String, Cand>,
    edges: &[Edge],
    max_boards: Option<u32>,
) -> Option<Vec<(String, u32)>> {
    let needs = port_needs(line);
    if needs.is_empty() {
        return None;
    }
    let boards: Vec<&Cand> = peers(chassis, "fits_chassis", edges)
        .into_iter()
        .filter_map(|m| parts.get(m))
        .collect();
    if boards.is_empty() {
        return None;
    }
    let fits_slots = |total: u32| max_boards.map_or(true, |max| total <= max);

    // D-516：先看有没有「一块板就把电口 / 光口 / 万兆全满足」的型号，按合计价最低挑。
    // 原来是对每个槽位各挑一块最充足的板再合并：一个「24 千兆光 + 2 万兆」的需求
    // 被配成「48 口光板 + 16 口万兆板」两块（案例 11 实测 58,830 元），
    // 而库里有一块「24 电 + 24 光 + 2 万兆」的板只要 21,230 元——专家成品配的就是这一块。
    // 单板能通吃就不该拆两块：多一块板 = 多一个槽位、多一份功耗、多一笔钱。
    let mut singles: Vec<(&Cand, u32)> = Vec::new();
    for b in &boards {
        let mut n: u32 = 1;
        let mut ok = true;
        for (slot, need) in &needs {
            let have = b.supply.get(slot).copied().unwrap_or(0.0);
            if have <= 0.0 {
                ok = false;
                break;
            }
            match qty_for(*need, have) {
                Some(k) => n = n.max(k),
                None => {
                    ok = false;
                    break;
                }
            }
        }
        // D-542：**只按成本价比**。售价只做展示，不参与任何估算与对比。
        // 两个价都取不到的板不参与比价，免得拿「没价」的板当最便宜。
        // 单板型号能同时覆盖电口/光口，但可能要靠多块才够（如 16 电 + 8 光要 3 块），
        // 超过机箱槽位就不能选它；这时继续走下面的按槽位拆板组合（如 24 电 + 24 光两块）。
        if ok && n > 0 && fits_slots(n) && (b.cost > 0.0 || b.price > 0.0) {
            singles.push((*b, n));
        }
    }
    // 排序键：(成本是否缺失, 合计成本)。成本缺失的一律排最后；只有库内所有候选都没有
    // 成本价时才退到售价做兜底排序（此时价格对比本就无法按成本算，不静默挑最贵）。
    // 之所以把「缺失」提到第一位而不是用 0 参与比较：用 0 会让没价的板被当成最便宜。
    let cost_key = |b: &Cand, n: u32| -> (bool, f64) {
        let k = f64::from(n);
        if b.cost > 0.0 {
            (false, b.cost * k)
        } else if b.price > 0.0 {
            (true, b.price * k)
        } else {
            (true, f64::MAX)
        }
    };
    if let Some((b, n)) = singles
        .into_iter()
        .min_by(|x, y| cost_key(x.0, x.1).partial_cmp(&cost_key(y.0, y.1)).unwrap_or(std::cmp::Ordering::Equal))
    {
        return Some(vec![(b.sku.clone(), n)]);
    }

    let mut acc: BTreeMap<String, u32> = BTreeMap::new();
    for (slot, need) in &needs {
        let best = boards
            .iter()
            .map(|b| (*b, b.supply.get(slot).copied().unwrap_or(0.0)))
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))?;
        let n = qty_for(*need, best.1)?;
        if n == 0 {
            continue;
        }
        let e = acc.entry(best.0.sku.clone()).or_insert(0);
        *e = (*e).max(n);
    }
    if acc.is_empty() {
        return None;
    }

    // 复核：这些板卡加起来，每个要的槽位都得够，否则这个机箱配不出来
    for (slot, need) in &needs {
        let total: f64 = acc
            .iter()
            .map(|(sku, q)| {
                parts
                    .get(sku)
                    .and_then(|c| c.supply.get(slot).copied())
                    .unwrap_or(0.0)
                    * f64::from(*q)
            })
            .sum();
        if total + 1e-9 < *need {
            return None;
        }
    }
    let total_boards: u32 = acc.values().sum();
    if !fits_slots(total_boards) {
        return None;
    }
    Some(acc.into_iter().collect())
}

/// 机箱自带的容量/转发类硬约束够不够。
fn chassis_fits(line: &LineSpec, c: &Cand) -> bool {
    for r in &line.hard {
        if PORT_SLOTS.contains(&r.slot.as_str()) {
            continue; // 端口由板卡给，不由机箱给
        }
        let have = c.supply.get(&r.slot).copied();
        let ok = match (&r.kind, have) {
            (Kind::AtLeast(n), Some(v)) => v + 1e-9 >= *n,
            (Kind::AtMost(n), Some(v)) => v <= *n + 1e-9,
            (Kind::Present, Some(v)) => v > 0.0,
            // 取不到值：交给下游证据门禁如实报，不在这里假装通过
            _ => true,
        };
        if !ok {
            return false;
        }
    }
    true
}

/// 选件用的成本键。**按成本挑件，不按报价**（D-534 / D-535）：整机成本是件成本累加，
/// 按报价挑件会让组合机的成本不是最低。成本缺失按「无穷大」排最后，不用报价顶。
fn cost_key(c: &Cand) -> f64 {
    if c.cost > 0.0 { c.cost } else { f64::INFINITY }
}

fn cheapest<'a>(cands: &[&'a Cand]) -> Option<&'a Cand> {
    cands.iter().copied().min_by(|a, b| cost_key(a).total_cmp(&cost_key(b)))
}

/// 对一层需求做装配。返回合成的一台整机；配不出返回 `None`（不猜、不硬凑）。
pub fn assemble_line(
    line: &LineSpec,
    chassis_pool: &[Cand],
    parts: &BTreeMap<String, Cand>,
    edges: &[Edge],
) -> Option<Cand> {
    assemble_candidates(line, chassis_pool, parts, edges).into_iter().next()
}

/// 同 `assemble_line`，但把**每一台能装的机箱**都装配出来，按「可降项差得少 → 成本低」排序。
///
/// 只返一台会让三档拿到同一份清单：机框层本来就只有这一层候选，三档在同一单候选里
/// 排序，结果必然逐字相同（用户 2026-12-18 复测「三档一样？」）。要做出档差，就得先
/// 把「次一档机箱也能装出合规整机」这件事交出去，由三档决定用哪一档（D-798）。
pub fn assemble_candidates(
    line: &LineSpec,
    chassis_pool: &[Cand],
    parts: &BTreeMap<String, Cand>,
    edges: &[Edge],
) -> Vec<Cand> {
    let mut built = build_all(line, chassis_pool, parts, edges);
    // 与原来挑单台同一把尺：先比「可降项满足度」，再比成本（D-524 / D-535）。
    built.sort_by(|a, b| {
        a.expect_miss.cmp(&b.expect_miss).then_with(|| {
            let (ka, kb) = (
                if a.cost > 0.0 { a.cost } else { f64::INFINITY },
                if b.cost > 0.0 { b.cost } else { f64::INFINITY },
            );
            ka.total_cmp(&kb)
        })
    });
    built
        .into_iter()
        .filter_map(|b| build_to_cand(b, chassis_pool))
        .collect()
}

fn build_all(
    line: &LineSpec,
    chassis_pool: &[Cand],
    parts: &BTreeMap<String, Cand>,
    edges: &[Edge],
) -> Vec<Build> {
    let mut built: Vec<Build> = Vec::new();
    if port_needs(line).is_empty() {
        return built;
    }
    for c in chassis_pool.iter().filter(|c| chassis_fits(line, c)) {
        // D-555：业务板兼主控的机箱会多一个主控板位；槽位预算要先算出来，
        // 否则挑板时会把「单板型号要靠 3 块但机箱只插得下 2 块」的机箱误判成可装配。
        let shared_engine = c.supply.get("engine_shared_slot").copied().unwrap_or(0.0) >= 1.0;
        let shared_no_ports = c.supply.get("engine_shared_no_ports").copied().unwrap_or(0.0) >= 1.0;
        let slots = c.supply.get("card_slots").copied();
        let max_boards = slots.map(|sl| (sl + if shared_engine { 1.0 } else { 0.0 }).floor() as u32);
        let Some(mut boards) = pick_boards(line, &c.sku, parts, edges, max_boards) else {
            continue;
        };
        // D-555（round 197 回件 Q2）：**业务板兼任主控，不等于那块板的口还能用。**
        // 官网只写了「任意业务接口板插入 slot1 即可作为主控引擎」，写的是「能当主控」，
        // 没写「当主控之后 24 个分光口照常带 ONU」。上一轮我按「它本来就是业务接口板」
        // 把它的口和容量都算进去了——这是拿未证的假设当事实，客户会据此下单。
        // 现在默认保守：兼任的那块板只出控制，**端口与单卡容量都不算**，
        // 直到有人拿到安装手册原文或厂商确认（名单第三列写 yes 才放行）。
        // 代价是 388 点位要多插一块卡，省下的钱基本吐回去——这才是真话。
        let split_card = |boards: &Vec<(String, u32)>| -> Option<(String, f64, f64)> {
            boards.iter().find(|(sku, _)| {
                parts
                    .get(sku)
                    .map(|p| p.supply.get("pon_split_ports").copied().unwrap_or(0.0) > 0.0)
                    .unwrap_or(false)
            })
            .and_then(|(sku, _)| {
                parts.get(sku).map(|p| {
                    (
                        sku.clone(),
                        p.supply.get("pon_split_ports").copied().unwrap_or(0.0),
                        p.supply.get("onu_card_max").copied().unwrap_or(0.0),
                    )
                })
            })
        };
        let dead = if shared_no_ports { split_card(&boards) } else { None };
        let dead_ports = dead.as_ref().map(|d| d.1).unwrap_or(0.0);
        let dead_cap = dead.as_ref().map(|d| d.2).unwrap_or(0.0);

        // D-554（round 196 审查 Q1 第二层）：口够 ≠ 带得动。
        // 整机上限已经在需求侧当硬约束淘汰过了；这里判**单卡**上限——
        // 388 点位只插 1 块 24 口卡，口数够（24 ≥ 13 台分光器），但单卡上限 320 < 388，
        // 交付出去就是「装得下、带不动」。超过就多插一块同样的分光卡，
        // 插到插槽上限仍不够就换下一台机箱（后面的槽位校验会挡）。
        let onu_points = line
            .hard
            .iter()
            .find(|r| r.slot == "onu_access_max")
            .and_then(|r| match r.kind {
                Kind::AtLeast(v) => Some(v),
                _ => None,
            })
            .unwrap_or(0.0);
        let card_cap = |boards: &Vec<(String, u32)>| -> (f64, bool) {
            let mut total = 0.0;
            let mut known = false;
            for (sku, q) in boards {
                let Some(p) = parts.get(sku) else { continue };
                if p.supply.get("pon_split_ports").copied().unwrap_or(0.0) <= 0.0 {
                    continue;
                }
                if let Some(cap) = p.supply.get("onu_card_max").copied() {
                    if cap > 0.0 {
                        known = true;
                        total += cap * f64::from(*q);
                    }
                }
            }
            (total, known)
        };
        // D-556（round 198 审查 Q4）：有效容量 = min(卡和, 整机)，必须**在一处算出来**。
        // 原来这个 min 没人算，靠「选型前判整机 + 装配判卡和 + 收口再判整机」三个独立检查
        // 碰巧兜住；说明里却直接写「2 块卡 × 320 = 640」，可整机只认 400，
        // 400~640 之间那句话就是错的。现在统一算一次，装配与文案都用它。
        let mut onu_eff: Option<(f64, bool)> = None;
        if onu_points > 0.0 {
            let (mut cap_all, known) = card_cap(&boards);
            let mut cap = (cap_all - dead_cap).max(0.0);
            if known && cap + 1e-9 < onu_points {
                let split_sku = boards
                    .iter()
                    .find(|(sku, _)| {
                        parts
                            .get(sku)
                            .map(|p| p.supply.get("pon_split_ports").copied().unwrap_or(0.0) > 0.0)
                            .unwrap_or(false)
                    })
                    .map(|(s, _)| s.clone());
                if let Some(sku) = split_sku {
                    while cap + 1e-9 < onu_points {
                        if let Some(e) = boards.iter_mut().find(|(s, _)| *s == sku) {
                            e.1 += 1;
                        } else {
                            boards.push((sku.clone(), 1));
                        }
                        let (next_all, _) = card_cap(&boards);
                        let next = (next_all - dead_cap).max(0.0);
                        if next <= cap + 1e-9 {
                            break; // 加了不长，防死循环
                        }
                        cap = next;
                    }
                }
            }
            // 整机上限（产品自身能力）与卡和取小——两条都是硬的，谁小听谁的
            let unit_max = c.supply.get("onu_access_max").copied().unwrap_or(0.0);
            let eff = if unit_max > 0.0 { cap.min(unit_max) } else { cap };
            onu_eff = Some((eff.max(0.0), known));
        }
        let mut engine = peers(&c.sku, "engine_for", edges)
            .into_iter()
            .filter_map(|m| parts.get(m))
            .min_by(|a, b| cost_key(a).total_cmp(&cost_key(b)))
            .map(|p| p.sku.clone());
        // D-554：主控引擎槽「由业务板兼任」的机箱（官网：slot1 为主控槽，任意业务接口板插进去
        // 就是主控）。这类机箱库里没有独立主控 SKU，engine_for 边为空，原来被判成「配不出」，
        // 只剩最贵的那台能装配——round 196 实测 388 点位因此多花一万。
        // 处理方式：**不额外买主控卡**，本单要插的业务板里那块插在 slot1 的就兼作主控；
        // 代价是槽位预算多一个（业务槽 + 主控槽）。官网原话是「任意业务接口板插入此槽位
        // 均可作为主控引擎」，所以那块板的口照常算，不重复计钱。
        // （`shared_engine` 在上面容量那块就取过了——兼任哪块板要先定，容量才扣得对）
        let mut engine_is_board = false;
        if engine.is_none() && shared_engine {
            // D-555：兼任主控的就是**那块分光卡**——容量与端口都由它扣，
            // 这里不能随便挑 boards 的第一块（可能是纯电口板，扣错了账）。
            let pick = dead.as_ref().map(|d| d.0.clone()).or_else(|| boards.first().map(|(s, _)| s.clone()));
            if let Some(sku) = pick {
                engine = Some(sku);
                engine_is_board = true;
            }
        }
        let psu = {
            let cands: Vec<&Cand> = peers(&c.sku, "requires", edges)
                .into_iter()
                .filter_map(|m| parts.get(m))
                .collect();
            cheapest(&cands).map(|p| p.sku.clone())
        };

        // D-513：3.10 端口校验里的「Σ板卡数量 ≤ 机箱槽位数」，一直没数据、也就一直没判。
        // 现在官网「模块插槽」采到了（2 / 3 / 6 槽）。插不下就换下一台机箱——
        // 之前放行过「6 槽机箱塞 82 块线卡、报 300 万」的方案，客户拿到手装不起来。
        // 业务板槽位 + （业务板兼任主控时）那 1 个主控槽
        let slot_budget = slots.map(|sl| sl + if shared_engine { 1.0 } else { 0.0 });
        let n_boards: u32 = boards.iter().map(|(_, q)| *q).sum();
        if let Some(sl) = slot_budget {
            if f64::from(n_boards) > sl + 1e-9 {
                continue;
            }
        }

        let mut price = c.price;
        let mut cost = c.cost;
        let mut supply = c.supply.clone();
        let mut names: Vec<String> = vec![format!("{}×1", c.sku)];
        // D-523（round 181 第四条）：框式层豁免了 D-520 的「2 倍降档」，但超配会落在**单块板卡**上——
        // 客户要 4 个千兆光口，配一块 24 口光板 13,925 元，交付页一个字不说。
        // 板卡是「一块一块买」的最小单位，降不了档，但必须把倍数写出来让人看见。
        let mut board_over: Vec<(String, f64, f64)> = Vec::new();
        for (slot, need) in port_needs(line) {
            let total: f64 = boards
                .iter()
                .map(|(sku, q)| {
                    parts
                        .get(sku)
                        .and_then(|p| p.supply.get(&slot).copied())
                        .unwrap_or(0.0)
                        * f64::from(*q)
                })
                .sum();
            // D-555：兼任主控那块板只出控制，它的分光口不能算进本单可用端口——
            // 否则「2 块卡 48 口」会把「实际只有 24 口能用」遮住。
            let total = if slot == "pon_split_ports" { (total - dead_ports).max(0.0) } else { total };
            if total > 0.0 && need > 0.0 && total / need > 2.0 {
                board_over.push((slot.clone(), need, total));
            }
            supply.insert(slot.clone(), total.max(need));
            // 需求写「N 个千兆电口」时硬约束落 copper_gige_ports，解析层还会带一条
            // expect: copper_ports=N；装配体只写 port_needs 里出现的槽位，会把电口总数漏掉，
            // 打分侧误报「[无法核实] 电口数：官网没有这项数据」。同一张业务卡的普通电口
            // 官网通常也有已验证值，补进装配 supply（没有值时以千兆电口数兜底）。
            if slot == "copper_gige_ports" {
                let copper_total: f64 = boards
                    .iter()
                    .map(|(sku, q)| {
                        parts
                            .get(sku)
                            .and_then(|p| p.supply.get("copper_ports").copied())
                            .unwrap_or(total.max(need))
                            * f64::from(*q)
                    })
                    .sum();
                supply.insert("copper_ports".to_string(), copper_total.max(total).max(need));
            }
        }
        for (sku, q) in &boards {
            if let Some(p) = parts.get(sku) {
                price += p.price * f64::from(*q);
                cost += p.cost * f64::from(*q);
            }
            names.push(format!("{sku}×{q}"));
        }
        if let Some(e) = &engine {
            // 业务板兼任主控时不重复计钱、也不重复列一遍型号——那块板已经在 boards 里了
            if !engine_is_board {
                if let Some(p) = parts.get(e) {
                    price += p.price;
                    cost += p.cost;
                }
                names.push(format!("{e}×1"));
            }
        }
        if let Some(s) = &psu {
            if let Some(p) = parts.get(s) {
                price += p.price;
                cost += p.cost;
            }
            names.push(format!("{s}×1"));
        }

        // 模块化机箱必须插主控引擎才是一台整机（D-254 的「必须配齐」）。
        // 库里没有这台机箱的 engine_for 边 = 不知道自己该配哪块主控，
        // 这时候给出价格等于报一台装不起来的机器——跳过，别硬凑。
        // D-524：没有独立主控边不等于装不起来——1U 双槽机箱和「业务板兼管理」的机箱
        // 本来就不需要独立引擎卡。白名单由 plan 注入 supply（`no_engine_ok`），
        // 允许装配但在说明里写明，让人下单前确认；不在白名单的仍按 D-254 跳过。
        let no_engine_ok = c.supply.get("no_engine_ok").copied().unwrap_or(0.0) >= 1.0;
        if engine.is_none() && !no_engine_ok {
            continue;
        }
        let mut note = format!("组合型整机：{}", names.join(" + "));
        note.push_str("；端口数按线卡官网参数现算");
        for (slot, need, total) in &board_over {
            let cn = match slot.as_str() {
                "copper_ports" => "电口",
                "copper_gige_ports" => "千兆电口",
                "fiber_ports" => "千兆光口",
                "fiber_10g_ports" => "万兆光口",
                "pon_split_ports" => "分光口",
                other => other,
            };
            let why = if slot == "pon_split_ports" && onu_points > 0.0 {
                let per = split_card(&boards).map(|d| d.2).unwrap_or(0.0);
                let cards: u32 = boards
                    .iter()
                    .filter(|(sk, _)| {
                        parts.get(sk).map(|p| p.supply.get("pon_split_ports").copied().unwrap_or(0.0) > 0.0).unwrap_or(false)
                    })
                    .map(|(_, q)| *q)
                    .sum();
                let carry = cards.saturating_sub(u32::from(shared_no_ports));
                if per > 0.0 {
                    // D-559：同一段里原来前一句写「{carry} 块卡 × {per} = 640 台（能转发）」、
                    // 后一句又写「有效 400 台」，一句 640 一句 400，客户不知道该信哪个。
                    // 现在前一句只说「几块卡、卡和多少」，并把整机上限一起摆出来，口径统一到「取小」。
                    let unit_cap = c.supply.get("onu_access_max").copied().unwrap_or(0.0);
                    let card_sum = per * f64::from(carry);
                    if unit_cap > 0.0 && unit_cap + 1e-9 < card_sum {
                        format!(
                            "（多出来的口是给「一块卡最多带 {per:.0} 台」让路：本单 {onu_points:.0} 台，{carry} 块卡合计 {card_sum:.0} 台，但整机只认 {unit_cap:.0} 台——取小，不是配错）"
                        )
                    } else {
                        format!(
                            "（多出来的口是给「一块卡最多带 {per:.0} 台」让路：本单 {onu_points:.0} 台，{carry} 块卡合计 {card_sum:.0} 台，不是配错）"
                        )
                    }
                } else {
                    String::new()
                }
            } else {
                String::new()
            };
            note.push_str(&format!(
                // round 318（review 315 P3）：原来写「需求 11 口，板卡合计 72 口」，一行下 2 台 OLT 时
                // 客户会读成「整单要 11 口、买了 72 口」，还跟旁边「合计 6.5 倍」的直觉对不上。
                // 这两个数本来就是**单台**的：说成单台，倍数也就不会被误读。
                "；**板卡超配 {:.1} 倍**（{cn}：单台需求 {need:.0} 口、单台板卡 {total:.0} 口）——板卡按整块买、降不了档，下单前确认要不要换小板{}",
                total / need,
                why
            ));
        }
        match slots {
            Some(sl) => {
                // D-555（round 197 P3）：上一版只报「业务板槽位 3 个」，可这台机箱实际有
                // 4 个板位（1 主控 + 3 业务），3 块卡塞进「3 个槽」看着正好、其实还空一格。
                let seats = sl as i64 + if shared_engine { 1 } else { 0 };
                let seat_txt = if shared_engine {
                    // D-798：兼任主控的机箱，slot1 不是「单独买一块主控卡」，别让文案自相矛盾
                    format!("板位 {} 个（{} 业务槽 + 1 个 slot1 兼作主控槽）", seats, sl as i64)
                } else {
                    format!("业务板槽位 {} 个", sl as i64)
                };
                note.push_str(&format!(
                    "；板卡 {n_boards} 块 / {seat_txt}（官网「模块插槽」，已校验插得下）"
                ));
                // D-554（round 196 审查 P3）：只写「6 槽插 1 块」客户会以为配错了，
                // 得说清楚为什么选大槽位机箱、空槽是留给什么的。
                if seats > i64::from(n_boards) {
                    note.push_str(&format!(
                        "；空着 {} 个槽位——这台机箱是按整机容量/分光口选中的，空槽留给后续扩容，不用现在插满",
                        seats - i64::from(n_boards)
                    ));
                }
            }
            None => note.push_str("；**槽位数未校验**（官网没这一项，下单前请人工确认板卡插得下）"),
        }
        // D-554：单卡 ONU 容量要么给个数、要么明说没取到——不许静默。
        if onu_points > 0.0 {
            let (cap_all, known) = card_cap(&boards);
            let (eff, _) = onu_eff.unwrap_or((cap_all, known));
            let unit_max = c.supply.get("onu_access_max").copied().unwrap_or(0.0);
            if known {
                note.push_str(&format!(
                    "；带机量：卡和 {cap_all:.0} 台、整机上限{}，**有效 {eff:.0} 台** ≥ 本单 {onu_points:.0} 台（卡和与整机上限取小）",
                    if unit_max > 0.0 { format!(" {unit_max:.0} 台") } else { "未取到".to_string() }
                ));
            } else {
                note.push_str(&format!(
                    "；**单卡 ONU 容量未取到**（官网没写单线卡接入数），本单 {onu_points:.0} 台，下单前请确认一块卡带得动"
                ));
            }
        }
        if psu.is_none() {
            note.push_str("；**未找到配套电源**，请人工确认");
        }
        if engine.is_none() {
            note.push_str("；**免独立主控**（这台机箱的管理功能由业务板承担，官网无独立管理槽）——下单前请确认");
        } else if engine_is_board {
            if shared_no_ports {
                note.push_str(
                    "；**主控槽由业务板兼任**（官网：slot1 为主控引擎槽，任意业务接口板插入即可作主控）——本单这块板插 slot1 兼作主控，**它的分光口与带机量都没算进本单**（官网只写了能当主控，没写兼主控后端口照常转发；拿到手册确认后再按「可转发」重算）",
                );
            } else {
                note.push_str(
                    "；**主控槽由业务板兼任**（官网：slot1 为主控引擎槽，任意业务接口板插入即可作主控）——本单这块板插 slot1 兼作主控，不另买主控卡",
                );
            }
        }
        // 可降项相差几项：0 表示这台机箱把 expect 全满足了，优先选它。
        // 只影响装配内部挑哪台机箱，不改变交付时的偏离判定（那边仍是 hard 优先、expect 注明）。
        let expect_miss = line
            .expect
            .iter()
            .filter(|e| {
                let have = supply.get(&e.slot).copied().or_else(|| c.supply.get(&e.slot).copied());
                !matches!(have, Some(v) if v + 1e-9 >= e.demand)
            })
            .count();
        built.push(Build { chassis: c.sku.clone(), boards, engine, psu, price, cost, supply, note, over: board_over.clone(), expect_miss });
    }
    // D-524：先比「可降项满足度」，再比**成本**。差 90 倍容量的便宜机箱不能靠低价挤掉
    // 能满足的那台——那是把过配换成了不达标，方向更错。
    // D-535（round 187）：第二键由 price 改 cost——组合机要的是公司少花钱，不是报价看着低。
    // 排序在 `assemble_candidates` 里做，这里只负责把所有能装的机箱都装出来。
    built
}

/// 从装配说明里抽出子件型号（`SKU×数量`，单台口径），给交付导出「型号」列用（D-828）。
///
/// 说明格式只认本模块和 `manual_edit` 写出的两种：
/// - `组合型整机：CHASSIS×1 + BOARD×2 + ENGINE×1 + PSU×1；...`
/// - `组合型整机：机箱 X + 引擎 Y + 板卡 B×2 + 电源 P×1（人工改子件）`
/// 主机箱本身（与 `chassis` 同名的那一项）不算子件，不重复列。
pub fn assembly_child_models(note: &str, chassis: &str) -> Vec<String> {
    let body = note.trim().strip_prefix("组合型整机：").unwrap_or(note.trim());
    let body = body.split(['；', ';', '（']).next().unwrap_or("").trim();
    let mut out = Vec::new();
    for tok in body.split(" + ") {
        let mut t = tok.trim();
        for prefix in ["机箱 ", "引擎 ", "板卡 ", "电源 "] {
            if let Some(rest) = t.strip_prefix(prefix) {
                t = rest.trim();
                break;
            }
        }
        if t.is_empty() {
            continue;
        }
        let model = t.split('×').next().unwrap_or(t).trim();
        if model.eq_ignore_ascii_case(chassis) {
            continue;
        }
        out.push(t.to_string());
    }
    out
}

/// 把一组装配结果落成候选整机：能力值同时写进 `facts`（门禁看 facts，不看 supply）。
fn build_to_cand(best: Build, chassis_pool: &[Cand]) -> Option<Cand> {
    let head = chassis_pool
        .iter()
        .find(|c| c.sku == best.chassis)
        .cloned()?;
    // 能力值必须同时出现在 `facts` 里：门禁看的是 facts，不是 supply。
    // 只塞 supply 会得到「有值但无证据」→ 进「证据不足」池，方案照样出不来（实测踩过）。
    // 这些值来自线卡自己的官网参数（D-498 已带 source_url 入库），等级按 E1 直读。
    //
    // round 313：**同槽位要覆盖，不能再 push 一条**。门禁 `conservative_fact` 在 AtLeast 下
    // 取同槽位的最小值（C-107-1），多一条旧值就被它选中：
    // 6 槽机框自带的 `pon_split_ports = 24` 其实是「可选板卡的口数档位」
    // （官网原值「24 | 16 | 16」三档），装 3 块 24 口卡后这里是 72；两条都在 facts 里时
    // 取小 → 24 < 需求 25 → 整台装配件被判「分光口不够」，800 点位单直接不出价。
    // 端口只认板卡合计（见 line 228 的注释：机箱自己那行不参与端口），所以覆盖是口径内的事。
    let mut facts = head.facts.clone();
    for (slot, v) in &best.supply {
        if !PORT_SLOTS.contains(&slot.as_str()) {
            continue;
        }
        match facts.iter_mut().find(|f| f.slot == *slot) {
            Some(f) => {
                f.value = Some(*v);
                f.grade = ictwb_evidence::Grade::E1;
                f.manual_entry = false;
                f.verified = true;
            }
            None => facts.push(ictwb_match::Fact {
                slot: slot.clone(),
                value: Some(*v),
                tier: None,
                grade: ictwb_evidence::Grade::E1,
                manual_entry: false,
                verified: true,
            }),
        }
    }
    Some(Cand {
        sku: head.sku.clone(),
        // 装配件继承主机箱的系列（机框是易光还是以太网，决定了这台装配整机的族）
        series: head.series.clone(),
        // 装配后它就是一台交换机整机；层品类比对靠这个字段
        cls: Some("switch".into()),
        price: best.price,
        cost: best.cost,
        grade: Grade::E1,
        supply: best.supply,
        facts,
        assembly: Some(best.note),
        over: best.over.clone(),
        no_engine: best.engine.is_none(),
        // D-572：配套网关型号随主机箱继承——「配 X 可到 N 台」这句写在机箱官网上，
        // 装配出来的整机带机量上限也是机箱的上限，两者必须同一个来源。
        gateway_model: head.gateway_model.clone(),
        // 容量若来自「配配套网关」，锁定凭据跟着机箱一起继承，结果页据此写行内注
        gateway_lock: head.gateway_lock.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::LineSpec;
    use ictwb_match::Requirement;
    use ictwb_scoring::Expectation;

    fn cand(sku: &str, price: f64, kv: &[(&str, f64)]) -> Cand {
        let mut supply = Supply::new();
        for (k, v) in kv {
            supply.insert((*k).into(), *v);
        }
        Cand {
            sku: sku.into(),
            
            series: None,
cls: None,
            price,
            cost: price,
            grade: Grade::E1,
            supply,
            facts: Vec::new(),
            assembly: None,
            over: Vec::new(),
            no_engine: false, gateway_model: None, gateway_lock: None,
        }
    }

    fn line_with(ports: &[(&str, f64)]) -> LineSpec {
        LineSpec {
            auto_added: false,
            label: "核心".into(),
            class: Some("switch".into()),
            qty: 1,
            hard: ports
                .iter()
                .map(|(slot, n)| Requirement { slot: (*slot).into(), kind: Kind::AtLeast(*n) })
                .collect(),
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: false,
            layer: None,
        }
    }

    fn parts() -> BTreeMap<String, Cand> {
        let mut m = BTreeMap::new();
        m.insert("B16".to_string(), cand("B16", 30000.0, &[("fiber_10g_ports", 16.0), ("fiber_ports", 16.0)]));
        m.insert("B8".to_string(), cand("B8", 20000.0, &[("fiber_10g_ports", 8.0), ("fiber_ports", 8.0)]));
        m.insert("EN".to_string(), cand("EN", 13000.0, &[]));
        m.insert("PS".to_string(), cand("PS", 7000.0, &[]));
        m
    }

    fn edges() -> Vec<Edge> {
        vec![
            Edge::new("BOX", "B16", "fits_chassis"),
            Edge::new("BOX", "B8", "fits_chassis"),
            Edge::new("BOX", "EN", "engine_for"),
            Edge::new("BOX", "PS", "requires"),
        ]
    }

    #[test]
    fn assembly_child_models_extract_engine_board_psu_without_chassis() {
        let auto = "组合型整机：BOX×1 + B16×3 + EN×1 + PS×1；板卡 3 块 / 业务板槽位 6 个（官网「模块插槽」，已校验插得下）";
        assert_eq!(
            assembly_child_models(auto, "BOX"),
            vec!["B16×3".to_string(), "EN×1".to_string(), "PS×1".to_string()],
            "自动装配说明里抽出子件型号，排除主机箱"
        );
        let manual = "组合型整机：机箱 BOX + 引擎 EN + 板卡 B16×2 + 电源 PS×1（人工改子件）";
        assert_eq!(
            assembly_child_models(manual, "BOX"),
            vec!["EN".to_string(), "B16×2".to_string(), "PS×1".to_string()],
            "人工改子件后的说明同样能抽子件"
        );
        assert!(assembly_child_models("", "BOX").is_empty());
    }

    #[test]
    fn forty_eight_ten_gig_needs_three_sixteen_port_cards() {
        let ch = vec![cand("BOX", 17000.0, &[("switch_capacity_gbps", 76800.0)])];
        let got = assemble_line(
            &line_with(&[("fiber_10g_ports", 48.0)]),
            &ch,
            &parts(),
            &edges(),
        )
        .expect("应能装配出 48 万兆");
        assert_eq!(got.sku, "BOX");
        assert_eq!(got.supply["fiber_10g_ports"], 48.0);
        // 3×30000 + 13000 + 7000 + 17000
        assert_eq!(got.price, 127000.0);
        assert!(got.assembly.unwrap().contains("B16×3"));
    }

    #[test]
    fn copper_gige_ports_board_slot_is_assembled() {
        // 框式层写「24 个千兆电口」时，需求落的是 copper_gige_ports；
        // 装配槽位表漏了它，port_needs 为空 → 整层直接不出价（2026-12-18 用户截图复现）。
        let mut ch = cand("BOX", 5000.0, &[]);
        ch.supply.insert("no_engine_ok".into(), 1.0);
        let mut ps = parts();
        ps.insert(
            "B24G".to_string(),
            cand("B24G", 1000.0, &[("copper_gige_ports", 24.0), ("copper_ports", 24.0)]),
        );
        let es = vec![
            Edge::new("BOX", "B24G", "fits_chassis"),
            Edge::new("BOX", "PS", "requires"),
        ];
        let got = assemble_line(&line_with(&[("copper_gige_ports", 24.0)]), &[ch], &ps, &es)
            .expect("24 个千兆电口要走机框装配");
        assert_eq!(got.supply["copper_gige_ports"], 24.0);
        // B4：解析层同时带 expect copper_ports=24，装配 supply 必须补上总电口数，
        // 否则打分侧误报「[无法核实] 电口数：官网没有这项数据」。
        assert_eq!(got.supply["copper_ports"], 24.0);
        assert!(got.assembly.unwrap_or_default().contains("B24G×1"));
    }

    #[test]
    fn no_port_need_means_no_assembly() {
        let ch = vec![cand("BOX", 17000.0, &[("switch_capacity_gbps", 76800.0)])];
        assert!(assemble_line(&line_with(&[]), &ch, &parts(), &edges()).is_none());
    }

    #[test]
    fn chassis_not_meeting_capacity_is_skipped() {
        let ch = vec![cand("SMALL", 9000.0, &[("switch_capacity_gbps", 1000.0)])];
        let l = LineSpec {
            auto_added: false,
            label: "核心".into(),
            class: Some("switch".into()),
            qty: 1,
            hard: vec![
                Requirement { slot: "fiber_10g_ports".into(), kind: Kind::AtLeast(16.0) },
                Requirement { slot: "switch_capacity_gbps".into(), kind: Kind::AtLeast(40000.0) },
            ],
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: false,
            layer: None,
        };
        assert!(assemble_line(&l, &ch, &parts(), &edges()).is_none(), "容量不够的机箱不许拿板卡硬凑");
    }

    #[test]
    fn chassis_without_engine_edge_is_not_built() {
        // 查不到主控就不出价：模块化机箱没有主控是装不起来的，
        // 报个价等于让客户买一台拼不上的设备（D-254）
        let ch = vec![cand("BOX", 17000.0, &[("switch_capacity_gbps", 76800.0)])];
        let edges_no_engine: Vec<Edge> = vec![
            Edge::new("BOX", "B16", "fits_chassis"),
            Edge::new("BOX", "PS", "requires"),
        ];
        assert!(
            assemble_line(&line_with(&[("fiber_10g_ports", 8.0)]), &ch, &parts(), &edges_no_engine).is_none(),
            "没有主控边就不许装配出价"
        );
    }

    /// D-523：框式层不走 D-520 的 2 倍降档，但单块板卡超配必须在交付说明里写清倍数。
    /// 客户要 4 个千兆光口，最小的一块板是 16 口，等于 4 倍——不写出来就是「一块板多花几千还不吭声」。
    #[test]
    fn board_over_provision_ratio_is_written_in_note() {
        let ch = vec![cand("BOX", 17000.0, &[("switch_capacity_gbps", 76800.0)])];
        // 3 个千兆光口，最小能覆盖的板是 8 口 → 2.7 倍，超过 2 倍必须写出来
        let got = assemble_line(&line_with(&[("fiber_ports", 3.0)]), &ch, &parts(), &edges())
            .expect("3 个千兆光口应能装配");
        let note = got.assembly.expect("装配说明不该为空");
        assert!(
            note.contains("板卡超配 2.7 倍"),
            "板卡超配倍数必须写进装配说明，实际：{note}"
        );
        // round 318（review 315 P3）：这两个数都是**单台**的。整台机器只装配 1 台时，
        // 若写成「需求 3 口，板卡合计 8 口」，一行写 2 台的单子会被读成「整单要 3 口、买了 8 口」。
        assert!(
            note.contains("单台需求") && note.contains("单台板卡"),
            "超配的两个口数必须标成单台口径，实际：{note}"
        );

        // 边界：4 口配 8 口板正好 2.0 倍，与 D-520「大于 2.0 才算超配」同一把尺子，不提示
        let got2 = assemble_line(&line_with(&[("fiber_ports", 4.0)]), &ch, &parts(), &edges())
            .expect("4 个千兆光口应能装配");
        let note2 = got2.assembly.expect("装配说明不该为空");
        assert!(
            !note2.contains("板卡超配"),
            "正好 2.0 倍不该报超配，实际：{note2}"
        );
    }

    /// round 313：机箱自带那行「分光口 24」是板卡口数档位，不是整机能力（官网原值「24 | 16 | 16」）。
    /// 装 2 块 24 口卡后整机是 48 口，facts 里若同时留着 24 和 48，门禁按 AtLeast 取小 → 判 24 → 不出价。
    #[test]
    fn board_ports_override_shell_value_in_facts() {
        let mut ch = cand(
            "BOX",
            17000.0,
            &[("switch_capacity_gbps", 76800.0), ("pon_split_ports", 24.0)],
        );
        ch.facts.push(ictwb_match::Fact {
            slot: "pon_split_ports".into(),
            value: Some(24.0),
            tier: None,
            grade: ictwb_evidence::Grade::E1,
            manual_entry: false,
            verified: true,
        });
        let mut ps = parts();
        ps.insert("B24".into(), cand("B24", 30000.0, &[("pon_split_ports", 24.0)]));
        let es = vec![
            Edge::new("BOX", "B24", "fits_chassis"),
            Edge::new("BOX", "EN", "engine_for"),
            Edge::new("BOX", "PS", "requires"),
        ];
        let l = line_with(&[("pon_split_ports", 25.0)]);
        let got = assemble_line(&l, &[ch], &ps, &es).expect("25 个分光口应能装配（2 块 24 口卡）");
        assert_eq!(got.supply["pon_split_ports"], 48.0);
        let j = ictwb_match::judge_all(&l.hard, &got.facts);
        assert!(
            j.is_clean(),
            "同槽位旧值不许把装配件拖成不达标，实际拦住：{:?}",
            j.blocked
        );
    }

    #[test]
    fn note_says_slots_not_verified() {
        let ch = vec![cand("BOX", 17000.0, &[("switch_capacity_gbps", 76800.0)])];
        let got = assemble_line(&line_with(&[("fiber_10g_ports", 8.0)]), &ch, &parts(), &edges()).unwrap();
        assert!(got.assembly.unwrap().contains("槽位数未校验"), "查不到就明说，不许假装校验过");
    }

    #[test]
    fn whitelisted_chassis_is_built_without_engine_and_says_so() {
        // D-524：只有「业务板兼管理」的白名单机箱能免主控；说明里必须写出来。
        let mut small = cand("SMALL", 5000.0, &[]);
        small.supply.insert("no_engine_ok".into(), 1.0);
        let e = vec![Edge::new("SMALL", "B8", "fits_chassis"), Edge::new("SMALL", "PS", "requires")];
        let got = assemble_line(&line_with(&[("fiber_ports", 8.0)]), &[small], &parts(), &e);
        let got = got.expect("白名单机箱应当配得出来");
        assert!(got.assembly.as_deref().unwrap_or("").contains("免独立主控"), "{:?}", got.assembly);

        // 同一台机箱去掉标记就不再放行——白名单是显式授权，不是「没有主控就默认可以」。
        let plain = cand("SMALL", 5000.0, &[]);
        assert!(assemble_line(&line_with(&[("fiber_ports", 8.0)]), &[plain], &parts(), &e).is_none());
    }

    #[test]
    fn single_board_over_slot_budget_falls_back_to_split_boards() {
        // 24 电 + 24 光：16 电 8 光的单板型号要 3 块，2 槽机箱装不下；
        // 必须回退到 24 电板 + 24 光板（2 块），不能把整台机箱误排除。
        let ch = vec![cand("BOX2", 1895.0, &[("card_slots", 2.0)])];
        let mut ps = parts();
        ps.insert(
            "M16".into(),
            cand("M16", 2340.0, &[("copper_gige_ports", 16.0), ("copper_ports", 16.0), ("fiber_ports", 8.0)]),
        );
        ps.insert(
            "M24C".into(),
            cand("M24C", 2080.0, &[("copper_gige_ports", 24.0), ("copper_ports", 24.0)]),
        );
        ps.insert("M24F".into(), cand("M24F", 2950.0, &[("fiber_ports", 24.0)]));
        let es = vec![
            Edge::new("BOX2", "M16", "fits_chassis"),
            Edge::new("BOX2", "M24C", "fits_chassis"),
            Edge::new("BOX2", "M24F", "fits_chassis"),
            Edge::new("BOX2", "EN", "engine_for"),
            Edge::new("BOX2", "PS", "requires"),
        ];
        let l = line_with(&[("copper_gige_ports", 24.0), ("fiber_ports", 24.0)]);
        let got = assemble_line(&l, &ch, &ps, &es).expect("2 槽机箱应能用 24 电 + 24 光两块板装配");
        let note = got.assembly.unwrap_or_default();
        assert!(note.contains("M24C×1") && note.contains("M24F×1"), "应拆成两块板，实际：{note}");
        assert!(!note.contains("M16×3"), "不能选 3 块单板型号超槽位，实际：{note}");
    }

    #[test]
    fn cheaper_chassis_losing_expected_capacity_does_not_win() {
        // D-524：便宜但差一大截可降项的机箱，不能靠低价挤掉能满足的那台。
        // 案例 11 原型：68.2Tbps（可降项）要求下，758Gbps 的 1U 箱比 9U 箱便宜 3 万多。
        let cheap = cand("CHEAP", 5000.0, &[("switch_capacity_gbps", 758.0)]);
        let big = cand("BIG", 40000.0, &[("switch_capacity_gbps", 76800.0)]);
        let mut line = line_with(&[("fiber_ports", 8.0)]);
        line.expect = vec![Expectation { slot: "switch_capacity_gbps".into(), demand: 68200.0 }];
        let e = vec![
            Edge::new("CHEAP", "B8", "fits_chassis"),
            Edge::new("CHEAP", "EN", "engine_for"),
            Edge::new("CHEAP", "PS", "requires"),
            Edge::new("BIG", "B8", "fits_chassis"),
            Edge::new("BIG", "EN", "engine_for"),
            Edge::new("BIG", "PS", "requires"),
        ];
        let got = assemble_line(&line, &[cheap, big], &parts(), &e).expect("应配出大机箱");
        assert_eq!(got.price, 40000.0 + 20000.0 + 13000.0 + 7000.0);
    }
}
