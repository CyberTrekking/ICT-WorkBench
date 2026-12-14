//! D-570 连接模型（草案见 `plans/040-连接模型.md`）。
//!
//! **只记「谁上联到谁、占几个口」，只做校验与呈现**：不改选型、不改计价、不换型号。
//! 依据是每一行已选中的机型参数（`Cand.supply`）与层位（D-569 的 `effective_layer`）。
//!
//! round 215 独立审查后改了三处：
//! 1. 交换机可用下联口从「全算」改成「每台留 1 个上联口」，与 `consistency` 的 D-455 端口账同口径——
//!    两套账松紧不一，同一页上会互相打脸；
//! 2. 多台 OLT / 多台分光器不再只取第一行，容量按**合计**算（否则 2 台局端会被算成 1 台的分母）；
//! 3. 容量随 `Link` 一起算好，校验不再按层名回头找行——「光 AP + ONU 两行」时口数不会记错对象。

use crate::plan::{effective_layer, layer_rank, splitter_row_label, PlanRow, PlanSet};

/// 一条连接：`from` 层的设备给 `to` 层提供上联。
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    /// 上联方（汇聚 / OLT / 分光器 / 网关）
    pub from: String,
    /// 下联方（接入 / ONU / 光 AP）
    pub to: String,
    /// 下联方一共要占几个口
    pub ports: f64,
    /// 上联方一共能提供几个下联口（已按台数折算、已扣每台上联位）
    pub capacity: f64,
    /// 占的是什么口（写给人看）
    pub port_kind: &'static str,
    /// 容量是「参数取不到」还是「真的 0」
    pub capacity_unknown: bool,
    /// 上联方的品类（gateway / olt / splitter / switch …），校验时用来分辨要不要做口级核算
    pub from_cls: String,
    /// 上联方的**唯一键**（行序，不是名字）。`from` 是给人看的名字，
    /// 两层都叫「OLT」时名字会撞：拿名字分组结账会把两台合并成一台，报出假缺口。
    /// 分组、去重一律按这个键。
    pub from_key: String,
    /// **占位边**（`silent`）用：这台上联方有几台机器没分到下游。
    /// 与 `ports` 分开，免得有人把「台数」当「口数」进口数合计（review 269 建议①）。
    pub machines: u32,
    /// 只用来出声、不该进「连接」清单的占位边（如「某台 OLT 没分到分光器」）。
    /// 上屏的是 `check_links` 里那句人话，不是 `from → to` 这种假链路。
    pub silent: bool,
    /// 这条边是「行名写坏后按括号里的层名认领」出来的：连接账要提示改行名，
    /// 而不是说这层缺 OLT（review 265 必修）。
    pub name_typo: bool,
}

/// 「连接」清单上的可见边：占位边（`silent`）只用来出声，不许出现在账单 / 导出里。
///
/// 展示与将来的导出都走这里，别再各自 `iter().filter(!silent)`——
/// 那样将来多一个出口就会漏一条 `to=（没有分到分光器）`、`ports=0` 的假链路。
pub fn visible_links(links: &[Link]) -> Vec<&Link> {
    links.iter().filter(|l| !l.silent).collect()
}

fn cls_of(row: &PlanRow) -> &str {
    row.cand.cls.as_deref().unwrap_or("")
}

fn supply(row: &PlanRow, slot: &str) -> f64 {
    row.cand.supply.get(slot).copied().unwrap_or(0.0)
}

/// 端口账的两个分母（review 294 P1）。
///
/// 上一版把 `终端 + 控制器` 当成**一个数**去比两个不同分母，于是「核心 141 口 + 接入 115 口
/// + 115 台 AP，控制器挂核心」这种单被误拦：接入层合计明明是 115 = 115 台 AP，
/// 却被要求装 116 台，提示还写「核心层口再多也替不了」——控制器恰恰就挂在核心。
///
/// 控制器只吃**它挂的那一层**的口，不是每层都吃：
/// - 最宽那层（= 控制器挂的那层，选层规则就是「口最多」）要独自装下 `终端 + 控制器`；
/// - 接入层合计只需装下 `终端`；只有控制器挂在接入层时，才把控制器算进接入合计。
pub fn port_needs(terminals: u32, controllers: u32, host_is_core: bool) -> (u32, u32) {
    let widest = terminals + controllers;
    let access = terminals + if host_is_core { 0 } else { controllers };
    (widest, access)
}

/// 网关每台能带的下联口 = **电口 − 1 个上行位**。
///
/// 抽成纯函数是为了能钉住「光口不算下联」这条：round 300 把选型门槛改成只压电口
/// （`clamp_gateway_ports` 取 `max_copper`，明写「光口不计」），如果这里再把光口算进来，
/// 同一台机就有两本账——库里 8 电 + 4 光的机器会被说成「净下联 11 个」，客户换过去电口只有 8 个。
pub fn gateway_net_downlink(copper_ports: f64) -> f64 {
    (copper_ports - 1.0).max(0.0)
}

/// 这行设备**每台**能提供的下联口数。取不到值就是 0。
///
/// - 分光器：`splitter_downlink_ports`
/// - OLT：`pon_split_ports`（分光口朝下；上联 SFP+ 是另一组参数，不从这里扣）
/// - 交换机 / 机框：电口 + 千兆光口 + 万兆光口，**每台扣 1 个上联位**（与 D-455 同口径）
pub fn downlink_per_unit(row: &PlanRow) -> f64 {
    match cls_of(row) {
        "splitter" => supply(row, "splitter_downlink_ports"),
        "olt" => supply(row, "pon_split_ports"),
        // review 304 P2-1：网关的下联只算**电口**。原来这里走下面的 `_` 分支（电 + 千兆光 + 万兆光），
        // 于是同一台机两本账：选型按 `copper_ports` 判（round 300 的口径，明写「光口不计」），
        // 接不接得下却按含光口算。库里那三台 8 电 + 4 光的网关一入表就会露出来：
        // 说「还有净下联 11 个口的，换那台就够」，客户换过去电口只有 8 个（净 7），接 10 台仍差 3。
        "gateway" | "router" => gateway_net_downlink(supply(row, "copper_ports")),
        _ => {
            let total = supply(row, "copper_ports")
                + supply(row, "fiber_ports")
                + supply(row, "fiber_10g_ports");
            (total - 1.0).max(0.0)
        }
    }
}

/// 这行设备一共能提供几个下联口（含台数）。
pub fn downlink_ports(row: &PlanRow) -> f64 {
    downlink_per_unit(row) * row.qty as f64
}

fn port_kind(from_cls: &str) -> &'static str {
    match from_cls {
        "splitter" => "分光器下联口",
        "olt" => "PON 分光口",
        _ => "电口 / 光口",
    }
}

fn sum_capacity(rows: &[&PlanRow]) -> f64 {
    rows.iter().map(|r| downlink_ports(r)).sum()
}

/// 从分光器行名里取出「它声称是哪一层」。
///
/// 认四种手写形式（review 266 说前一轮只认后两种，等于只关了一半）：
/// `分光器（OLT A）` / `分光器（OLT A 层）` / `分光器（OLT A 这层）` / `分光器（OLT A 这一层）`，
/// 以及不带括号的 `分光器-OLT A`。取出来的名字**必须与某台已选 OLT 全等**才认领，
/// 不做前缀 / 包含匹配——`A` 不许吃掉 `AB`，`OLT A` 不许吃掉 `OLT A2`。
fn embedded_layer(label: &str) -> Option<String> {
    let inner = match (label.find('（'), label[..].find('）')) {
        (Some(open), Some(close)) if close > open => {
            &label[open + '（'.len_utf8()..close]
        }
        _ => {
            // 无括号的手写：`分光器-OLT A` / `分光器 OLT A`
            let rest = label.trim_start_matches("分光器");
            if rest.len() == label.len() {
                return None;
            }
            rest
        }
    };
    let name = inner
        .trim()
        .trim_end_matches("这一层")
        .trim_end_matches("这层")
        .trim_end_matches('层')
        .trim()
        .trim_start_matches(['-', '—', '_', ' ', '：', ':'])
        .trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

fn many_label(rows: &[&PlanRow], one: &str, n: usize) -> String {
    if n == 1 {
        one.to_string()
    } else {
        format!("{} 等 {} 台合计", one, n)
    }
}

/// 按层位与品类建边。判不出层位的层**不建边**，由 `check_links` 说清楚。
pub fn build_links(set: &PlanSet) -> Vec<Link> {
    let mut links = Vec::new();
    let rows = &set.rows;

    let gateways: Vec<&PlanRow> = rows
        .iter()
        .filter(|r| matches!(cls_of(r), "gateway" | "router"))
        .collect();
    let olts: Vec<&PlanRow> = rows.iter().filter(|r| cls_of(r) == "olt").collect();
    let splitters: Vec<&PlanRow> = rows.iter().filter(|r| cls_of(r) == "splitter").collect();
    let onus: Vec<&PlanRow> = rows
        .iter()
        .filter(|r| matches!(cls_of(r), "onu" | "optical_ap"))
        .collect();

    // ① 全光侧：网关 → OLT → 分光器 → ONU / 光 AP
    if !olts.is_empty() {
        // 多台 OLT 视为并列上联到网关，逐条建边（不合并成一条，免得看不出是几台）
        if let Some(gw) = gateways.first() {
            for olt in olts.iter() {
                links.push(Link {
                    from: gw.label.clone(),
                    to: olt.label.clone(),
                    ports: olt.qty as f64,
                    capacity: downlink_ports(gw),
                    port_kind: "电口 / 光口",
                    capacity_unknown: downlink_per_unit(gw) <= 0.0,
                    from_cls: cls_of(gw).to_string(),
                    // 网关只有一台（ensure_gateway 只补一行），键写常量。
                    // review 265：原来用 OLT 的下标当网关键，是「假唯一」——三台 OLT 会得到
                    // gw#0/1/2 三个键；今天 check_links 跳过网关所以看不出错，但别留着。
                    from_key: "gw#0".to_string(),
                    name_typo: false,
                    silent: false,
                    machines: 0,
                });
            }
        }
    }

    // 无线控制器也要吃一个口，不进账就等于「白插」。
    // review 282 P3：AC 行原来在连接清单里一条边都没有。
    //
    // review 286 P2 / 289 建议①②：**挂哪儿看拓扑**——有接入 / 核心交换机时 AC 就近挂交换机（现场通常这么接），
    // 只有纯 AP 单（没有交换层）才直连网关。原来一律挂网关，与 `ensure_gateway` 的端口账
    // 一起把「网关正好插满」的单多算一个口，判成差 1。两边口径必须同步改。
    {
        let switches: Vec<&PlanRow> = rows
            .iter()
            .filter(|r| matches!(cls_of(r), "switch" | "chassis"))
            .collect();
        // 挑口最多的那层承载 AC：管理设备接在容量最大的交换机上最不容易插不下。
        let host: Option<&PlanRow> = switches
            .iter()
            .copied()
            .max_by(|a, b| {
                downlink_ports(a)
                    .partial_cmp(&downlink_ports(b))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .or_else(|| gateways.first().copied());
        if let Some(host) = host {
            // review 289 建议①：AC 这条边的键原来写的是**标签**（`sw#接入交换机`），
            // 而交换机自己的边全用**行序**（`sw#0`）——264~272 立的规矩是「gw·sw 键按行序，
            // 同名才算一台」，这条新边绕过去了：两行都叫「接入交换机」时，账合并到哪个键上说不清。
            // 改成和交换机边同一个键，顺带把 review 289 建议② 一起解决了：
            // 合成一组之后，AC 那 1 个口就进了 `check_links` 的 used 合计，
            // 交换机侧不再「白插一个口」。
            let host_key = if cls_of(host) == "gateway" {
                "gw#0".to_string()
            } else {
                match switches.iter().position(|r| std::ptr::eq(*r, host)) {
                    Some(ui) => format!("sw#{ui}"),
                    // 理论上 host 一定来自 switches；真取不到时**不能**退回 `gw#0`——
                    // `check_links` 按 `from_key` 去重，网关自己的边先占了 `gw#0`，
                    // 这条 `from_cls=switch` 的同键边会被整条 `continue` 掉：兜底反而等于静默丢边。
                    // 用一个只属于它的键，让边照样进连接清单（review 292 P3）。
                    None => "sw#unknown".to_string(),
                }
            };
            for ac in rows.iter().filter(|r| cls_of(r) == "ac") {
                let key = host_key.clone();
                links.push(Link {
                    from: host.label.clone(),
                    to: ac.label.clone(),
                    ports: 1.0,
                    capacity: downlink_ports(host),
                    port_kind: "电口",
                    capacity_unknown: downlink_per_unit(host) <= 0.0,
                    from_cls: cls_of(host).to_string(),
                    from_key: key,
                    name_typo: false,
                    silent: false,
                    machines: 0,
                });
            }
        }
    }

    // 分光器侧：OLT → 分光器、分光器 → ONU。
    // 不挂在 `if !olts.is_empty()` 里面——缺 OLT 的方案本身不可交付，但连接段仍应把
    // 「分光器下面挂了几个口」算出来，不能因为上游缺口就整段哑掉。
    if !splitters.is_empty() {
        let total_split: f64 = splitters.iter().map(|q| q.qty as f64).sum();
        // 没有 OLT 时不建「上游 → 分光器」这条边：缺层在方案里已经明说不可交付，
        // 这里再造一条「（没有 OLT）→ 分光器」只会让人以为引擎自己知道少了什么。
        // review 261 其余：分光器明细按层拆行后，这里若还按「一批」建一条边，
        // 就会打出「分光器（OLT C 这一层） 等 3 台合计（23 个PON 分光口）」——
        // 23 是全批的口数，却挂在一层的名字上，读起来像那一层有 23 个口。
        // 拆过行的（每行名字能对上某台 OLT）就逐层建边：谁带谁一目了然，
        // 口数校验也落到各自层上（每台 OLT vs 它那一层的分光器）。
        // 同名层（两层都写「OLT」）不能按名字配对：按**行序**逐台配对，
        // 每对一条边，`from_key` 用行序，结账时才不会被合并成一台。
        let mut used = vec![false; splitters.len()];
        let mut matched = 0usize;
        // 精确名配对（客户按标准写法写的行）。
        // 两层同名时按行序随意对会给健康单造出假缺口（review 266 必修②：20 台挂到 4 口那台，
        // 冒出「差 16 个口」）——同名组里按台数从大到小对到大口那台，先保证不误报；
        // 现场若确实反着配，改层名加序号即可。
        let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
        for (oi, olt) in olts.iter().enumerate() {
            match groups.iter_mut().find(|(label, _)| *label == olt.label) {
                Some((_, list)) => list.push(oi),
                None => groups.push((olt.label.clone(), vec![oi])),
            }
        }
        for (label, mut ois) in groups {
            let want = splitter_row_label(&label);
            let mut rows: Vec<usize> = splitters
                .iter()
                .enumerate()
                .filter(|(si, sp)| !used[*si] && sp.label == want)
                .map(|(si, _)| si)
                .collect();
            if rows.is_empty() {
                continue;
            }
            ois.sort_by(|a, b| {
                downlink_ports(olts[*b])
                    .partial_cmp(&downlink_ports(olts[*a]))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            rows.sort_by(|a, b| splitters[*b].qty.cmp(&splitters[*a].qty));
            // review 267 必修③：3 台同名 OLT 只有 2 行分光器时，`zip` 会把第 3 台**静默丢掉**——
            // 它既没有边、也没有任何提示，单子照样出价，客户以为每台都配了分光器。
            // 剩下的机器各留一条占位边（`silent`，不上「连接」清单），由 check_links 出声。
            let zipped = ois.len().min(rows.len());
            for oi in ois.iter().skip(zipped) {
                links.push(Link {
                    from: olts[*oi].label.clone(),
                    to: "（没有分到分光器）".to_string(),
                    ports: 0.0,
                    // 这台（这一行）有几台机器：出声时按它反推「有几台没分到」，
                    // 不许再用「台数 − 边数」推——两者口径不同（review 268 必修）。
                    machines: olts[*oi].qty,
                    capacity: downlink_ports(olts[*oi]),
                    port_kind: port_kind("olt"),
                    capacity_unknown: false,
                    from_cls: "olt".to_string(),
                    from_key: format!("olt#starved#{oi}"),
                    name_typo: false,
                    silent: true,
                });
            }
            for (oi, si) in ois.iter().zip(rows.iter()) {
                let olt = olts[*oi];
                let sp = splitters[*si];
                used[*si] = true;
                matched += 1;
                links.push(Link {
                    from: olt.label.clone(),
                    to: sp.label.clone(),
                    ports: sp.qty as f64,
                    capacity: downlink_ports(olt),
                    port_kind: port_kind("olt"),
                    capacity_unknown: downlink_per_unit(olt) <= 0.0,
                    from_cls: "olt".to_string(),
                    from_key: format!("olt#{oi}"),
                    name_typo: false,
                    silent: false,
                    machines: 0,
                });
            }
        }
        // review 265 必修：行名写坏（`分光器（OLT A 这层）`）不等于「缺 OLT」。
        // 从括号里取层名，若对得上某台**已选** OLT，就按它归层——否则会对着明细里明明
        // 选出来的 OLT A 说「补一台 OLT」，那是一句会让人多花 1,999 的假话。
        // 同一层的分光器写了几行（名字写坏、或干脆写了两遍）都并到那台 OLT 上：
        // from_key 相同 → check_links 里口数相加、容量只取一次，账才是对的。
        let mut extra: Vec<(usize, Vec<usize>)> = Vec::new();
        // 同名已选 OLT ≥2 台时**不许认领**：名字一样，认到哪台都是猜，猜错就把一层的口数
        // 记到另一台头上（review 266 必修②：两层都叫 OLT，4 口那台凭空差 19 个口）。
        // 这种行进「分不清归哪台」单列，只提示改行名，不进口数核算。
        let mut ambiguous: Vec<(String, Vec<usize>)> = Vec::new();
        for (si, sp) in splitters.iter().enumerate() {
            if used[si] {
                continue;
            }
            let Some(name) = embedded_layer(&sp.label) else { continue };
            let same: Vec<usize> = olts
                .iter()
                .enumerate()
                .filter(|(_, o)| o.label == name)
                .map(|(oi, _)| oi)
                .collect();
            if same.len() > 1 {
                match ambiguous.iter_mut().find(|(n, _)| *n == name) {
                    Some((_, list)) => list.push(si),
                    None => ambiguous.push((name, vec![si])),
                }
                continue;
            }
            let Some(oi) = same.first().copied() else { continue };
            used[si] = true;
            matched += 1;
            match extra.iter_mut().find(|(o, _)| *o == oi) {
                Some((_, list)) => list.push(si),
                None => extra.push((oi, vec![si])),
            }
        }
        for (name, list) in ambiguous {
            let rows: Vec<&PlanRow> = list.iter().map(|si| splitters[*si]).collect();
            links.push(Link {
                from: format!("（分不清归哪台的层）"),
                to: many_label(&rows, &rows[0].label, rows.len()),
                ports: rows.iter().map(|sp| sp.qty as f64).sum(),
                capacity: 0.0,
                port_kind: port_kind("olt"),
                capacity_unknown: false,
                from_cls: "olt".to_string(),
                from_key: format!("olt#ambiguous#{name}"),
                // 这条自己有一句「分不清归哪台」，不再叠一句「改行名」
                name_typo: false,
                silent: false,
                machines: 0,
            });
            list.iter().for_each(|si| used[*si] = true);
        }
        for (oi, list) in extra {
            let rows: Vec<&PlanRow> = list.iter().map(|si| splitters[*si]).collect();
            // 有一条不是标准写法就要提示改行名（标准写法写对的那几行不用背锅）
            let typo = rows.iter().any(|sp| sp.label != splitter_row_label(&olts[oi].label));
            links.push(Link {
                from: olts[oi].label.clone(),
                to: many_label(&rows, &rows[0].label, rows.len()),
                ports: rows.iter().map(|sp| sp.qty as f64).sum(),
                capacity: downlink_ports(olts[oi]),
                port_kind: port_kind("olt"),
                capacity_unknown: downlink_per_unit(olts[oi]) <= 0.0,
                from_cls: "olt".to_string(),
                from_key: format!("olt#{oi}"),
                name_typo: typo,
                silent: false,
                machines: 0,
            });
        }
        // 没配对上的分光器（某层没选出 OLT）：**只带它自己的台数**，
        // 上游写成「（缺 OLT 的那层）」、容量 0——不许把别的层的分光器算到有货那台 OLT 头上。
        // 原来兜底边带 total_split（含已配对），把「大层没机器」的账记到微层 4 个口上，
        // 客户看到「27 个口 … 只有 4 个」像是微层带不动（review 262 必修②）。
        // 一行都没配上（客户手写「分光器」这种老写法）：退回整批一条边，
        // 容量按各 OLT 合计——这是老口径，不动它。
        if matched == 0 && !olts.is_empty() {
            links.push(Link {
                from: many_label(&olts, &olts[0].label, olts.len()),
                to: many_label(&splitters, &splitters[0].label, splitters.len()),
                ports: total_split,
                capacity: sum_capacity(&olts),
                port_kind: port_kind("olt"),
                capacity_unknown: olts.iter().all(|o| downlink_per_unit(o) <= 0.0),
                from_cls: "olt".to_string(),
                from_key: "olt#all".to_string(),
                name_typo: false,
                silent: false,
                machines: 0,
            });
            used.iter_mut().for_each(|u| *u = true);
        }
        let unpaired: Vec<&PlanRow> = splitters
            .iter()
            .enumerate()
            .filter(|(si, _)| !used[*si])
            .map(|(_, sp)| *sp)
            .collect();
        // 整单没有 OLT 时不建这条：缺层在方案里已经明说不可交付，
        // 再造一条「（缺 OLT 的那层）→ 分光器」只会让人以为引擎知道少了什么。
        if !unpaired.is_empty() && !olts.is_empty() {
            let n: f64 = unpaired.iter().map(|r| r.qty as f64).sum();
            links.push(Link {
                from: "（缺 OLT 的那层）".to_string(),
                to: many_label(&unpaired, &unpaired[0].label, unpaired.len()),
                ports: n,
                capacity: 0.0,
                port_kind: port_kind("olt"),
                capacity_unknown: false,
                from_cls: "olt".to_string(),
                from_key: "olt#missing".to_string(),
                name_typo: false,
                silent: false,
                machines: 0,
            });
        }
        // 分光器 → ONU：按 ONU 行逐条建边，口数不跨行合计（免得记到错的对象头上）。
        // 拆成多行时聚合名要说清是「合起来多少台」——不然「等 3 台合计」会被读成一行有那么多口。
        // review 264 必修：只有**真按层配上**的分光器才能叫「按 OLT 层拆分」。
        // 原来判据只有「各行 label 是否一致」：客户手写两行分光器（甲/乙）也会被叫成
        // 「按 OLT 层拆分」，而同屏上一句刚说「没按层对上，按整批结账」——两句互相否定。
        let all_paired = matched > 0 && unpaired.is_empty();
        let split_label = if splitters.iter().all(|r| r.label == splitters[0].label) {
            many_label(&splitters, &splitters[0].label, splitters.len())
        } else if all_paired {
            format!("分光器（按 OLT 层拆分，共 {} 台）", total_split as u32)
        } else {
            format!("分光器（明细 {} 行，共 {} 台）", splitters.len(), total_split as u32)
        };
        let split_cap = sum_capacity(&splitters);
        for onu in &onus {
            links.push(Link {
                from: split_label.clone(),
                to: onu.label.clone(),
                ports: onu.qty as f64,
                capacity: split_cap,
                port_kind: port_kind("splitter"),
                capacity_unknown: splitters.iter().all(|q| downlink_per_unit(q) <= 0.0),
                from_cls: "splitter".to_string(),
                from_key: "split#all".to_string(),
                name_typo: false,
                silent: false,
                machines: 0,
            });
        }
    }

    // ② 以太网侧：按层位从高到低串起来（核心 → 汇聚 → 接入）
    let mut switches: Vec<&PlanRow> = rows
        .iter()
        .filter(|r| matches!(cls_of(r), "switch" | "chassis"))
        .collect();
    // 层位判得出的排前面（rank 大的在上），判不出的保持原序垫底——**不猜层级**。
    // 排序是全序：先按层位降序；**写了层位**的同层再按标签字节序（与行序无关）。
    // 没写层位（rank=0）的同层行保持客户原来的先后——那批行本来就分不清谁上谁下，
    // 按标签重排只会让「8 口接入机」压到「24 口核心」头上（round 547 实测探针 385 条边哈希全变）。
    switches.sort_by(|a, b| {
        let ra = effective_layer(&a.label, a.layer.as_deref()).map(layer_rank).unwrap_or(0);
        let rb = effective_layer(&b.label, b.layer.as_deref()).map(layer_rank).unwrap_or(0);
        match rb.cmp(&ra) {
            std::cmp::Ordering::Equal if ra > 0 => a.label.as_str().cmp(b.label.as_str()),
            other => other,
        }
    });
    // review 274 后续（round 275）：原来这里只按**相邻两行**串边，有两个洞：
    // ① 以太网单（没有 OLT）里网关一条边都不建——网关净下联口从来没参与过校验，
    //    1 个口的网关接 10 台汇聚也照样出价；
    // ② 同层的多行（10 台汇聚平铺）被串成 10 级链：断一环整片掉，且网关只看到 1 条边。
    // 现在改成「按层位挂到上层，挂不上就挂网关」：每行找它前面**层位更高**的那行当上游，
    // 找不到就挂网关；同层位互不串接。
    // round 541（收 T28 round 535 裁定）：并列在最上层时挂给**下联口最多**的那台，
    // 并列再按标签字典序（`<` 按字节比，稳定可复现）。
    // 为什么不是行序：行序是电子表格的产物——同一份单把两台同型号核心对调行序，
    // 金额一分不动、父子边却全变（T28 实测 40d335 → bdb074）。也不是按名称分域
    // （「办公网/智能网」是客户自定义词，词表无界）。
    let top_idx = if switches.is_empty() {
        0
    } else {
        let top_rank = effective_layer(&switches[0].label, switches[0].layer.as_deref())
            .map(layer_rank)
            .unwrap_or(0);
        let mut best: Option<usize> = None;
        for (i, r) in switches.iter().enumerate() {
            let rk = effective_layer(&r.label, r.layer.as_deref()).map(layer_rank).unwrap_or(0);
            if rk != top_rank {
                continue;
            }
            best = Some(match best {
                None => i,
                Some(b) => {
                    // 写了层位：取标签最大的那台，对调行序不影响结果。
                    // round 549（T28 P2-547-2）：没写层位时**按下联口多少**选，不再取行序第一台。
                    // 行序是电子表格的产物：同一份单把 9 口那行挪到最前，整单从「不可交付」
                    // 变成正常出价（T28 实测 14271/15814/20034 ↔ 拦）。541 定的「不确定就挂
                    // 最上层」本身没错，错在「谁是最上层」用行序猜。下联口是已选机型的真值
                    // （`downlink_ports` → `row.cand.supply`），口多的那台当父，至少装得下。
                    // 并列再按标签字节序，对调行序不影响结果。
                    if top_rank == 0 {
                        let (ca, cb) = (downlink_ports(r), downlink_ports(switches[b]));
                        if ca > cb + 1e-9 {
                            i
                        } else if (ca - cb).abs() <= 1e-9
                            && r.label.as_str() > switches[b].label.as_str()
                        {
                            i
                        } else {
                            b
                        }
                    } else if r.label.as_str() > switches[b].label.as_str() {
                        i
                    } else {
                        b
                    }
                }
            });
        }
        best.unwrap_or(0)
    };
    // round 547（T28 P2-541-1）：541 只修了「没写层位」那一档（rank=0 挂 top_idx），
    // 写了层位的层还在用「最近出现过的同层核心」——那是行序的另一种写法。
    // T28 把两台同型号核心**对调两行**（其余一字不动）：4 个接入层 + 广播全部改挂另一台，
    // 15 台下联压到只有 8 个电口的机器上，三档全变「不可交付」（e: 40d335 → d7f927）。
    // 现在每个层位都先算出「这一层里最该当父的那台」（下联口最多，并列按标签字节序），
    // 上层一律取它，与行序无关。
    let mut best_by_rank: Vec<Option<usize>> = vec![None; 4]; // rank 0..3
    for (i, r) in switches.iter().enumerate() {
        let rk = effective_layer(&r.label, r.layer.as_deref())
            .map(layer_rank)
            .unwrap_or(0) as usize;
        if rk > 3 {
            continue;
        }
        best_by_rank[rk] = Some(match best_by_rank[rk] {
            None => i,
            Some(b) => {
                if rk == 0 {
                    b
                } else if r.label.as_str() > switches[b].label.as_str() {
                    i
                } else {
                    b
                }
            }
        });
    }
    for (si, row) in switches.iter().enumerate() {
        let rank = effective_layer(&row.label, row.layer.as_deref())
            .map(layer_rank)
            .unwrap_or(0) as usize;
        // 上层 = 层位比本行高的、最近出现过的那行（核心 → 汇聚 → 接入）。
        // round 535（用户 2026-12-14 拍板「按角色分层，挂最上层交换机」）：
        // 层位**判不出来**的行（rank=0），以前按「最近出现过的更高层」挂——案例1 于是
        // 串成「接入接接入」（弱电/广播挂在 8 口接入机下），还白占它两个下联口。
        // 客户没写层位 ≠ 它是接入层的下一级；默认当接入层，挂到**最上面那台交换机**，
        // 没有交换机才挂网关。每层仍只有一条上联，网关口不会按台数涨。
        let upper_idx = if rank == 0 {
            // round 541：挂的是 `top_idx`（下联口最多的那台），不再是「排第 0 位」。
            if si != top_idx {
                Some(top_idx)
            } else {
                None
            }
        } else {
            ((rank + 1)..4).find_map(|r| best_by_rank[r])
        };
        match upper_idx {
            Some(ui) => {
                let upper = switches[ui];
                links.push(Link {
                    from: upper.label.clone(),
                    to: row.label.clone(),
                    ports: row.qty as f64,
                    capacity: downlink_ports(upper),
                    port_kind: port_kind(cls_of(upper)),
                    capacity_unknown: downlink_per_unit(upper) <= 0.0,
                    from_cls: cls_of(upper).to_string(),
                    from_key: format!("sw#{ui}"),
                    name_typo: false,
                    silent: false,
                    machines: 0,
                });
            }
            None => {
                // 判不出层位、或本行就是最上层：挂到网关（网关那侧的账在 check_gateway_uplinks）。
                // 没有 OLT 时网关才是这个网的顶；有 OLT 的整网里 OLT 已占上面的口，
                // 交换机仍要有一条上去的边，否则「交换机没有上游」看不出来。
                if let Some(gw) = gateways.first() {
                    links.push(Link {
                        from: gw.label.clone(),
                        to: row.label.clone(),
                        ports: row.qty as f64,
                        capacity: downlink_ports(gw),
                        port_kind: "电口 / 光口",
                        capacity_unknown: downlink_per_unit(gw) <= 0.0,
                        from_cls: cls_of(gw).to_string(),
                        from_key: "gw#0".to_string(),
                        name_typo: false,
                        silent: false,
                        machines: 0,
                    });
                }
            }
        }
    }
    // review 270 建议②：`silent` 与 `machines` 编码的是同一件事（占位边 + 它带几台），
    // 今天一一对应，全靠注释维系。加一条不变式：只改一个字段时自测立刻爆。
    debug_assert!(
        links.iter().all(|l| l.silent == (l.machines > 0)),
        "silent 与 machines 必须一一对应：占位边才有台数，普通边必须 machines=0"
    );
    links
}

/// 网关下联口账（review 272 下一步 / 挂账「N 层共用一台网关」）。
///
/// 全光单里 N 层 OLT 并列上联到同一台网关，每层（每台）要占 1 个下联口。
/// 原来网关一律跳过口级核算，于是「5 口网关接 5 层 OLT」这种装不下的单也照样出价，
/// 一句提示都没有。
///
/// 口径：`link.capacity` 已经是**净下联口**（`downlink_per_unit` 给网关扣了 1 个上行口），
/// 所以直接拿台数比它，不再另加预留——加就是重复扣。
///
/// **只提示、不判死**：OLT 上联可以走 SFP/SFP+，只要总口数够就不算装不下；
/// 但总口数都不够时，现场要么串联、要么换网关，属于要客户拍板的事，不静默放过。
/// **单网关单**的便捷入口（只有测试在用）。要按计划行数判「是不是双网关单」请用
/// [`check_gateway_uplinks_with`] —— 它多一个 `gw_rows` 参数。
pub fn check_gateway_uplinks(links: &[Link]) -> Vec<String> {
    check_gateway_uplinks_with(links, None, 1)
}

/// 同 [`check_gateway_uplinks`]，但带上「**本单能选的**网关里最宽的净下联口数」。
///
/// review 286 的 P3：`r275_chain10`（10 层汇聚直连网关）被选中一台 4 口机，
/// 屏幕写「差 6 个」——客户第一反应是「换台口多的」，可本单能选的网关里最宽也只有 9 个净下联口，
/// 这单要接 10 台，**换哪台都差 1**。`clamp_gateway_ports` 早就按最宽封过顶，
/// 只是这句话没跟着改口，等于给了一条不存在的出路。
/// 网关「净下联口不够」的缺口，**结构化**一份（review 302 建议④）。
///
/// 原来这条缺口只活在散文里（【连接】那一行），不进偏离清单——同一份输出里
/// 「口数差 4 个」比「板卡超配」更像偏离，却只有后者走正规登记。现在两边同源：
/// 提示句与偏离行都从 `gateway_port_shortfalls` 取，不许各算一遍。
///
/// 返回 `(网关行名, 净下联口, 要接的台数, 库里有够用的最宽口数)`；
/// 最后一个 `None` = 库里没有更宽且够用的（所以「换台口多的」是假出路）。
pub fn gateway_port_shortfalls(
    links: &[Link],
    widest: Option<f64>,
    gw_rows: usize,
) -> Vec<(String, f64, f64, Option<f64>)> {
    let mut out: Vec<(String, f64, f64, Option<f64>)> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    // review 304 P2-2（278/279 的裁定）：**写了 ≥2 台网关的单，不判网关口够不够**。
    // 主备接法下第一台要独自承担全部上游，双出口分担时每台只承担一半——拓扑没定，
    // 「本单能选的网关都装不下」就是替客户做了一个他没做的决定，还会和【连接】那行
    // 「连接账只按第一台算，接法请人工确认」自相矛盾。宁可不说。
    //
    // **判据必须数计划里的网关行**（`set.rows`），不能数 `links`：建边只用 `gateways.first()`，
    // 双网关单的 links 里永远只有一台——第一版按 links 去数，双网关单照样报缺口（实测复现）。
    if gw_rows >= 2 {
        return out;
    }
    for l in links
        .iter()
        .filter(|l| matches!(l.from_cls.as_str(), "gateway" | "router"))
    {
        if seen.contains(&l.from_key) {
            continue;
        }
        seen.push(l.from_key.clone());
        let group: Vec<&Link> = links
            .iter()
            .filter(|x| {
                x.from_key == l.from_key && matches!(x.from_cls.as_str(), "gateway" | "router")
            })
            .collect();
        // 每条边的 `ports` 是「这一行的台数」：一行 qty=2 就要占 2 个口。
        let uplinks: f64 = group.iter().map(|x| x.ports).sum();
        let cap = l.capacity;
        if cap <= 0.0 || uplinks <= 0.0 || uplinks <= cap + 1e-9 {
            continue;
        }
        let wider_ok = widest.filter(|w| w + 1e-9 >= uplinks && *w > cap + 1e-9);
        out.push((l.from.clone(), cap, uplinks, wider_ok));
    }
    out
}

pub fn check_gateway_uplinks_with(
    links: &[Link],
    widest: Option<f64>,
    gw_rows: usize,
) -> Vec<String> {
    let mut out = Vec::new();
    for (from, cap, uplinks, wider_ok) in gateway_port_shortfalls(links, widest, gw_rows) {
        // review 273 建议②：这里原来写死「N 行 OLT」，纯以太网星接时会说错话；
        // 建议③：也不再承诺「换一台口数够的网关」——自动补网关已按库里最宽的选，
        // 库里没有更宽的时候这句是假出路。
        let tail = match (widest, wider_ok) {
            // 连库里最宽的那台都塞不下：别再让人去「换台口多的」。
            (Some(w), None) if w >= cap - 1e-9 && w + 1e-9 < uplinks => format!(
                "本单能选的网关里最宽也只有 {w:.0} 个净下联口，这单要接 {uplinks:.0} 台——**换网关也差 {:.0} 个**：把下面几层改成串联，或中间加一台交换机（报价单里若有还没定品类的设备，可能还有更宽的机器；先定完品类再决定）",
                uplinks - w
            ),
            // 库里有更宽的、够用的机子：这才是可执行的出路。
            (_, Some(w)) => format!("本单能选的网关里还有净下联 {w:.0} 个口的，换那台就够"),
            _ => "把下面几层改成串联、或中间加一台交换机".to_string(),
        };
        let group_len = links
            .iter()
            .filter(|x| {
                x.from == from && matches!(x.from_cls.as_str(), "gateway" | "router")
            })
            .count();
        out.push(format!(
            "【连接】{} 只有 {cap:.0} 个下联电口（已扣掉 1 个给上行）：下面 {} 条上联（共 {uplinks:.0} 台设备）各要占 1 个，差 {:.0} 个——这台接不下：{}",
            from,
            group_len,
            uplinks - cap,
            tail
        ));
    }
    out
}

/// 校验：口数够不够、该建的有没有因为判不出而没建。
///
/// **不改任何计划行**，只产出给人看的话。
/// round 321（三园区自查：4 台汇聚 ×4 个万兆口，下挂 24 台接入）。
///
/// 「上联通道」（D-455）只判「有没有共同可用的口」，判不了**速率**：一个汇聚每台 4 个万兆口、
/// 要下联 6 台接入，通道有（还有 24 个千兆电口），但其中 2 条只能是千兆——带宽掉一个档，
/// 输出里一个字不说，客户以为六条都是万兆。这与「拒绝小马拉大车」是同一条口径。
///
/// 只认「交换 / 机框 → 交换 / 机框」的边（AP / ONU / 网关各有各的账），
/// 且只在**上游确实有万兆口**时才说（没有万兆口就谈不上降速，电口本来就是本分）。
pub fn check_uplink_speed(set: &PlanSet, links: &[Link]) -> Vec<String> {
    let mut out = Vec::new();
    let mut done: Vec<String> = Vec::new();
    for link in links {
        if link.silent || done.contains(&link.from_key) {
            continue;
        }
        let Some(up) = set.rows.iter().find(|r| r.label == link.from) else { continue };
        if !matches!(cls_of(up), "switch" | "chassis") {
            continue;
        }
        let Some(down) = set.rows.iter().find(|r| r.label == link.to) else { continue };
        if !matches!(cls_of(down), "switch" | "chassis") {
            continue;
        }
        let tens = supply(up, "fiber_10g_ports");
        if tens <= 0.0 {
            continue;
        }
        let per_unit = (link.ports / up.qty.max(1) as f64).ceil();
        if per_unit <= tens {
            continue;
        }
        done.push(link.from_key.clone());
        out.push(format!(
            "【连接】{} 每台只有 {:.0} 个万兆口，这一层每台要下联 {:.0} 台——其中至少 {:.0} 条走不了万兆（只能千兆电口 / 千兆光口）：要全万兆就换万兆口更多的机型，或多加一台{}",
            up.label,
            tens,
            per_unit,
            per_unit - tens,
            up.label
        ));
    }
    out
}

/// round 540（收 T28 P2-535-1 必修）：上联通道校验必须吃**连接表的真实父边**。
///
/// 原来 `plan_network` 里这段拿 `set.rows` 里**相邻两行**当上下层，`build_links` 的父边
/// 却是按层位排出来的——两套拓扑。实测（T28 round 535）：把一行「弱电交换机」放回原件位置
/// （各接入层之前），经济档被判 `[UPLINK_NONE] …上层余电口 -1` 不可交付；只把它挪到第 5 位
/// 就正常出 71673——而连接表里**根本没有**那条父子边。同一份清单，两个答案。
///
/// 现在只判 `build_links` 真有的边；没有父边就不判（未知层挂最上层那条边照样会出）。
/// 余量调 `kids`：一台上层的下游是它**全部**子边的台数之和，不是相邻那一个。
pub struct UplinkFinding {
    pub up: String,
    pub down: String,
    pub blocked: bool,
    pub code: &'static str,
    pub detail: String,
}

pub fn uplink_findings(set: &PlanSet) -> Vec<UplinkFinding> {
    use ictwb_consistency::UplinkPorts;
    let links = build_links(set);
    // 父边按名字聚合。两层同名（都叫「OLT」/「交换机」）时这里会合并——与连接表的口径一致，
    // 只是别把它当「按唯一键分组」（那本账在 `check_links` 里用 `from_key`）。
    let mut kids: std::collections::BTreeMap<&str, f64> = std::collections::BTreeMap::new();
    for l in &links {
        *kids.entry(l.from.as_str()).or_default() += l.ports;
    }
    let optics = |r: &PlanRow| -> f64 {
        (r.cand.supply.get("fiber_ports").copied().unwrap_or(0.0)
            + r.cand.supply.get("fiber_10g_ports").copied().unwrap_or(0.0))
            * f64::from(r.qty)
    };
    let mut out: Vec<UplinkFinding> = Vec::new();
    let mut seen: Vec<(String, String)> = Vec::new();
    for l in &links {
        let (Some(up), Some(down)) = (
            set.rows.iter().find(|r| r.label == l.from),
            set.rows.iter().find(|r| r.label == l.to),
        ) else {
            continue;
        };
        if !matches!(cls_of(up), "switch" | "chassis") || !matches!(cls_of(down), "switch" | "chassis")
        {
            continue;
        }
        if seen.iter().any(|(a, b)| a == &l.from && b == &l.to) {
            continue;
        }
        seen.push((l.from.clone(), l.to.clone()));
        let up_dn = kids.get(l.from.as_str()).copied().unwrap_or(l.ports);
        // 下游台数一律取连接表的子边（leaf 就是 0）。
        // round 540：原来 leaf 兜底成「全单 AP 台数」（round 322 的写法），三层并列时
        // 那 60 台 AP 会被算到**每一台** leaf 头上——实测 t329c 里 B 的余电口被算成 -10，
        // 指到的却是 B，真正的短板是 A（9 口要接 10 台）。终端装不装得下归端口账
        // （PORT_SHORT）管，这里只问「两层之间接不接得上」。
        let down_dn = kids.get(l.to.as_str()).copied().unwrap_or(0.0);
        let (Some(up_c), Some(dn_c)) = (
            up.cand.supply.get("copper_ports").copied(),
            down.cand.supply.get("copper_ports").copied(),
        ) else {
            continue; // 电口数取不到，不判
        };
        // 光口要算**万兆 SFP+**（round 322）：万兆口插千兆模块就是千兆光口。
        let up_ports = UplinkPorts {
            fiber: optics(up),
            copper_spare: up_c * f64::from(up.qty) - up_dn - f64::from(up.qty),
            speed_mbps: up.cand.supply.get("uplink_speed").copied(),
        };
        let down_ports = UplinkPorts {
            fiber: optics(down),
            copper_spare: dn_c * f64::from(down.qty) - down_dn - f64::from(down.qty),
            speed_mbps: down.cand.supply.get("uplink_speed").copied(),
        };
        if let Some(f) = ictwb_consistency::check_uplink_path(up_ports, down_ports) {
            // round 540：余电口为负时把账摊开，指到具体那台。「余电口 -2」读者没法照着改单。
            let mut detail = f.detail;
            if up_ports.copper_spare < 0.0 {
                detail.push_str(&format!(
                    "（「{}」电口 {}×{} 台 = {:.0}，要接 {:.0} 台下联 + {} 个上联，差 {:.0} 个）",
                    up.label, up_c, up.qty, up_c * f64::from(up.qty), up_dn, up.qty,
                    -up_ports.copper_spare
                ));
            }
            out.push(UplinkFinding {
                up: up.label.clone(),
                down: down.label.clone(),
                blocked: f.severity == ictwb_consistency::Severity::Block,
                code: f.code,
                detail,
            });
        }
    }
    out
}

pub fn check_links(set: &PlanSet, links: &[Link]) -> Vec<String> {
    let mut out = Vec::new();
    let mut done: Vec<String> = Vec::new();
    // 「明细已是按层拆的多行」才谈得上「没按层对上」：客户只写一行分光器时，
    // 整批结账本来就是对的，不该打提示。
    // 只认「引擎拆出来的行」（`分光器（X 这一层）`）：客户手写两行分光器从没说要按层，
    // 对它说「确认明细是按层拆的行」是噪声（review 264 建议①）。
    // round 445（P3-443-3）：原来靠「以『分光器（』开头、以『 这一层）』结尾」判，
    // 改一个字就静默失效。现在看 `layer` 字段（拆行时由 `plan` 写入），
    // 名字只用来做一次「生成与比对同源」的确认——两侧都调 `splitter_row_label()`。
    let looks_split = |r: &PlanRow| {
        r.layer
            .as_deref()
            .map_or(false, |ly| r.label == splitter_row_label(ly))
    };
    let split_rows = set
        .rows
        .iter()
        .filter(|r| cls_of(r) == "splitter" && looks_split(r))
        .count();
    for link in links {
        // 同一上联方的所有下联行共用同一批口：按用量合计比容量，且每个上联方只报一次。
        // **按 from_key 去重，不按名字**：两层都叫「OLT」时名字会撞，
        // 按名字分组会把两台合并成一台（各 100 口），再用第一条的容量（4 口）判，
        // 于是健康单报出「差 19 个口」（review 262 必修①）。
        if done.contains(&link.from_key) {
            continue;
        }
        done.push(link.from_key.clone());

        // 网关/路由器只往上带链路，不做口级核算：它至少有 1 个 LAN 口，
        // 拿「参数里没取到口数」去警告客户，只会让人白跑一趟补参数。
        if matches!(link.from_cls.as_str(), "gateway" | "router") {
            continue;
        }
        // review 263 必修：缺 OLT 的那层不是「口数不够」，是「没有上游」。
        // 原来走通用文案会说「这台（这批）只有 0 个」，对一台不存在的机器说话，
        // 还把 25 台（台数）说成 25 个口。单列一句，把缺的是什么讲清。
        // 占位边（同名 OLT 有台没分到分光器）只出声，不进口数核算；出声那句在下面按名字统一打。
        if link.from_key.starts_with("olt#starved#") {
            continue;
        }
        if link.from_key.starts_with("olt#ambiguous#") {
            let name = link.from_key.trim_start_matches("olt#ambiguous#").to_string();
            let n: u32 = set
                .rows
                .iter()
                .filter(|r| cls_of(r) == "olt" && r.label == name)
                .map(|r| r.qty)
                .sum();
            out.push(format!(
                "【连接】{}：本单有 {} 台都叫「{}」，分不清这行归哪台——给层名加序号（{} 1 / {} 2）或按标准写法每层一行，改好再下单；这几行没算进任何一台的口数",
                link.to, n, name, name, name
            ));
            continue;
        }
        if link.from_key == "olt#missing" {
            let claimed = embedded_layer(&link.to)
                .map(|n| format!("缺的是「{n}」这一层"))
                .unwrap_or_else(|| "缺的是 OLT 这一层".to_string());
            out.push(format!(
                "【连接】这层 {:.0} 台分光器没有上游 OLT（{claimed}）——补一台 OLT 或减掉这层分光器：{}",
                link.ports, link.to
            ));
            continue;
        }
        // review 263 建议①：层数≥2 却没按层配上时，连接账退回整批一条边——
        // 这是「明细没按层拆」的可见信号，不然逐层这件事静默消失，谁也不会发现。
        if link.from_key == "olt#all" && link.from.contains("等") && split_rows >= 2 {
            out.push(format!(
                "【连接】分光器明细没按层对上，连接账按整批结账（不分层）：{} → {}。要逐层看，请确认明细是按层拆的行",
                link.from, link.to
            ));
        }
        if link.capacity_unknown {
            out.push(format!(
                "【连接】{}：参数里没取到下联口数，核对不了「接 {}（{} 个口）」够不够——先补这个参数",
                link.from, link.to, link.ports
            ));
            continue;
        }
        let used: f64 = links
            .iter()
            .filter(|l| l.from_key == link.from_key)
            .map(|l| l.ports)
            .sum();
        if link.capacity + 1e-9 < used {
            // 合并成一笔账后，客户只看得见第一条边的行名，会以为只挂了一行；
            // 把这台名下所有分光器行名一起列出来（review 266 建议②）。
            let mut rows: Vec<&str> = Vec::new();
            for l in links.iter().filter(|l| l.from_key == link.from_key) {
                if !rows.contains(&l.to.as_str()) {
                    rows.push(l.to.as_str());
                }
            }
            let rows_txt = if rows.len() > 1 {
                format!("（含：{}）", rows.join(" / "))
            } else {
                String::new()
            };
            out.push(format!(
                "【连接】{} 的下联口不够：下面一共要 {} 个口，这台（这批）只有 {} 个——差 {} 个{}",
                link.from,
                used,
                link.capacity,
                used - link.capacity,
                rows_txt
            ));
        }
    }

    // review 267 建议①：同名层按「台数降序对分光口降序」配对时是**静默**的——
    // 20 台那行直接给了 24 口那台，一句话都没有。只陈事实、不猜意图：
    // 全配上但现场可能相反 / 有机器没分到 / 有行分不清归哪台，三种收尾各说各的。
    {
        let mut groups: Vec<(String, usize, usize, usize)> = Vec::new(); // 名字, 台数, 配上的行数, 明细行数
        let ambiguous_names: Vec<String> = links
            .iter()
            .filter_map(|l| l.from_key.strip_prefix("olt#ambiguous#").map(|s| s.to_string()))
            .collect();
        for l in links.iter().filter(|l| l.from_cls == "olt" && !l.silent) {
            let n: usize = set
                .rows
                .iter()
                .filter(|r| cls_of(r) == "olt" && r.label == l.from)
                .map(|r| r.qty as usize)
                .sum::<usize>()
                .max(1);
            let row_cnt = set
                .rows
                .iter()
                .filter(|r| cls_of(r) == "olt" && r.label == l.from)
                .count();
            match groups.iter_mut().find(|(name, _, _, _)| *name == l.from) {
                Some((_, _, paired, _)) => *paired += 1,
                None => groups.push((l.from.clone(), n, 1, row_cnt)),
            }
        }
        for (name, n, paired, row_cnt) in groups {
            if n <= 1 {
                continue;
            }
            // 「有几台没分到」只认 `olt#starved#` 占位边反推出来的数（它带该行的台数）。
            // 原来用「台数 − 边数」：一台 `qty=2` 的行只建一条边，就会虚报「1 台没分到」，
            // 客户会去改一张本来对的单（review 268 必修，两个方向都会错）。
            let starved: u32 = links
                .iter()
                .filter(|l| l.from_key.starts_with("olt#starved#") && l.from == name)
                .map(|l| l.machines)
                .sum();
            // review 269 必修：有「分不清归哪台」的行时，不许断言「有 K 台没分到」——
            // 那几行可能就是给这台的，两句话同屏互相拆台。分不清优先。
            let tail = if ambiguous_names.contains(&name) {
                "；另有分不清归哪台的行，已单列一句".to_string()
            } else if starved > 0 {
                format!(
                    "；有 {starved} 台没分到（{paired} 行分光器 / {n} 台 OLT，每台至少分到 1 台；按层分完仍不够才是真缺），给层名加序号后重跑，否则这几台的账分不开"
                )
            } else if paired > 1 && row_cnt > 1 {
                // review 270 建议①：「若现场相反」是给「两行各对一台」准备的。
                // 只有一行 OLT（`qty=2`）却配了两行分光器时，一行本身没有「相反」可言，
                // 那句话会让人以为明细里写着两台、其实只有一行。
                format!("；若现场相反，给层名加序号（{name} 1 / {name} 2）后重跑")
            } else {
                String::new()
            };
            // review 271 建议①：3 台写成 2 行、后面却只给「OLT 1 / OLT 2」两个序号，
            // 客户会问「第 3 个号呢」。两个数字各有出处（台数 / 明细行数），说圆即可。
            let head = if row_cnt != n {
                format!("本单有 {n} 台、写成 {row_cnt} 行，都叫「{name}」")
            } else {
                format!("本单有 {n} 台都叫「{name}」")
            };
            out.push(format!(
                "【连接】{head}：分光器按台数从大到小配给了分光口多的那几台{tail}"
            ));
        }
    }

    // review 269 建议② / 270 建议①：一行写 N 台（`qty>1`）时，这 N 台是共用这批分光器的。
    // 原来只在「这个名字在明细里只有一行、且只配上 1 行分光器」时说——门槛太窄，
    // 两行同名（`qty` 2 + 1）或一行对上两行分光器时，共用这件事一个字都没有。
    // 现在逐**行**判：这一行 `qty>1` 且配上了 ≥1 行分光器，就出声，并说清共用了哪几行。
    {
        let olt_rows: Vec<&PlanRow> = set.rows.iter().filter(|r| cls_of(r) == "olt").collect();
        let same_name_total = |label: &str| -> usize {
            olt_rows.iter().filter(|r| r.label == label).count()
        };
        for (oi, r) in olt_rows.iter().enumerate() {
            if r.qty <= 1 {
                continue;
            }
            let key = format!("olt#{oi}");
            let mut fed: Vec<&Link> = links
                .iter()
                .filter(|l| l.from_key == key && !l.silent && l.from_cls == "olt")
                .collect();
            fed.sort_by(|a, b| a.to.cmp(&b.to));
            if fed.is_empty() {
                // 这一行的分光器没配上（缺台或分不清），由「同名层」那句说，这里不重复。
                continue;
            }
            let rows_n = fed.len();
            let hint = if same_name_total(&r.label) > 1 {
                format!("要各带自己那份，给层名加序号（{} 1 / {} 2）后分行写", r.label, r.label)
            } else {
                format!("若每台各带自己那份，请分行写成「{} 1」「{} 2」", r.label, r.label)
            };
            out.push(format!(
                "【连接】「{}」这一行写的是 {} 台，配上了 {} 行分光器（{}）——这 {} 台共用这 {} 行分光器；{}",
                r.label,
                r.qty,
                rows_n,
                fed.iter().map(|l| format!("{} 台", l.ports as u32)).collect::<Vec<_>>().join(" / "),
                r.qty,
                rows_n,
                hint
            ));
        }
    }

    // review 265 必修：行名写坏（`这层` 少了「一」）时已经按括号里的层名认回已选的 OLT，
    // 这里只提示「改行名」，不许说「补一台 OLT」——那会让人多买一台。
    {
        let mut seen: Vec<(String, String)> = Vec::new();
        for link in links.iter().filter(|l| l.name_typo) {
            let key = (link.from.clone(), link.to.clone());
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            out.push(format!(
                "【连接】{} 不是标准写法——已按括号里的名字归到 {}（不用补 OLT）；这行若本来不是给它的，改个名字或写成「{}」",
                link.to,
                link.from,
                crate::plan::splitter_row_label(&link.from)
            ));
        }
    }

    // 层序不明：多层单里判不出层位的，**建没建连要分开说**。
    // review 275 必修①：round 275 给这些行建了「各挂网关」的边，这句话却还说「没建连」——
    // 同一屏「连上了」和「没连上」并存，客户只会以为方案坏了。
    let switch_rows = set
        .rows
        .iter()
        .filter(|r| matches!(cls_of(r), "switch" | "chassis"))
        .count();
    if switch_rows > 1 {
        let unknown: Vec<&PlanRow> = set
            .rows
            .iter()
            .filter(|r| matches!(cls_of(r), "switch" | "chassis"))
            .filter(|r| effective_layer(&r.label, r.layer.as_deref()).is_none())
            .collect();
        // 「建了连」= 这行有上游（作为 `to`）或有下游（作为 `from`）。
        // 只查 `from` 会把最后一层接入交换机全判成「没建连」——它本来就该没有下游。
        let is_wired = |r: &PlanRow| links.iter().any(|l| l.to == r.label || l.from == r.label);
        let wired: Vec<&PlanRow> = unknown.iter().copied().filter(|r| is_wired(r)).collect();
        let orphan: Vec<&str> = unknown
            .iter()
            .filter(|r| !is_wired(r))
            .map(|r| r.label.as_str())
            .collect();
        // 建了边的：把「这是假设」讲出来，别让客户按假缺口去改一张对的单（review 275 必修③）。
        if !wired.is_empty() {
            // round 528（D-665）：原来这句一律写「已按各自直连网关算（共 N 条上联）」，N 取的是
            // 全单从网关/路由器出发的边数——和上表实际的父子关系是两回事。案例1 里这两层
            // 明明接在「8口接入层交换机」下面，屏幕上一句说「直连网关」、一张表说「挂在交换机下」，
            // 客户只能二选一信。改成**按实际建出来的边说**：接在谁下面就写谁，顶层就写顶层。
            let parents_of = |label: &str| -> Vec<String> {
                links
                    .iter()
                    .filter(|l| l.to == label)
                    .map(|l| l.from.clone())
                    .collect()
            };
            let desc: Vec<String> = wired
                .iter()
                .map(|r| {
                    let p = parents_of(r.label.as_str());
                    if p.is_empty() {
                        format!("{}（顶层：没接在谁下面）", r.label)
                    } else {
                        format!("{}（接在「{}」下）", r.label, p.join("」「"))
                    }
                })
                .collect();
            out.push(format!(
                "【连接】这几层没写层位：{}——上表里的父子关系是按现有顺序排的，**不是客户声明的分层**；若现场是另一种接法，把层名写成接入 / 汇聚 / 核心后重出方案",
                desc.join("、")
            ));
            // round 537：多台核心并列时，「最上面那台」不是唯一的——上表只能挑一台，客户却
            // 看不出挑的是哪台、也看不出还有另一台。并行成两张网（办公网 / 智能网）时，
            // 把没写层位的层挂错网，端口账和链路都跟着错。这里把并列的那几台点名。
            let mut switch_rows_all: Vec<(&str, i32)> = set
                .rows
                .iter()
                .filter(|r| matches!(cls_of(r), "switch" | "chassis"))
                .map(|r| {
                    (
                        r.label.as_str(),
                        effective_layer(&r.label, r.layer.as_deref())
                            .map(|l| layer_rank(l) as i32)
                            .unwrap_or(0),
                    )
                })
                .collect();
            let top_rank = switch_rows_all.iter().map(|x| x.1).max().unwrap_or(0);
            let tops: Vec<&str> = switch_rows_all
                .drain(..)
                .filter(|x| x.1 == top_rank && top_rank > 0)
                .map(|x| x.0)
                .collect();
            if tops.len() > 1 {
                // round 547（T28 P2-541-2）：这句原来取 `tops[0]`（行序第一台），而父边取
                // `top_idx`（下联口最多→标签字典序）——537 的用例里两条判据恰好重合，没抓到。
                // 现在直接读上表那条真实边：挂的是谁就写谁，读不到才退回 `tops[0]`。
                let real_parent = wired
                    .iter()
                    .flat_map(|r| parents_of(r.label.as_str()))
                    .find(|p| tops.iter().any(|t| *t == p.as_str()))
                    .unwrap_or_else(|| tops[0].to_string());
                out.push(format!(
                    "【连接】清单里有 {} 台并列在最上层：{}——没写层位的层只能挂在其中一台（上面表里挂的是「{}」）；若这几台其实分属两张网，给它们写上各自的分网名或层位后重出，端口账才准",
                    tops.len(),
                    tops.iter().map(|t| format!("「{}」", t)).collect::<Vec<_>>().join("、"),
                    real_parent
                ));
            }
        }
        if !orphan.is_empty() {
            out.push(format!(
                "【连接】层序不明，这几层没建连：{}——在需求里写清层位（接入 / 汇聚 / 核心）后重出方案",
                orphan.join("、")
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gw_edge(from: &str, key: &str, ports: f64, cap: f64) -> Link {
        Link {
            from: from.into(),
            to: "汇聚交换机".into(),
            ports,
            capacity: cap,
            port_kind: "电口",
            capacity_unknown: false,
            from_cls: "gateway".into(),
            from_key: key.into(),
            machines: 1,
            silent: false,
            name_typo: false,
        }
    }

    /// review 302 建议④：缺口要能结构化取出来，偏离清单才不用自己再算一遍。
    #[test]
    fn 网关口缺口_够用时不出缺口_不够时给出这台和上游台数() {
        // 4 个净下联口、要接 10 台 → 缺口 6
        let tight = vec![gw_edge("出口路由器", "gw#0", 10.0, 4.0)];
        let g = gateway_port_shortfalls(&tight, Some(9.0), 1);
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].1, 4.0);
        assert_eq!(g[0].2, 10.0);
        assert_eq!(g[0].3, None, "库里最宽 9 个也接不下 10 台，不能给出「换那台就够」");

        // 够用就不说
        let roomy = vec![gw_edge("出口路由器", "gw#0", 5.0, 9.0)];
        assert!(gateway_port_shortfalls(&roomy, Some(9.0), 1).is_empty());

        // 库里有更宽且够用的 → 出路是「换那台」
        let tight2 = vec![gw_edge("出口路由器", "gw#0", 6.0, 4.0)];
        let g2 = gateway_port_shortfalls(&tight2, Some(9.0), 1);
        assert_eq!(g2.len(), 1);
        assert_eq!(g2[0].3, Some(9.0));
    }

    /// review 304 P2-1：网关净下联只算电口。库里 8 电 + 4 光的机器不能被说成「净下联 11 个」。
    #[test]
    fn 网关净下联只算电口_光口不当走道() {
        assert_eq!(gateway_net_downlink(8.0), 7.0);
        assert_eq!(gateway_net_downlink(1.0), 0.0);
        assert_eq!(gateway_net_downlink(0.0), 0.0);
    }

    /// review 304 P2-2（278/279 的裁定）：写了 ≥2 台网关的单，拓扑没定就不判口够不够。
    /// 主备接法第一台要独自扛全部上游，双出口分担时每台只扛一半——两种结论相反，不许替客户选。
    #[test]
    fn 双网关单_不判网关口够不够() {
        // 建边只用第一台网关，所以 links 里只有一条——判据必须来自**计划行数**。
        // 第一版按 links 里的不同 key 去数，双网关单照样报缺口（实测复现）。
        let links = vec![gw_edge("出口网关 A", "gw#0", 10.0, 4.0)];
        assert!(gateway_port_shortfalls(&links, Some(9.0), 2).is_empty());
        assert!(check_gateway_uplinks_with(&links, Some(9.0), 2).is_empty());
        // 单网关照旧要报
        assert_eq!(gateway_port_shortfalls(&links, Some(9.0), 1).len(), 1);
        assert_eq!(check_gateway_uplinks_with(&links, Some(9.0), 1).len(), 1);
    }

    /// 一行写 3 台就占 3 个口：台数不是行数（round 273 的口径，别改回去）。
    /// 一条边 `ports=3`、网关只有 1 个净下联口 → 缺口 2，而不是「1 行 ≤ 1 口」判成够。
    #[test]
    fn 网关口缺口_一行三台按三台占口() {
        let links = vec![gw_edge("出口路由器", "gw#0", 3.0, 1.0)];
        let g = gateway_port_shortfalls(&links, None, 1);
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].2, 3.0, "要接 3 台，不是 1 行");
        assert_eq!(g[0].1, 1.0);
    }
}
