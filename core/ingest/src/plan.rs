//! 配单编排：需求解析、候选装载、三档选型——**两个 bin 共用这一份**。
//!
//! 为什么单独成模块：装载/分流/选型曾经在两个 bin 里各写一份，改一处漏一处
//! （R-01 说的「一处实现」不只是 UI 的事）。现在两个 bin 共用这里的实现。
//!
//! 这里只做「编排」，判定/打分/排序仍分别由 `ictwb_match` / `ictwb_scoring` / `ictwb_tier`
//! 提供，本模块不重新实现其中任何一条规则。

use std::collections::{BTreeMap, BTreeSet};

use ictwb_delivery::Line;
use ictwb_match::{judge_all, Fact, Kind, Requirement};
use ictwb_scoring::{Config, Expectation, Input, Score, Supply};
use ictwb_tier::{compare, Pick, Tier};

/// 一个候选型号（成品）及其已落库的参数。
#[derive(Clone)]
pub struct Cand {
    pub sku: String,
    /// 报价单「产品系列」列原值（如 `SMB易光产品`）。族判据的第一路；`None` = 报价单没写。
    pub series: Option<String>,
    /// 设备品类；`None` = 判不出（不猜，D-415）
    pub cls: Option<String>,
    pub price: f64,
    pub cost: f64,
    pub grade: ictwb_schema::Grade,
    pub supply: Supply,
    pub facts: Vec<Fact>,
    /// 机框装配出来的整机：这里放「含哪些子件」的说明（D-501）。普通整机为 `None`。
    pub assembly: Option<String>,
    /// 板卡超配的槽位（槽位 / 需求 / 板卡合计）。D-524：和「端口规格超配」一样要进偏离清单，
    /// 否则同一份输出里「超配」有两套登记方式——一边是正规偏离、一边只有一句提示。
    pub over: Vec<(String, f64, f64)>,
    /// 这台整机是「机箱 + 板卡 + 电源」装配出来的，且**没有配独立主控**（D-525）。
    /// 免主控是设计允许的（官网参数无主控槽），但必须进偏离清单让客户看见——
    /// 业务板兼管理时，业务板坏了整机就失管，这不是一句装配说明能带过的。
    pub no_engine: bool,
    /// D-572：官网「配某台网关可到 N 台」里的那台网关型号（从 `onu_access_max_with_gateway`
    /// 的原始文本里抽，如 `500（配套GW-X使用）`）。没这句 = `None`。
    /// **它不代表已锁定**——只有本单确实按配套容量放行时，才会在 `gateway_lock` 记下锁定。
    pub gateway_model: Option<String>,
    /// D-572：本单把这台 OLT 按「配配套网关」放行时，记下被锁定的网关型号。
    /// 这个字段就是「容量结论来自哪里」的凭据：有值 ⇒ 必须给该档锁这台网关，
    /// 且三档要么都锁、要么都不可交付（不许单档退回裸机容量）。
    pub gateway_lock: Option<String>,
}

/// 方案里的一层：要什么品类、要几台、有什么硬约束与期望项。
#[derive(Clone)]
pub struct LineSpec {
    pub label: String,
    pub class: Option<String>,
    pub qty: u32,
    pub hard: Vec<Requirement>,
    pub expect: Vec<Expectation>,
    /// 需求里点名要的型号（可空）。点名了就**只在这几个型号里选**，
    /// 除非替代表里标了自动替换——那样就把点名型号换成替代目标（D-440）。
    pub models: Vec<String>,
    /// D-538：整单要 PoE 供电时由执行层置真——这层若选中「会 PoE 但没写总功率」的机型，
    /// 整网供电账就算不出来（POWER_UNKNOWN），所以直接在准入这里淘汰。
    /// 由 `mark_poe_budget_required` 统一设，不从需求 JSON 读。
    pub need_poe_budget: bool,
    /// 层位（D-569，用户 2026-12-10 拍板「加层位字段」）：接入 / 汇聚 / 核心。
    /// **可选**：不写就沿用 D-559 的老规矩（按名字猜，多层单名字里没「接入」就不许 ONU 顶）。
    /// 写了就按声明判——这是既允许 ONU 顶最后一层、又不让它顶到汇聚/核心的唯一干净办法，
    /// 因为「排在最后」不等于「是接入层」，客户完全可能倒着写层级。
    pub layer: Option<String>,
    /// round 308（review 306 P3②）：这行是**引擎自己补的**（网关 / 无线控制器），不是客户写的。
    /// 原来靠 label 前缀「按整网常规补的」来认，那是一句客户可见文案，改一个字就会把补出来的行
    /// 当成客户点名——屏幕反过来问「你在这些层点名了型号」。改成结构化标记，文案随便改。
    pub auto_added: bool,
}

/// 整单有任一「要 PoE」的层时，所有层都要求「会 PoE 的机型必须写得出总功率」。
/// 因为任何一台交换机都可能被算进供电池；缺预算的机型一旦被选中，
/// 整单就只剩 `POWER_UNKNOWN` 一条路（D-538 用户拍板：直接淘汰）。
/// D-575（用户 2026-12-11 拍板「补参并进硬门槛」）：需求给了终端数，出口网关的
/// 「推荐整机带终端数」就是硬门槛——官方口径的带机量不够，直接淘汰，不靠排序兜。
///
/// 终端数优先取 `context.terminals`（客户口径，单位：台终端）；没给且需求里有 AP 时，
/// 按 D-349 口径 `AP 台数 × 30 × 0.9` 向上取整推算（留 10% 容差），并写进提示——
/// 不能再按「没给就不约束」放行：126 间客房 / 126 台 AP 的整网会被挑成带机 200 的网关（D-857）。
/// 只约束出口层（`gateway` / `router`）：带机量是出口的指标，交换机不按它判。
/// D-823 / D-873（2026-12-20 用户纠偏）：外网宽带录入 → 落需求上下文，供出口网关选型使用。
///
/// 口径：按**每条外网入口的速率**选端口，不把多条宽带合计起来抬高速率档：
/// 2 条 1000Mbps 只需要 2 个千兆电口，单条 2000Mbps 才需要 1 个 2.5G 电口。
/// 输入是逐条速率（Mbps 字符串）：普通宽带未填按默认 1000Mbps 计，专线未填跳过并出声；
/// 这里保留「合计带宽」`ctx.wan_bandwidth_mbps`（给补网关判有外网宽带用），并把逐条速率
/// 写入 `ctx.wan_line_rates_mbps`（逗号分隔），真正的逐条门槛在 `apply_wan_bandwidth`。
pub fn set_wan_bandwidth(
    demand: &mut Demand,
    broadband_rates: &[String],
    leased_rates: &[String],
) -> Vec<String> {
    let mut notices = Vec::new();
    let mut total = 0.0_f64;
    let mut counted = 0u32;
    let mut rates: Vec<f64> = Vec::new();
    for (i, raw) in broadband_rates.iter().enumerate() {
        let t = raw.trim();
        let v = if t.is_empty() {
            // D-822 用户口径：普通宽带默认 1000Mbps。
            1000.0
        } else {
            match parse_wan_rate(t) {
                Some(v) => v,
                None => {
                    notices.push(format!(
                        "· 普通宽带第 {} 条速率「{}」不是有效数字，未计入外网总带宽",
                        i + 1,
                        t
                    ));
                    continue;
                }
            }
        };
        total += v;
        counted += 1;
        rates.push(v);
    }
    for (i, raw) in leased_rates.iter().enumerate() {
        let t = raw.trim();
        if t.is_empty() {
            notices.push(format!(
                "· 专线第 {} 条未填速率，未计入外网总带宽",
                i + 1
            ));
            continue;
        }
        match parse_wan_rate(t) {
            Some(v) => {
                total += v;
                counted += 1;
                rates.push(v);
            }
            None => notices.push(format!(
                "· 专线第 {} 条速率「{}」不是有效数字，未计入外网总带宽",
                i + 1,
                t
            )),
        }
    }
    if counted == 0 {
        if !broadband_rates.is_empty() || !leased_rates.is_empty() {
            notices.push("· 外网宽带没有可用速率，未参与出口网关选型".into());
        }
        return notices;
    }
    demand
        .ctx
        .insert("wan_bandwidth_mbps".into(), num2(total));
    demand.ctx.insert(
        "wan_line_rates_mbps".into(),
        rates.iter().map(|v| num2(*v)).collect::<Vec<_>>().join(","),
    );
    notices
}

fn parse_wan_rate(raw: &str) -> Option<f64> {
    let v = raw.trim().parse::<f64>().ok()?;
    (v.is_finite() && v > 0.0).then_some(v)
}

fn format_wan_mbps(v: f64) -> String {
    let s = num2(v);
    if s.contains('.') {
        s
    } else {
        format!("{}", s)
    }
}

/// D-823 / D-873：按外网宽带的**逐条速率**给出口网关（含自动补的）加端口硬门槛。
///
/// 用户 2026-12-20 明确纠偏：多条 1000Mbps 相加成 2000Mbps 不等于需要 2.5G 口；
/// 每一条宽带各占一个对应速率的端口，按单口速率分档、按条数计数：
/// - 每路 ≤1000Mbps：占 1 个千兆电口（`copper_ports`）；
/// - 单路 1000–2500Mbps：该路要有 1 个 2.5G 电口（`copper_2_5g_ports`），同时计入电口总数；
/// - 单路 2500–10000Mbps：该路要有 1 个万兆光口（`fiber_10g_ports`）；
/// - 单路 >10000Mbps：该路要有 1 个 40G 光口（`fiber_40g_ports`）。
///
/// 门槛只落在官网直读、已验 E1 的端口槽上（R-11/R-13），端口数按条数累加。
pub fn apply_wan_bandwidth(demand: &mut Demand) -> Option<String> {
    let rates: Vec<f64> = match demand.ctx.get("wan_line_rates_mbps") {
        Some(raw) => raw
            .split(',')
            .filter_map(parse_wan_rate)
            .collect(),
        None => {
            // 兼容只带合计值的旧需求 JSON：无从拆条，按单条处理。
            let raw = demand.ctx.get("wan_bandwidth_mbps")?.trim();
            vec![parse_wan_rate(raw)?]
        }
    };
    if rates.is_empty() {
        return None;
    }
    let count = rates.len();
    let line_desc = rates
        .iter()
        .map(|v| format_wan_mbps(*v))
        .collect::<Vec<_>>()
        .join(" / ");
    let gateways: Vec<usize> = demand
        .lines
        .iter()
        .enumerate()
        .filter(|(_, l)| matches!(l.class.as_deref(), Some("gateway") | Some("router")))
        .map(|(i, _)| i)
        .collect();
    if gateways.is_empty() {
        return Some(format!(
            "· 已录入外网宽带 {} 条（逐条 {} Mbps），但本方案没有出口网关层，未用于网关选型",
            count, line_desc
        ));
    }
    // 每条宽带各自占一个对应速率的端口，不跨条把速率相加。
    let copper_lines = rates.iter().filter(|r| **r <= 2_500.0).count();
    let g25_lines = rates
        .iter()
        .filter(|r| **r > 1_000.0 && **r <= 2_500.0)
        .count();
    let f10_lines = rates
        .iter()
        .filter(|r| **r > 2_500.0 && **r <= 10_000.0)
        .count();
    let f40_lines = rates.iter().filter(|r| **r > 10_000.0).count();

    let mut needs: Vec<(&str, f64)> = Vec::new();
    if copper_lines > 0 {
        needs.push(("copper_ports", copper_lines as f64));
    }
    if g25_lines > 0 {
        needs.push(("copper_2_5g_ports", g25_lines as f64));
    }
    if f10_lines > 0 {
        needs.push(("fiber_10g_ports", f10_lines as f64));
    }
    if f40_lines > 0 {
        needs.push(("fiber_40g_ports", f40_lines as f64));
    }

    let mut desc: Vec<String> = Vec::new();
    if copper_lines > 0 {
        if g25_lines == 0 {
            desc.push(format!("至少 {copper_lines} 个千兆电口"));
        } else if g25_lines == copper_lines {
            desc.push(format!("至少 {g25_lines} 个 2.5G 电口"));
        } else {
            desc.push(format!(
                "至少 {copper_lines} 个电口（其中 {g25_lines} 个 2.5G 电口）"
            ));
        }
    }
    if f10_lines > 0 {
        desc.push(format!("至少 {f10_lines} 个万兆光口（10G）"));
    }
    if f40_lines > 0 {
        desc.push(format!("至少 {f40_lines} 个 40G 光口"));
    }
    let need_text = desc.join("、");

    let mut hit = 0usize;
    for i in gateways {
        let l = &mut demand.lines[i];
        let mut changed = false;
        for (slot, need) in &needs {
            if let Some(req) = l.hard.iter_mut().find(|r| r.slot == *slot) {
                if let Kind::AtLeast(v) = &mut req.kind {
                    if *v + 1e-9 < *need {
                        *v = *need;
                        changed = true;
                    }
                }
            } else {
                l.hard.push(Requirement {
                    slot: (*slot).into(),
                    kind: Kind::AtLeast(*need),
                });
                changed = true;
            }
        }
        if changed {
            hit += 1;
        }
    }
    if hit == 0 {
        return Some(format!(
            "· 外网宽带共 {} 条（逐条 {} Mbps）→ 出口网关要求：{}（按每条速率分别选端口，不按合计带宽升级；已有满足要求的门槛，未重复添加）",
            count, line_desc, need_text
        ));
    }
    Some(format!(
        "· 外网宽带共 {} 条（逐条 {} Mbps）→ 出口网关硬门槛：{}（按每条速率分别选端口，不按合计带宽升级；官网已验参数不满足的型号直接淘汰）",
        count, line_desc, need_text
    ))
}

/// D-858：判这一行是不是面板 AP。显式写「面板 AP」按标签认；
/// 需求接入按房间数推导的 AP 行带 `form` 上下界 = 1（面板=1，见 refine.rs / nlq.rs），也按面板认。
fn is_panel_ap_line(l: &LineSpec) -> bool {
    if l.class.as_deref() != Some("ap") {
        return false;
    }
    if l.label.contains("面板") {
        return true;
    }
    let at_least_one = l
        .hard
        .iter()
        .any(|r| r.slot == "form" && matches!(r.kind, Kind::AtLeast(v) if (v - 1.0).abs() < 1e-9));
    let at_most_one = l
        .hard
        .iter()
        .any(|r| r.slot == "form" && matches!(r.kind, Kind::AtMost(v) if (v - 1.0).abs() < 1e-9));
    at_least_one && at_most_one
}

/// D-859：独立 AC 的按档位阈值（用户 2026-12-20 口径）。
/// 经济档 ≥200 台 AP、均衡档 ≥150 台、性能档 ≥100 台才配独立 AC；
/// 未达阈值的档位由出口网关内置 AC 管理，网关候选必须满足路由模式可管理 AP 数。
pub fn independent_ac_threshold(tier: Tier) -> u32 {
    match tier {
        Tier::Economy => 200,
        Tier::Balanced => 150,
        Tier::Performance => 100,
    }
}

/// D-859：判这台网关内置 AC 是否管得下当前面板 / 普通 AP 数量。
/// - EG 等有「路由模式最大可管理 AP 数」(`ac_route_aps`)：总 AP 数 ≤ 该值；
/// - NBR 官网只有「最大可管理 AP 数量」复合口径（`ac_wall_aps` / `ac_normal_aps`）：
///   仅墙面 AP ≤ wall；仅普通 AP ≤ normal；混管按官网「墙面AP数*0.5 + 普通AP数 ≤ normal」。
/// 一个可管理 AP 数都没登记（或缺能力）→ 视为不满足，不拿未知当能管。
fn gateway_ap_manage_ok(c: &Cand, panel_aps: u32, normal_aps: u32) -> bool {
    if panel_aps == 0 && normal_aps == 0 {
        return true;
    }
    let Some(route) = c.supply.get("ac_route_aps").copied().filter(|v| v.is_finite()) else {
        let (Some(wall_max), Some(normal_max)) = (
            c.supply.get("ac_wall_aps").copied().filter(|v| v.is_finite()),
            c.supply.get("ac_normal_aps").copied().filter(|v| v.is_finite()),
        ) else {
            return false;
        };
        if panel_aps > 0 && normal_aps == 0 {
            return f64::from(panel_aps) <= wall_max + 1e-9;
        }
        if normal_aps > 0 && panel_aps == 0 {
            return f64::from(normal_aps) <= normal_max + 1e-9;
        }
        return f64::from(panel_aps) * 0.5 + f64::from(normal_aps) <= normal_max + 1e-9
            && f64::from(panel_aps) <= wall_max + 1e-9;
    };
    f64::from(panel_aps + normal_aps) <= route + 1e-9
}

pub fn apply_terminal_capacity(demand: &mut Demand, cands: Option<&[Cand]>) -> Option<String> {
    let explicit = demand
        .ctx
        .get("terminals")
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|n| *n > 0.0);
    // D-349 / D-857 / D-858：没填终端数时按 AP 形态分开估：
    //  - 吸顶 / 室外等非面板 AP：AP 台数 × 30 × 0.9（留 10% 容差，D-349）；
    //  - 面板 AP：按档位每台 2 / 3～4 / 5～8 个终端估算，硬门槛先按经济档 2 台/AP 卡，
    //    均衡 / 性能在选型期按各自区间挑带机量接近的网关（见 plan_all_tiers_full）。
    let (panel_units, ceiling_units) = demand.lines.iter().fold((0.0_f64, 0.0_f64), |(p, c), l| {
        if l.class.as_deref() == Some("ap") {
            if is_panel_ap_line(l) {
                (p + f64::from(l.qty), c)
            } else {
                (p, c + f64::from(l.qty))
            }
        } else {
            (p, c)
        }
    });
    let ap_units = panel_units + ceiling_units;
    let ceiling_need = if ceiling_units > 0.0 {
        (ceiling_units * 30.0 * 0.9).ceil()
    } else {
        0.0
    };
    let panel_floor = if panel_units > 0.0 { (panel_units * 2.0).ceil() } else { 0.0 };
    let (n, derived_units) = match explicit {
        Some(n) => (n, 0.0),
        None if ap_units > 0.0 => (ceiling_need + panel_floor, ap_units),
        None => return None,
    };
    let has_panel_ctx = explicit.is_none() && panel_units > 0.0;
    if has_panel_ctx {
        demand.ctx.insert("panel_ap_units".into(), format!("{panel_units:.0}"));
        demand.ctx.insert("panel_gateway_base".into(), format!("{ceiling_need:.0}"));
    } else {
        demand.ctx.remove("panel_ap_units");
        demand.ctx.remove("panel_gateway_base");
    }
    let mut hit = 0;
    let mut scale_notes = Vec::new();
    for l in demand.lines.iter_mut() {
        if !matches!(l.class.as_deref(), Some("gateway") | Some("router")) {
            continue;
        }
        if l.hard.iter().any(|r| r.slot == "client_capacity") {
            continue;
        }
        let mut need = n;
        // D-857：自动补的网关单台带机量都不够时，不拿低带机量机型硬顶，按单台最高带机量
        // 自动加台数（只动引擎自动补的那一行，客户自己写的网关台数不替客户改）。
        if l.auto_added && l.qty == 1 && l.models.is_empty() {
            if let Some(cs) = cands {
                let max_cap = cs
                    .iter()
                    .filter(|c| matches!(c.cls.as_deref(), Some("gateway") | Some("router")))
                    .filter_map(|c| c.supply.get("client_capacity").copied())
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .fold(0.0_f64, f64::max);
                if max_cap > 0.0 && n > max_cap {
                    let qty = (n / max_cap).ceil() as u32;
                    let per = (n / f64::from(qty)).ceil();
                    l.qty = qty;
                    need = per;
                    scale_notes.push(format!(
                        "· 出口网关单机最高带机量 {max_cap:.0} 台，{n:.0} 台终端按 {qty} 台网关分摊（每台按 ≥{per:.0} 台终端卡）"
                    ));
                }
            }
        }
        l.hard.push(Requirement { slot: "client_capacity".into(), kind: Kind::AtLeast(need) });
        hit += 1;
    }
    if hit == 0 {
        return None;
    }
    let extra = if scale_notes.is_empty() { String::new() } else { format!("\n  {}", scale_notes.join("\n  ")) };
    if derived_units == 0.0 {
        return Some(format!(
            "· 需求写了 {n} 台终端，出口网关按「推荐整机带终端数 ≥ {n}」做硬门槛（官网参数，缺这号参数的型号按证据不足处理，不按默认值放行）；这一层若因此整层选不出，先看下面「这层最高登记值」那句：登记值本来就不够，补参补不出来，要改需求或加第二台；是缺参数才补参。别拿默认值硬放{}",
            extra
        ));
    }
    if panel_units > 0.0 && ceiling_units == 0.0 {
        return Some(format!(
            "· 未填终端规模：识别到 {panel_units:.0} 台面板 AP，不套用吸顶 AP 的 30 台/AP 估算；按面板 AP 分档估算网关带机量：经济档 2 台终端/AP（≥{panel_floor:.0} 台）、均衡档 3～4 台/AP、性能档 5～8 台/AP；出口网关先按经济档做硬门槛，再按档位选带机量接近区间的机型{}",
            extra
        ));
    }
    if panel_units > 0.0 {
        return Some(format!(
            "· 未填终端规模：{panel_units:.0} 台面板 AP 按分档估算（经济 2 台终端/AP，均衡 3～4，性能 5～8），另有 {ceiling_units:.0} 台吸顶/其他 AP 按 D-349（×30×0.9）估 {ceiling_need:.0} 台；出口网关先按经济档合计 ≥{n:.0} 台做硬门槛，均衡 / 性能再按面板 AP 区间选带机量接近的机型{}",
            extra
        ));
    }
    Some(format!(
        "· 未填终端规模：按 {:.0} 台 AP × 30 × 0.9 估 {:.0} 台终端（D-349，留 10% 容差），出口网关按「推荐整机带终端数 ≥ {:.0}」做硬门槛（官网参数，缺这号参数的型号按证据不足处理）；这一层若因此整层选不出，直说是库内带机量不够，要增加网关 / 改需求，不拿低带机量机型顶{}",
        derived_units, n, n, extra
    ))
}
pub fn mark_poe_budget_required(demand: &mut Demand) {
    let any_poe = demand
        .lines
        .iter()
        .any(|l| l.hard.iter().any(|r| r.slot == "poe"));
    if !any_poe {
        return;
    }
    // round 322（三园区自查 `t322_ap250`）：原来只要有一行要 PoE，**所有行**都置真，
    // 而 D-538 的准入会据此把「会 PoE 但没写总功率」的机型整台淘汰——于是核心 / 汇聚
    // 这两层也被按「必须带 PoE」筛。250 台 AP 的单里核心只剩 1 台可选（那台恰好带 PoE），
    // 接着 24 个万兆口没了，上联通道判「上层光口 0」，整单被拦成不可交付。
    // AP / 摄像头只挂在**最靠近终端的那层交换**上：只有它需要 PoE 预算参数。
    for i in poe_layer_rows(demand) {
        // 客户点名了型号的行不置真：点名是「就按这台买」，它带不带 PoE 是客户的选择，
        // 不该被「这层必须带 PoE」整行淘汰（round 337 实测 `t337_pin_nonpoe`：
        // 一行点名非 PoE 机型、另一行正常，整单被判 NotSelfConsistent，等于点名一写就死）。
        if !demand.lines[i].models.is_empty() {
            continue;
        }
        demand.lines[i].need_poe_budget = true;
    }
}

/// 「PoE 预算该摊在哪几行」的唯一实现。标记（`mark_poe_budget_required`）与选型期
/// （`poe_layer_rows` 的调用点）必须共用这一份，否则两处口径会分叉。
///
/// round 337（收 review ROUND 335–336 必修 1）：336 当时把这段逻辑抄了一份到选型期，
/// 今天两处等价，但已经出现细微差别（标记函数在「整单没人要 PoE」时提前返回，选型期不判），
/// 抄第二份就是下一次分叉的入口，所以抽成共用函数。
///
/// 口径（322 / 333 定，勿改）：
/// - 判得出层位 → 只摊「最靠终端那一层」的**所有**行（多个接入行都摊）；
/// - 判不出层位（全 rank 0）→ 只摊「最后一个交换行」（客户习惯从高到低写）。
pub fn poe_layer_rows(demand: &Demand) -> Vec<usize> {
    let sw: Vec<(usize, Option<u8>)> = demand
        .lines
        .iter()
        .enumerate()
        .filter(|(_, l)| matches!(l.class.as_deref(), Some("switch") | Some("chassis")))
        .map(|(i, l)| {
            (
                i,
                effective_layer(&l.label, l.layer.as_deref()).map(layer_rank),
            )
        })
        .collect();
    let lowest = sw.iter().filter_map(|(_, r)| *r).min();
    match lowest {
        Some(low) => sw
            .iter()
            .filter(|(_, r)| *r == Some(low))
            .map(|(i, _)| *i)
            .collect(),
        None => sw.last().map(|(i, _)| vec![*i]).unwrap_or_default(),
    }
}

/// 这台机型到底带不带 PoE（**看数值，不看有没有这个键**）。
///
/// round 339（收 338 P3-338-2）：库里「明确不带 PoE」的机型也会把 `poe` 写成 0，
/// 用 `contains_key` 判就会把它们当成带 PoE 的机器——淘汰判据（D-538）和「点名行取不到电」
/// 的提示都会因此哑掉。两处必须是同一把尺子，所以抽出来共用，别再各写一份。
pub fn has_poe_supply(c: &Cand) -> bool {
    c.supply.get("poe").copied().unwrap_or(0.0) > 0.0
        || c.supply.get("poe_budget_w").copied().unwrap_or(0.0) > 0.0
}

/// D-875：网关是否自带无线功能（官网直读 `wifi_standard` / `wifi_rate_mbps`）。
fn has_wifi_supply(c: &Cand) -> bool {
    c.supply.get("wifi_standard").copied().unwrap_or(0.0) > 0.0
        || c.supply.get("wifi_rate_mbps").copied().unwrap_or(0.0) > 0.0
}

/// D-875：这一单有没有明确要无线网关（硬 / 软期望含 wifi 槽，或文本点名无线路由 / 无线网关 / 带无线）。
/// 没写就不选带无线的网关，避免「只做有线 / SD-WAN 出口却配了无线路由器」。
fn line_requests_wireless_gateway(line: &LineSpec, title: &str) -> bool {
    line.hard
        .iter()
        .any(|r| r.slot.starts_with("wifi_") || r.slot == "mesh_managed_devices")
        || line
            .expect
            .iter()
            .any(|e| e.slot.starts_with("wifi_") || e.slot == "mesh_managed_devices")
        || {
            let c = format!(
                "{} {} {}",
                line.label,
                title,
                line.models.join(" ")
            )
            .to_lowercase();
            [
                "无线路由",
                "无线网关",
                "带无线",
                "内置无线",
                "wi-fi 路由",
                "wifi 路由",
                "wifi路由",
            ]
            .iter()
            .any(|k| c.contains(k))
        }
}

/// 「点名行取不到电」那一句（round 339，收 338 P3-338-1）。
///
/// 点名机型若被替代表**自动换过**，只报换后的型号等于替客户改口——那个名字他从来没写过。
/// 换过就必须同时写出「点的是 A、给的是 B」，让人看得见改口是引擎做的。
pub fn pinned_no_poe_note(label: &str, named: &[String], sku: &str, replaced: bool) -> String {
    let is_named = named.iter().any(|m| m.eq_ignore_ascii_case(sku));
    if is_named {
        format!("「{}」点名了 {}，它不带 PoE", label, sku)
    } else if replaced {
        let list: Vec<&str> = named.iter().map(|m| m.as_str()).collect();
        format!(
            "「{}」点名了 {}（已按替代表换成 {}），它不带 PoE",
            label,
            list.join("、"),
            sku
        )
    } else {
        // round 341（收 review 339 P3-339-1）：换型不一定走替代表——点名自己满足不了硬约束时，
        // 引擎会按规则选别的机型，输出里连一条 `[替代]` 都没有。这时再把账算在替代表头上，
        // 就是把一次「规则换型」说成「官方替代」，客户按这句话去查替代表会查不到。
        let list: Vec<&str> = named.iter().map(|m| m.as_str()).collect();
        format!(
            "「{}」点名了 {}，实际配的是 {}，它不带 PoE",
            label,
            list.join("、"),
            sku
        )
    }
}

/// 一条替代关系（`substitution_graph` 的一行）。
#[derive(Clone, Debug)]
pub struct Sub {
    pub from: String,
    pub to: String,
    pub relation: String,
    /// `auto` = 直接换；`ask` = 只提示、不自动换
    pub scope: String,
    pub note: Option<String>,
}

/// 读全表，按 `from_model` 归组。表中行数很少（几十条），一次读完比每层查一次省事。
pub fn load_substitutions(db: &ictwb_db::Db) -> BTreeMap<String, Vec<Sub>> {
    let conn = db.connection();
    let mut stmt = conn
        .prepare("SELECT from_model, to_model, relation, scope, note FROM substitution_graph")
        .expect("读 substitution_graph");
    let rows: Vec<Sub> = stmt
        .query_map([], |r| {
            Ok(Sub {
                from: r.get(0)?,
                to: r.get(1)?,
                relation: r.get(2)?,
                scope: r.get(3)?,
                note: r.get(4)?,
            })
        })
        .expect("query")
        .filter_map(Result::ok)
        .collect();
    let mut out: BTreeMap<String, Vec<Sub>> = BTreeMap::new();
    for s in rows {
        out.entry(s.from.to_ascii_uppercase()).or_default().push(s);
    }
    out
}

/// 一层该按哪个族取货（D-549）。
///
/// 用户口径：「路由器 → OLT → 分光器 → ONU（含光 AP），除路由器外全部是易光产品」，
/// 并且「全光单默认全部用易光，以太网设备只作备选」。所以：
/// - 出口路由器 / 网关这一级 = `EthernetOnly`：它本来就是普通以太网设备，
///   不许被易光的 PON 整机顶替（那是 OLT 的位置，不是路由器的位置）；
/// - 其余层 = `OpticalFirst`：易光有能满足的就一定用易光，**便宜不算换以太网的理由**。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FamilyPolicy {
    /// 易光优先：易光候选非空时，非易光候选不参与选型
    OpticalFirst,
    /// 只认以太网：易光候选不参与选型
    EthernetOnly,
}

/// 层 → 族策略。判据是需求里写的层类别，不是层名文字（层名是客户自己起的，随时会变）。
pub fn line_family_policy(line: &LineSpec) -> FamilyPolicy {
    match line.class.as_deref() {
        // 出口与管理设备都不是光族：无线控制器（ac）配在全光单里也是普通以太网设备，
        // 按 `OpticalFirst` 会被逼着去找「易光 AC」（库里没有），进而打出
        // 「这一层易光没有能满足硬约束的机型」这种误导话。
        Some("gateway") | Some("router") | Some("ac") => FamilyPolicy::EthernetOnly,
        _ => FamilyPolicy::OpticalFirst,
    }
}

/// D-557/D-569：把「这层不许 ONU 顶」的候选剔掉，返回每层是否真被剔过（供提示去重），
/// 原因写进 `notices`。两个入口（简化版 / 生产版）共用，避免只有一条路带闸。
fn apply_onu_layer_gate(
    demand: &Demand,
    triages: &mut [Triage],
    notices: &mut Vec<String>,
) -> Vec<bool> {
    let mut blocked = vec![false; demand.lines.len()];
    for (i, line) in demand.lines.iter().enumerate() {
        if onu_may_fill_switch(line, i, &demand.lines) {
            continue;
        }
        let is_onu = |c: &Cand| c.is_optical() && c.cls.as_deref() == Some("onu");
        let before = triages[i].ok.len() + triages[i].unsure.len();
        triages[i].ok.retain(|c| !is_onu(c));
        triages[i].unsure.retain(|(c, _)| !is_onu(c));
        let after = triages[i].ok.len() + triages[i].unsure.len();
        if after < before {
            blocked[i] = true;
            let why = onu_fill_block_reason(line, i, &demand.lines)
                .unwrap_or("本层不适合用 ONU 顶");
            notices.push(format!(
                "【族】{}：{}——已剔除 {} 个候选，改按以太网交换机配",
                line.label,
                why,
                before - after
            ));
        }
    }
    blocked
}

/// 全光单里的族偏好落地（D-549）：就地对每层的可进三档候选做族筛选。
///
/// 只在 `demand.optical_ok && !demand.legacy_ethernet` 时调用；
/// 返回的说明直接进结果页——**用了非易光设备必须说出来是哪一层、为什么**。
/// `onu_blocked[i]`：第 i 层是否**因为层位/拓扑被闸口剔掉过 ONU 候选**。
/// 只有这一种情况才说「本层不该用 ONU」；库里本来就没易光货的，照旧说「没易光货」。
pub fn apply_optical_preference(
    triages: &mut [Triage],
    lines: &[LineSpec],
    onu_blocked: &[bool],
) -> Vec<String> {
    let mut notes = Vec::new();
    for (i, (t, line)) in triages.iter_mut().zip(lines.iter()).enumerate() {
        match line_family_policy(line) {
            FamilyPolicy::EthernetOnly => {
                let had = t.ok.len();
                let kept: Vec<Cand> = t.ok.iter().filter(|c| !c.is_optical()).cloned().collect();
                if kept.is_empty() {
                    if had > 0 {
                        notes.push(format!(
                            "【族】{}：这一级本该是普通以太网设备，但库里只有易光整机能满足端口要求——\
                             已临时顶上，需人工确认（易光整机放在这个位置等于让 OLT 干路由器的活）",
                            line.label
                        ));
                    }
                } else {
                    t.ok = kept;
                }
            }
            FamilyPolicy::OpticalFirst => {
                if t.ok.iter().any(|c| c.is_optical()) {
                    t.ok.retain(|c| c.is_optical());
                } else if !t.ok.is_empty() {
                    // D-569（round 210 审查）：ONU 是被层位闸剔掉的，不是库里没易光货。
                    // 原来这里统一说「易光没有能满足硬约束的机型」，客户会以为该补货，
                    // 实际上是「这一层按拓扑就不该用 ONU」——两句话必须分开说。
                    // 被层位闸剔过 ONU 的层：上面已经有一条点明原因的通知，这里不再重复，
                    // 更不能说成「易光没有能满足硬约束的机型」（库里明明有 ONU，是拓扑不许用）。
                    if !onu_blocked.get(i).copied().unwrap_or(false) {
                        notes.push(format!(
                            "【族】{}：这一层易光没有能满足硬约束的机型，改用非易光设备（备选）；\
                             若客户本来就要求全光，这里需要补易光型号或降需求",
                            line.label
                        ));
                    }
                }
            }
        }
    }
    notes
}

/// 按「需求点名的型号 + 替代表」筛本层候选。
///
/// 返回 `(候选, 说明)`。说明只在这一层真的发生了替换/落空时才有值，用来在结果里
/// 把「你点的是 A，给你的是 B」写清楚——不能悄悄换掉还不吭声。
pub fn layer_pool<'a>(
    line: &LineSpec,
    cands: &'a [Cand],
    subs: &BTreeMap<String, Vec<Sub>>,
) -> (Vec<Cand>, Option<String>) {
    if line.models.is_empty() {
        return (cands.to_vec(), None);
    }
    let mut want: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut misses = 0usize;
    for m in &line.models {
        match subs.get(&m.to_ascii_uppercase()).and_then(|v| {
            v.iter().find(|s| s.scope == "auto").or_else(|| v.first())
        }) {
            Some(s) if s.scope == "auto" => {
                want.push(s.to.clone());
                notes.push(format!(
                    "{} 按替代表换为 {}{}",
                    m,
                    s.to,
                    s.note.as_deref().map(|n| format!("（{n}）")).unwrap_or_default()
                ));
            }
            Some(s) => {
                // 只是「可替代」，不能替用户拍板：原样保留点名型号，另附提示
                want.push(m.clone());
                notes.push(format!(
                    "{} 另有可替代型号 {}，差异：{}（未自动替换）",
                    m,
                    s.to,
                    s.note.as_deref().unwrap_or("未注明")
                ));
            }
            None => want.push(m.clone()),
        }
    }
    let pool: Vec<Cand> = cands
        .iter()
        .filter(|c| want.iter().any(|w| w.eq_ignore_ascii_case(&c.sku)))
        .cloned()
        .collect();
    // 「不在产品库」只能按**库里有没有**判，不能按「替代表里有没有记录」判——
    // 第一版用替代表当判据，结果库里明明有的型号也被说成不存在（实测踩到）。
    for w in &want {
        if cands.iter().any(|c| c.sku.eq_ignore_ascii_case(w)) {
            continue;
        }
        misses += 1;
        // 未命中的要**点名说出来**：一真一假两个型号时，假的那个原来一声不吭消失。
        match nearest_model(w, cands) {
            // 只差空格/连字符/大小写：其实就是同一台，说清楚比说「笔误」准确
            Some((near, true)) => notes.push(format!(
                "{} 与库里 {} 只差空格/连字符/大小写，按 {} 算；这类格式差异建议在需求里改掉",
                w, near, near
            )),
            Some((near, false)) => notes.push(format!(
                "{} 不在产品库，疑似是 {} 的笔误——没有自动换型，本层改按参数找等价机",
                w, near
            )),
            None => notes.push(format!("{} 不在产品库", w)),
        }
    }

    // 点名的型号**一个都不在产品库**（常见于客户发来别家的型号清单，要我们换成本库的等价机），
    // 且这一层同时写了参数要求——那就按参数找等价机，别把整层判死。
    //
    // 没参数要求时不能这么干：客户只丢一个型号名、别的什么都没说，按参数退化成「随便挑一台」，
    // 那是拿猜测冒充替代（D-110 要的是带差异说明的替代，不是无声换型）。
    if pool.is_empty() && misses > 0 && !line.hard.is_empty() {
        if !notes.iter().any(|n| n.contains("不在产品库")) {
            notes.push("点名型号均不在产品库，已按本层参数找等价机；逐项对照写在结果行里，下单前请核对".to_string());
        }
        return (cands.to_vec(), Some(notes.join("；")));
    }
    let note = if notes.is_empty() { None } else { Some(notes.join("；")) };
    (pool, note)
}

#[derive(Clone)]
pub struct Demand {
    pub title: String,
    pub lines: Vec<LineSpec>,
    /// 自然语言规则：`(rule_id, 原话)`。解析放在选型时做（需要知道库里有哪些型号），
    /// 解析失败的规则不参与择优，但要在结果里说出来。
    pub rules: Vec<(String, String)>,
    /// 规则条件用的上下文（如 `scene=residential`）。来自需求侧，不由引擎猜。
    pub ctx: BTreeMap<String, String>,
    /// 整网受电需求总功率（W）。不填就不做 PoE 预算校验——**不默认当作摄像头场景**。
    pub poe_load_w: Option<f64>,
    /// 本单是否要 PON/易光（全光）方案。**默认 false**——用户口径：以太网配单默认不兼容易光产品、
    /// 不使用易光产品（D-544）。只有需求里明写 `optical: true`（将来由解析层从「易光/PON/全光」等
    /// 关键词置真）才放易光整机进候选池。
    pub optical_ok: bool,
    /// 本单是否「利旧」：客户原网络已有以太网设备要沿用（D-549）。
    /// 默认 false —— 全光单默认全部用易光产品，以太网设备只作备选。
    /// 置真才允许以太网产品在易光有货的层里参与竞争。
    pub legacy_ethernet: bool,
    /// 这单要在 OLT 上**留几个上联口不用**（D-552，用户拍板「加一个上联留几个的输入」）。
    /// `None` = 没声明，按 2 算（双上联是最小冗余）。万兆 SFP+ 是上联位，
    /// 只有 `上联口数 − 预留 ≥ 接下挂台数` 才允许拿来接下挂，否则就是占上行。
    pub uplink_ports_reserved: Option<f64>,
}

fn parse_kind(item: &serde_json::Value, slot: &str) -> Result<Kind, String> {
    if let Some(n) = item.get("at_least").and_then(|x| x.as_f64()) {
        Ok(Kind::AtLeast(n))
    } else if let Some(n) = item.get("at_most").and_then(|x| x.as_f64()) {
        Ok(Kind::AtMost(n))
    } else if item.get("present").and_then(|x| x.as_bool()).unwrap_or(false) {
        Ok(Kind::Present)
    } else {
        Err(format!("hard 项 {slot} 没有可识别的比较方式"))
    }
}

fn parse_expect(items: &[serde_json::Value]) -> Result<Vec<Expectation>, String> {
    let mut out = Vec::new();
    for item in items {
        let slot = item.get("slot").and_then(|x| x.as_str()).ok_or("expect 项缺 slot")?;
        let demand = item
            .get("demand")
            .and_then(|x| x.as_f64())
            .or_else(|| {
                // 自然语言解析层对室外 AP 写的是字符串 `outdoor`，映射到形态编码 4；
                // 否则会被当成 0 而等于没有偏好。
                if slot == "form" && item.get("demand").and_then(|x| x.as_str()) == Some("outdoor") {
                    Some(4.0)
                } else {
                    None
                }
            })
            .unwrap_or(0.0);
        out.push(Expectation::new(slot, demand));
    }
    Ok(out)
}

/// 需求 JSON。两种写法都认：
/// - 单品类：顶层给 `class` / `hard` / `expect`，当作只有一层；
/// - 整网：给 `lines: [{class,label,qty,hard,expect}]`。
/// 需求里的层位字段（D-569，可选）。`layer` / `position` / `层位` 三种写法都认，
/// 解析层只负责存原样字符串，语义归一在 `layer_kind` 做（免得两处口径）。
fn layer_field(v: &serde_json::Value) -> Option<String> {
    // round 210 审查：真实需求里层位的写法五花八门，只认三个键会把声明静默吞掉，
    // 结论还会跟键名一起反转（level 改 layer 就从拦变放）。
    [
        "layer",
        "position",
        "层位",
        "层级",
        "层次",
        "level",
        "tier",
        "role",
        "layer_name",
    ]
        .iter()
        .find_map(|k| v.get(*k).and_then(|x| x.as_str()))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn parse_demand(text: &str) -> Result<Demand, String> {
    let v: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let title = v.get("title").and_then(|x| x.as_str()).unwrap_or("未命名需求").to_string();

    let mut lines = Vec::new();
    // round 509（P2-506-1 的下游尾巴）：`pending_spec` 行是「库里有、但客户没写端口数」的占位，
    // 解析层已经出声说「未定价」——这里**绝不能**把它当成正常层去选型，否则会挑一台 5 口小交换机顶上，
    // 把「没定价」变成「定错价」。跳过它，把标签收进 ctx 交给规划层统一出声。
    let mut pending: Vec<String> = Vec::new();
    let mut managed_lines: Vec<usize> = Vec::new();
    let mut industrial_lines: Vec<usize> = Vec::new();
    let mut layer2_keys: Vec<String> = Vec::new();
    let mut storage_drive_needed = false;
    let raw_lines = v.get("lines").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    // round 519：`"lines": []`（字段在、但一条都没有）是**明确结论**「没有能选型的行」，
    // 不能再拿 title 造一层——`2 台 25G 交换机；24 个电口` 就是这样被配出 42 元的 5 口小机，
    // 还打上了整句原文做层名。只有**没有 lines 字段**的旧格式 / 单件需求才走下面的兜底。
    let has_lines_key = v.get("lines").and_then(|x| x.as_array()).is_some();
    if raw_lines.is_empty() && !has_lines_key {
        let hard = parse_hard(&v)?;
        let expect = parse_expect(&v.get("expect").and_then(|x| x.as_array()).cloned().unwrap_or_default())?;
        lines.push(LineSpec {
           auto_added: false,
            label: title.clone(),
            class: v.get("class").and_then(|x| x.as_str()).map(String::from),
            qty: 1,
            hard,
            expect,
            models: models_for(&v),
            need_poe_budget: false,
            layer: layer_field(&v),
        });
    } else {
        for (i, item) in raw_lines.iter().enumerate() {
            let excluded = item.get("pending_spec").and_then(|x| x.as_bool()).unwrap_or(false)
                || item.get("pricing").and_then(|x| x.as_str()) == Some("excluded");
            if excluded {
                let label = item
                    .get("label")
                    .and_then(|x| x.as_str())
                    .map(String::from)
                    .unwrap_or_else(|| format!("第{}项", i + 1));
                let qty = item.get("qty").and_then(|x| x.as_u64()).unwrap_or(1);
                pending.push(format!("{label}（{qty} 台）"));
                continue;
            }
            if item.get("storage_drive").and_then(|x| x.as_bool()).unwrap_or(false) {
                storage_drive_needed = true;
            }
            let hard = parse_hard(item)?;
            let expect =
                parse_expect(&item.get("expect").and_then(|x| x.as_array()).cloned().unwrap_or_default())?;
            if item.get("managed_only").and_then(|x| x.as_bool()).unwrap_or(false) {
                managed_lines.push(lines.len());
            }
            if item.get("industrial_only").and_then(|x| x.as_bool()).unwrap_or(false) {
                industrial_lines.push(lines.len());
            }
            let line_label = item
                .get("label")
                .and_then(|x| x.as_str())
                .map(String::from)
                .unwrap_or_else(|| format!("第{}层", i + 1));
            if item.get("layer2_only").and_then(|x| x.as_bool()).unwrap_or(false) {
                // 行身份用「层名 + 同名序号」：后续 ensure_gateway 等会插行导致行号移位，
                // 只用层名又会让同名第二行白蹭豁免（R-30 复核 B6 反例）；同名序号随原行相对顺序不变。
                let ord = lines.iter().filter(|l: &&LineSpec| l.label == line_label).count();
                layer2_keys.push(format!("{line_label}\u{1f}{ord}"));
            }
            lines.push(LineSpec {
               auto_added: false,
                label: line_label,
                class: item.get("class").and_then(|x| x.as_str()).map(String::from),
                qty: item.get("qty").and_then(|x| x.as_u64()).unwrap_or(1) as u32,
                hard,
                expect,
                models: models_for(item),
                need_poe_budget: false,
                layer: layer_field(item),
            });
        }
    }
    if lines.is_empty() && pending.is_empty() {
        return Err(if has_lines_key {
            "需求里没有能选型的层（解析出来的都进了「超出产品库能力」/「另需采购」清单）".into()
        } else {
            "需求里没有任何一层".to_string()
        });
    }
    let mut rules = Vec::new();
    for item in v.get("rules").and_then(|x| x.as_array()).cloned().unwrap_or_default() {
        let id = item.get("id").and_then(|x| x.as_str()).unwrap_or("R-?").to_string();
        let text = item.get("text").and_then(|x| x.as_str()).unwrap_or("").to_string();
        rules.push((id, text));
    }
    let mut ctx = BTreeMap::new();
    // `ctx` 是早期样例用的键，`context` 是契约里的键，两个都认，免得换样例就静默丢上下文
    if let Some(o) = v
        .get("context")
        .or_else(|| v.get("ctx"))
        .and_then(|x| x.as_object())
    {
        for (k, val) in o {
            if let Some(sv) = val.as_str() {
                ctx.insert(k.clone(), sv.to_string());
            }
        }
    }
    if !managed_lines.is_empty() {
        ctx.insert(
            "managed_lines".to_string(),
            managed_lines.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(","),
        );
    }
    if !industrial_lines.is_empty() {
        ctx.insert(
            "industrial_lines".to_string(),
            industrial_lines.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(","),
        );
    }
    if !layer2_keys.is_empty() {
        ctx.insert("layer2_keys".to_string(), layer2_keys.join("\n"));
    }
    if !pending.is_empty() {
        ctx.insert("pending_spec".to_string(), pending.join("、"));
    }
    if storage_drive_needed {
        ctx.insert("storage_drive".to_string(), "1".to_string());
    }
    let poe_load_w = v.get("poe_load_w").and_then(|x| x.as_f64());
    let optical_ok = v.get("optical").and_then(|x| x.as_bool()).unwrap_or(false);
    // 利旧（D-549）：只有需求侧明确说要沿用现有以太网设备时才置真。
    let legacy_ethernet = v.get("legacy_ethernet").and_then(|x| x.as_bool()).unwrap_or(false);
    let uplink_ports_reserved = v.get("uplink_ports_reserved").and_then(|x| x.as_f64());
    Ok(Demand { title, lines, rules, ctx, poe_load_w, optical_ok, legacy_ethernet, uplink_ports_reserved })
}

fn parse_hard(v: &serde_json::Value) -> Result<Vec<Requirement>, String> {
    let mut hard = Vec::new();
    for item in v.get("hard").and_then(|x| x.as_array()).cloned().unwrap_or_default() {
        let slot = item.get("slot").and_then(|x| x.as_str()).ok_or("hard 项缺 slot")?.to_string();
        let kind = parse_kind(&item, &slot)?;
        hard.push(Requirement { slot, kind });
    }
    Ok(hard)
}

/// 品类旁表（`scripts/gen_device_class.py` 产出）。不入库：含真实型号（R-18），随时可重生成。
pub fn load_class(path: &str) -> BTreeMap<String, String> {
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

fn grade_of(s: &str) -> ictwb_schema::Grade {
    match s {
        "E0" => ictwb_schema::Grade::E0,
        "E1" => ictwb_schema::Grade::E1,
        "E1-s" | "E1s" => ictwb_schema::Grade::E1s,
        "E2" => ictwb_schema::Grade::E2,
        _ => ictwb_schema::Grade::E3,
    }
}

/// `schema::Grade` 与 `evidence::Grade` 是两个独立枚举，显式转换（顺序变动应编译失败）。
fn to_evidence(g: ictwb_schema::Grade) -> ictwb_evidence::Grade {
    match g {
        ictwb_schema::Grade::E0 => ictwb_evidence::Grade::E0,
        ictwb_schema::Grade::E1 => ictwb_evidence::Grade::E1,
        ictwb_schema::Grade::E1s => ictwb_evidence::Grade::E1s,
        ictwb_schema::Grade::E2 => ictwb_evidence::Grade::E2,
        ictwb_schema::Grade::E3 => ictwb_evidence::Grade::E3,
    }
}

/// 从库装载全部成品及参数。
/// 机框装配的运行时材料：子件池 + 组合边（D-501）。
///
/// 子件（线卡/引擎/电源）都不是 `role='finished'`，不在成品候选池里；
/// 它们只按组合边被引用，所以单独装一份。空 `Rig` = 不做装配（旧调用方默认）。
pub struct Rig {
    pub parts: BTreeMap<String, Cand>,
    pub edges: Vec<crate::assemble::Edge>,
    /// 官网参数原值里写了「主控引擎插槽」的机型（D-525 / round 183 P0）。
    /// 免主控名单加载时必须拿这个集合做交叉校验：有主控槽却没配主控，
    /// 等于把「库里缺主控 SKU」当成了「物理上没有槽」——案例 8 的 4 台 4U 就是这么少配了 4 块主控。
    pub with_engine_slot: std::collections::BTreeSet<String>,
}

impl Rig {
    pub fn none() -> Self {
        Self { parts: BTreeMap::new(), edges: Vec::new(), with_engine_slot: Default::default() }
    }

    /// 从库里装子件与组合边。子件允许是 `subassembly` / `bundle` 两种角色——
    /// 套包在依赖图里也可以是父，但它的价与件价口径不同，这里只当子件池用。
    pub fn load(db: &ictwb_db::Db, classes: &BTreeMap<String, String>) -> Self {
        let conn = db.connection();
        let mut edges = Vec::new();
        if let Ok(mut st) =
            conn.prepare("SELECT parent_sku, child_sku, relation, part_kind FROM composition_edge")
        {
            if let Ok(rows) = st.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            }) {
                for r in rows.flatten() {
                    edges.push(crate::assemble::Edge::with_kind(&r.0, &r.1, &r.2, &r.3));
                }
            }
        }
        let mut with_engine_slot = std::collections::BTreeSet::new();
        if let Ok(mut st) = conn.prepare(
            "SELECT DISTINCT sku_model FROM sku_param_live \
             WHERE slot_id = 'card_slots' AND param_value_raw LIKE '%主控引擎插槽%'",
        ) {
            if let Ok(rows) = st.query_map([], |r| r.get::<_, String>(0)) {
                for m in rows.flatten() {
                    with_engine_slot.insert(m);
                }
            }
        }
        let gw_models = gateway_models_of(&conn);
        let mut parts = BTreeMap::new();
        if let Ok(mut st) = conn.prepare(
            "SELECT sku_id, price, cost FROM sku WHERE role IN ('subassembly','bundle')",
        ) {
            if let Ok(rows) = st.query_map([], |r| {
                // cost 缺失读成 0.0 = 「未知」，绝不回落到 price
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, f64>(1)?,
                    r.get::<_, Option<f64>>(2)?.unwrap_or(0.0),
                ))
            }) {
                for (sku, price, cost) in rows.flatten() {
                    // D-572：子件池也要带「配套网关型号」——机框在这里，装配整机从它继承
                    let gw_model = gw_models.get(&sku).cloned();
                    parts.insert(
                        sku.clone(),
                        Cand {
                            sku,
                            // 子件池的系列先不读（子件按主机箱关系选，不按族选）；
                            // 族隔离在整机池收口，子件是否跨族由装配关系（fits_chassis）保证
                            series: None,
                            cls: classes.get("__part__").cloned(),
                            price,
                            cost,
                            grade: ictwb_schema::Grade::E1,
                            supply: Supply::new(),
                            facts: Vec::new(),
                            assembly: None,
                            over: Vec::new(),
                            no_engine: false, gateway_model: gw_model, gateway_lock: None,
                        },
                    );
                }
            }
        }
        // 子件自己的端口/功率参数：装配算能力全靠它，缺了就等于「没这个能力」
        if let Ok(mut st) = conn.prepare(
            // round 421（P2-413-1）：登记在 `param_stale` 的旧口径值不进能力面。
            // 只报不删不够——这些行 verified=1、official_field，不过滤就继续让机型
            // 凭已作废的口径满足硬约束（方向是虚报能力）。
            "SELECT sku_model, slot_id, norm_value FROM sku_param_live \
             WHERE slot_id IS NOT NULL AND norm_value IS NOT NULL",
        ) {
            if let Ok(rows) = st.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            }) {
                for (model, slot, raw) in rows.flatten() {
                    let Some(c) = parts.get_mut(&model) else { continue };
                    if let Ok(v) = raw.trim().parse::<f64>() {
                        c.supply.insert(slot, v);
                    }
                }
            }
        }
        Self { parts, edges, with_engine_slot }
    }
}

/// 判断一个报价单「产品系列」是不是易光（PON/全光线）。
///
/// D-544（用户 2026-12-09 当面纠正）：**易光产品兼容以太网产品，但以太网产品一般不兼容易光
/// （个别兼容）；以太网配单时默认不兼容、不使用易光产品**。所以以太网单里易光整机不进候选池，
/// 需要 PON 方案时由需求显式声明 `optical: true` 才放行。
///
/// 判据只认报价单的「产品系列」列（`sku.series`）——那是厂商自己给的分线，不是型号名猜测。
/// 实测：`SMB易光产品` 56 台（finished 35 / subassembly 20 / bundle 1）。
/// 族判据的关键词（契约 `contracts/family-compat.yaml` 必须逐字一致，
/// `scripts/check_family_compat.py` 会做单边改动即失败的门禁）。
pub const OPTICAL_SERIES_KEYWORDS: &[&str] = &["易光", "全光", "PON"];

/// 需求侧「要全光方案」的关键词（反向入口用；同样受契约门禁校验）。
pub const OPTICAL_DEMAND_KEYWORDS: &[&str] = &["全光", "易光", "分光", "PON", "ONU"];

pub fn is_optical_family(series: &str) -> bool {
    let s = series.trim();
    OPTICAL_SERIES_KEYWORDS.iter().any(|k| s.contains(k))
}

/// 族判定的**证据面**：不看系列，只看这台设备是否带 PON/分光的能力特征。
///
/// D-545：round 190 抓到的决定性反例——一台 PON 局端（OLT）在报价单里系列写的是
/// 「SMB交换机产品」、品类被判机框，官网却写 8 个千兆分光口 + 8 个 2.5G 分光口、
/// 单口接 32 台 ONU、整机 256 台。**只按系列列判族，它就以核心交换机的身份进以太网单。**
/// 所以族要「系列 ∪ 证据」判：
/// - `pon_split_ports > 0`：有分光口 ⇒ 局端/OLT；
/// - `uplink_split > 0`：上联是分光口 ⇒ 光终端（光 AP / ONU 形态）；
/// - 系列名含 易光/全光/PON。
///
/// 证据缺失不算族——不猜。这也意味着「系列列写错但没有任何 PON 字段」的机型仍会漏，
/// 属数据缺口（已登记在 D-545 未做项），不靠猜补。
pub fn is_optical_by_evidence(supply: &Supply) -> bool {
    supply.get("pon_split_ports").copied().unwrap_or(0.0) > 0.0
        || supply.get("uplink_split").copied().unwrap_or(0.0) > 0.0
}

/// 候选型号是否满足一条参数偏好（只用已验证的官网直读事实值；不淘汰，只用于规则置顶）。
fn cand_matches_attr(c: &Cand, cond: &ictwb_match::prefer::AttrCond) -> bool {
    let Some(f) = c.facts.iter().find(|f| f.slot == cond.slot) else {
        return false;
    };
    if !matches!(
        f.effective_grade(),
        ictwb_evidence::Grade::E0 | ictwb_evidence::Grade::E1
    ) {
        return false;
    }
    f.value.is_some_and(|v| v + 1e-9 >= cond.min)
}

impl Cand {
    /// 这台是不是易光/PON 族（系列 ∪ 证据）。
    pub fn is_optical(&self) -> bool {
        self.series.as_deref().map(is_optical_family).unwrap_or(false)
            || is_optical_by_evidence(&self.supply)
    }
}

/// 以太网单被族隔离挡掉的整机数（供结果页/日志报出来，不许静默）。
pub fn optical_filtered_count(db: &ictwb_db::Db) -> usize {
    db.connection()
        .query_row(
            "SELECT COUNT(*) FROM sku WHERE role = 'finished' AND series LIKE '%易光%'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n as usize)
        .unwrap_or(0)
}

pub fn load_candidates(
    db: &ictwb_db::Db,
    classes: &BTreeMap<String, String>,
    optical_ok: bool,
) -> Vec<Cand> {
    let conn = db.connection();
    // D-572：配套网关型号藏在 `onu_access_max_with_gateway` 的**原始文本**里
    // （`500（配套GW-X使用） | 400（产品自身能力）`），norm_value 只有一个数，
    // 装不下型号。这里直接读原文抽型号——不再新开槽位、也不用重抓官网：
    // 原文本来就带着这句话，重导入一次只为复制一份型号，是把同一事实存两处。
    let gw_models = gateway_models_of(&conn);
    let mut stmt = conn
        .prepare("SELECT sku_id, price, cost, series FROM sku WHERE role = 'finished'")
        .expect("读 sku");
    let base: Vec<(String, f64, f64, Option<String>)> = stmt
        .query_map([], |r| {
            // 同上：成本列缺失 → 0.0（未知），不许拿售价补
            let price: f64 = r.get(1)?;
            let cost: Option<f64> = r.get(2)?;
            let series: Option<String> = r.get(3).ok();
            Ok((r.get(0)?, price, cost.unwrap_or(0.0), series))
        })
        .expect("query sku")
        .filter_map(Result::ok)
        // 族隔离（D-544）：以太网单里不放易光整机进候选池。
        // 放在数据入口而不是某几层筛选里——否则又会像 D-543 那样只挡住 AP 层，
        // 交换机、出口网关兜底、替代推荐三条路各漏一次。
        .collect();

    // D-799（用户 2026-12-18 投诉「24 口核心交换机配出来根本不是核心」）：`layer3` 是**一行多用**
    // 的原文（`支持 | 不支持 | 不支持 | 不支持` 也 norm 成 true），只看布尔值等于把「只支持静态路由」
    // 和「六项三层能力全支持」当同一档。这里按原文数**净「支持」项数**（总「支持」数 −「不支持」数），
    // ≥3 项才算「强三层」，核心 / 汇聚层优先只收这类机型；原始值一律取官网原文，不新增槽位。
    let layer3_net = {
        let mut map: BTreeMap<String, f64> = BTreeMap::new();
        if let Ok(mut s) = conn.prepare(
            "SELECT sku_model, param_value_raw FROM sku_param_live WHERE slot_id = 'layer3'",
        ) {
            if let Ok(rows) = s.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            }) {
                for (sku, raw) in rows.filter_map(Result::ok) {
                    if let Some(raw) = raw {
                        let yes = raw.matches("支持").count() as f64;
                        let no = raw.matches("不支持").count() as f64;
                        map.insert(sku, yes - no);
                    }
                }
            }
        }
        map
    };
    let mut pstmt = conn
        .prepare(
            "SELECT sku_model, slot_id, norm_value, evidence_grade, verified, manual_entry
             FROM sku_param_live WHERE slot_id IS NOT NULL AND norm_value IS NOT NULL",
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
        // 布尔槽位落库是 "true"/"false"，直接 parse::<f64> 会失败而整行被静默丢弃，
        // 结果是「有这个参数但引擎读不到」——D-477 的 layer3 一开始就是这样被吃掉的。
        // 布尔在这里折成 1.0 / 0.0，`Kind::Present` 正好认这两个值。
        let raw = r.2.trim();
        // form 槽（AP 形态）在库里是中文值，不是数字；不折成编码的话读取时会被静默丢掉，
        // 「配面板 AP / 吸顶 AP / 室外 AP」就没法真正落到选型。编码：面板=1、吸顶=2、室外=4。
        let form_code = if r.1 == "form" {
            match raw {
                "面板AP" => Some(1.0),
                "吸顶AP" => Some(2.0),
                "室外AP" => Some(4.0),
                _ => None,
            }
        } else {
            None
        };
        let parsed = raw.parse::<f64>().ok().or(form_code).or_else(|| {
            match raw.to_ascii_lowercase().as_str() {
                "true" | "yes" | "是" | "有" | "支持" => Some(1.0),
                "false" | "no" | "否" | "无" | "不支持" => Some(0.0),
                _ => None,
            }
        });
        if let Some(val) = parsed {
            params.entry(r.0).or_default().push((r.1, val, grade_of(&r.3), r.4 != 0, r.5 != 0));
        }
    }

    base.into_iter()
        .map(|(sku, price, cost, series)| {
            let rows = params.remove(&sku).unwrap_or_default();
            // D-786（用户 2026-12-18 选 A）：网管 / 工业属性只认已验证官网参数
            // （R-13：verified=true 且 manual_entry=false），不再从 sku.note（报价单产品描述）
            // grep 关键词——R-04 明确产品描述不是标准参数。网管 = eWeb管理支持 或 已核验
            // layer3=true（兜住高端只有 Web/SNMP 管理字段、没有 eWeb 标题的机型）；
            // 工业 = 官网工作环境温度含 -40℃（D-346 宽温触发在官方字段上的落地）。
            let managed_verified = rows.iter().any(|(slot, val, _grade, verified, manual)| {
                *verified && !*manual
                    && matches!(slot.as_str(), "web_managed" | "layer3")
                    && *val > 0.0
            });
            let industrial_verified = rows.iter().any(|(slot, val, _grade, verified, manual)| {
                *verified && !*manual && slot.as_str() == "industrial_grade" && *val > 0.0
            });
            // 核心 / 汇聚层的选型准入：只认已验证的官网 layer3=true（R-13，不信产品描述）。
            let layer3_verified = rows.iter().any(|(slot, val, _grade, verified, manual)| {
                *verified && !*manual && slot.as_str() == "layer3" && *val > 0.0
            });
            let mut supply = Supply::new();
            let mut facts = Vec::new();
            // 取**最弱**等级：一个型号的证据强度由它最薄弱的那个参数决定。
            // round 187 P1：参数条数为 0 时原来停在初始值 E0 —— 等于「一条参数都没有」拿到最强证据，
            // 于是 0 参数、型号带 `*` 的组合件能靠低价挤掉有参数的机型。0 条参数一律 E3。
            let mut worst = if rows.is_empty() {
                ictwb_schema::Grade::E3
            } else {
                ictwb_schema::Grade::E0
            };
            for (slot, val, grade, verified, manual) in rows {
                supply.entry(slot.clone()).or_insert(val);
                if grade > worst {
                    worst = grade;
                }
                facts.push(Fact {
                    slot,
                    value: Some(val),
                    tier: None,
                    grade: to_evidence(grade),
                    manual_entry: manual,
                    verified,
                });
            }
            // 内部标记只从上面的已验证字段派生（D-346 工业线池隔离、D-344 网管池隔离）。
            if industrial_verified {
                supply.insert("__industrial".into(), 1.0);
            }
            if managed_verified {
                supply.insert("__managed".into(), 1.0);
            }
            if layer3_verified {
                supply.insert("__layer3".into(), 1.0);
            }
            // D-799：净「支持」≥3 项 = 强三层（OSPF / BGP / 静态 / RIP / 策略路由 / VRRP 这类逐项
            // 能力表里真正给全的）。只有 1 项（其余「不支持」）的机型仍算三层，但不进核心 / 汇聚池。
            if layer3_verified {
                if let Some(n) = layer3_net.get(&sku) {
                    if *n >= 3.0 {
                        supply.insert("__layer3_strong".into(), 1.0);
                    }
                } else {
                    // 原文缺失：不能凭「不知道」把它抬进核心层，也不能据此判死 → 记 0 并留给缺口提示。
                    supply.insert("__layer3_strong_unknown".into(), 1.0);
                }
            }
            Cand { sku: sku.clone(), series, cls: classes.get(&sku).cloned(), price, cost, grade: worst, supply, facts, assembly: None, over: Vec::new(), no_engine: false, gateway_model: gw_models.get(&sku).cloned(), gateway_lock: None }
        })
        // 族隔离（D-544 / D-545）：以太网单不放易光整机进候选池，判据是「系列 ∪ 证据」。
        // 放在组装完成之后，因为证据面（分光口数 / 分光上联）要靠参数才能读到。
        // 放在**唯一收口处**，而不是某一层：D-543 只挡 AP 层，网关、接入、省钱提示三层各漏一次。
        .filter(|c| optical_ok || !c.is_optical())
        .collect()
}

/// 一层内的分流结果。
pub struct Triage {
    /// 硬约束全满足且品类明确——可进三档
    pub ok: Vec<Cand>,
    /// 没被淘汰但有关键项证据不足 / 品类未定——**不进方案**
    pub unsure: Vec<(Cand, Vec<String>)>,
    /// 被可淘汰证据否掉（含品类冲突）
    pub blocked: usize,
}

fn describe(u: &ictwb_match::Unknown) -> String {
    match u {
        ictwb_match::Unknown::Missing => "官网没写这个参数".into(),
        ictwb_match::Unknown::NoValue => "有参数行但没有可用值".into(),
        ictwb_match::Unknown::NoVeto { grade } => format!("证据 {} 无淘汰权，须人工确认", grade.as_str()),
        ictwb_match::Unknown::NoTier => "有值但没有速率档".into(),
        // 两种情形共用这一句：真没登记的槽位，和「已入库但口径没拍板、只供规则用」的槽位。
        // 原话「还没编号」对后者是错的——它明明有编号，只是没进判定白名单。
        ictwb_match::Unknown::Unregistered => "该槽位未接入判定（未登记，或已入库但口径待拍板）".into(),
    }
}

/// round 442（P3-441-2）：端口合计不够时，**如果这台有光电复用口，必须说清为什么只有这么点口**。
///
/// 实测现场：一台「24 个千兆 SFP + 8 个千兆电」的机器被 `port_budget` 判死，结果页只写
/// 「端口合计要 ≥28，它只有 24」。客户手里两个数一加就是 32，只会怀疑型号池筛错了；
/// 真相是那 24 个 SFP 里有 8 个和 8 个电口是同一批物理口，整机只有 24 个口位。
/// round 443（P2-442-1）：判据吃**槽位 id**，不吃显示文案。
/// round 444（P3-427-3）：把复用口摆到结果页——**这台机器到底有几个物理口**。
///
/// 444 之前复用口只在两处出现：匹配层的联合账（用来淘汰）、以及淘汰时的解释句。
/// 被**选中**的机器一个字都不提：客户看到「24 光 + 8 电」会当成 32 个口，装机时才发现有 8 个共用。
/// 这一行进入结果页的每台整机（只要它有复用口），与选没选中、跟哪一档都无关。
pub fn port_ledger_line(
    copper: f64,
    fiber: f64,
    combo: f64,
    combo_10g: f64,
) -> Option<String> {
    if combo <= 0.0 && combo_10g <= 0.0 {
        return None;
    }
    // 千兆与万兆在两段里各自算、**一行输出**（round 446，P3-445-3）：
    // 拆成两行等于把加法丢回给客户；混进同一个减法又会把万兆当千兆减、物理口算少。
    let mut parts: Vec<String> = Vec::new();
    if combo > 0.0 {
        let physical = (copper + fiber - combo).max(0.0);
        parts.push(format!(
            "电口 {copper:.0} + 千兆光口 {fiber:.0} − 千兆光电复用口 {combo:.0} = 物理口 {physical:.0}"
        ));
    }
    if combo_10g > 0.0 {
        parts.push(format!(
            "另有 {combo_10g:.0} 个万兆光电复用口（万兆电口与万兆光口二选一，单独算，不占上面那笔账）"
        ));
    }
    Some(format!(
        "{}（复用口插电口还是插光模块二选一，不能同时用）",
        parts.join("；")
    ))
}

pub fn port_budget_note(slots: &[String], copper: f64, fiber: f64, combo: f64) -> Option<String> {
    if combo <= 0.0 || !slots.iter().any(|s| s == "port_budget") {
        return None;
    }
    let phys = (copper + fiber - combo).max(0.0);
    Some(format!(
        "（这台的 {fiber:.0} 个千兆光口里有 {combo:.0} 个是千兆光电复用口，与 {copper:.0} 个电口共用物理口，整机物理口只有 {phys:.0} 个——不是型号池筛错，是插不下）"
    ))
}

/// 槽位名翻成人话。结果页给客户看，不能直接甩 `switch_capacity_gbps`。
pub fn slot_label(slot: &str) -> &str {
    match slot {
        "copper_ports" => "电口数",
        "copper_gige_ports" => "千兆电口数",
        "copper_2_5g_ports" => "2.5G 电口数",
        "copper_10g_ports" => "万兆电口数",
        "fiber_ports" => "光口数",
        "fiber_10g_ports" => "万兆光口数",
        "fiber_40g_ports" => "40G 光口数",
        "combo_ports" => "千兆光电复用口数",
        "combo_10g_ports" => "万兆光电复用口数",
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
        // D-575 补的槽位漏了中文名，结果页直接甩出 `client_capacity`（review 283 建议①顺带）。
        "client_capacity" => "推荐整机带终端数",
        "wifi_rate_mbps" => "整机速率(Mbps)",
        // round 539：需求侧写「Wi-Fi 6」时参数表里得看得懂这一列
        "wifi_standard" => "无线制式(Wi-Fi N)",
        "fw_throughput_gbps" => "防火墙吞吐(Gbps)",
        // round 352（review 351 P3-2）：联合账的淘汰理由要能进「为什么淘汰这台」面板，
        // 否则会把 `port_budget` 原词甩给客户。
        "port_budget" => "端口合计（电+光）",
        "behavior_audit" => "行为审计",
        "stateful_firewall" => "防火墙",
        "storage_builtin" => "标配硬盘",
        "storage_expandable" => "硬盘槽位",
        "sdwan" => "支持 SD-WAN",
        "sdwan_branches" => "SD-WAN 最大组网分支数",
        "sdwan_camera_endpoints" => "SD-WAN 最大摄像头带机数",
        "sdwan_throughput_mbps" => "SD-WAN 性能(Mbps)",
        "ieee8021q_vlan" => "IEEE 802.1Q VLAN",
        "port_vlan" => "端口 VLAN 配置",
        "trunk" => "Trunk 端口汇聚",
        "lacp" => "LACP 链路聚合",
        "dhcp_snooping" => "DHCP Snooping",
        "stp" => "STP 生成树",
        "rstp" => "RSTP 快速生成树",
        other => crate::selected_constraints::label(other).unwrap_or(other),
    }
}

/// 品类的中文名。**所有给客户看的话都必须走这里**——review 298 实测：客户点名
/// `fe_switch` 且选不出时，文案直接写「品类未定（需求要 fe_switch）」，英文原词露给客户。
///
/// 未登记的品类原样返回（宁可露出原词，也不要瞎翻译成别的品类）。
pub fn cls_label(cls: &str) -> &str {
    match cls {
        "switch" => "交换机",
        "fe_switch" => "百兆交换机",
        "ap" => "无线 AP",
        "optical_ap" => "光 AP",
        "gateway" => "网关",
        "router" => "路由器",
        "firewall" => "防火墙",
        "chassis" => "机框",
        "board" => "板卡",
        "bridge" => "网桥",
        "ac" => "无线控制器",
        "olt" => "OLT",
        "splitter" => "分光器",
        "onu" => "光网络单元",
        "media_converter" => "光纤收发器",
        "security" => "安全设备",
        "cable" => "线缆",
        other => other,
    }
}

/// 「这一单没用百兆接入机」的说明句。`n` = 品类表里的百兆交换机台数（0 就不说）。
///
/// review 298 的必修①：把 12 台百兆机踢出 `switch` 池之后，客户的「24 口百兆交换机 2 台」
/// 会**默默**变成千兆机，价格 +51%，输出里「百兆」一次都不出现。踢出去可以，不能不说。
/// 必修②：需求原文里写了「百兆」时还要多一句——客户是有意要百兆的，得告诉他怎么才拿得到。
/// 百兆机「就算在池里也过不去」时不必解释（review 302 P3①：这句话原落在 193 个探针里的 121 张）。
///
/// 判据：这单的任一接入层，若把百兆机放进池子，有没有一台**硬约束过得去**（`judge_all` 无 blocked）。
/// 过不去就说明它本来也选不上，不必解释；过得去才是真要跟客户交代的那笔差价。
pub fn fe_would_pass_any_access_layer(demand: &Demand, cands: &[Cand]) -> bool {
    let fe: Vec<&Cand> = cands
        .iter()
        .filter(|c| c.cls.as_deref() == Some("fe_switch"))
        .collect();
    if fe.is_empty() {
        return false;
    }
    for l in &demand.lines {
        if !matches!(l.class.as_deref(), None | Some("switch") | Some("fe_switch")) {
            continue;
        }
        // 用**真的那套硬约束判定**（与 triage 同一个 `judge_all`），不是自己再近似一遍：
        // `blocked` 为空就算「这层本来可能选到它」（证据不足的也算，因为补参后可能就过了）。
        if fe
            .iter()
            .any(|c| judge_all(&l.hard, &c.facts).blocked.is_empty())
        {
            return true;
        }
    }
    false
}

/// 这一单**自己点名了**百兆交换机时说的话。此时百兆池是参与的，不能再打「本次不选百兆机」
/// ——那是自相矛盾（review 298 的 12 台百兆机本来就靠点名这一条路可达）。
pub fn fe_selected_notice(n: usize, multi_layer: bool) -> Option<String> {
    if n == 0 {
        return None;
    }
    // review 302 P3③：只有一层百兆时别说「其余层按千兆出」——没有其余层，是空话。
    if multi_layer {
        Some(format!(
            "· 本单有一层点名了「百兆交换机」，这一层在百兆池里选（库里 {n} 台）；其余层按千兆出，两边不混池。"
        ))
    } else {
        Some(format!(
            "· 本单这一层点名了「百兆交换机」，在百兆池里选（库里 {n} 台）。"
        ))
    }
}

/// 需求原文（标题就是客户说的话）里有没有明确要「百兆」。
///
/// 只看有没有「百兆 / 10-100M / 10/100M」这类说法；`10/100/1000` 和 `1000M` 是千兆，
/// 不能因为带着 `10/100` / `100M` 就判成百兆——review 298 提醒过这类子串误判。
pub fn demand_mentions_fe(text: &str) -> bool {
    let t = text.replace(' ', "");
    if t.contains("百兆") || t.contains("10-100M") || t.contains("10/100M") {
        return true;
    }
    // `10/100/1000`、`1000M` 都是千兆：先把千兆写法删掉，再看还剩不剩百兆写法
    let giga = t
        .replace("10/100/1000", "")
        .replace("100/1000", "")
        .replace("1000M", "")
        .replace("千兆", "");
    giga.contains("100M") || giga.contains("10/100")
}

pub fn fe_excluded_notice(n: usize, demand_mentions_fe: bool) -> Option<String> {
    if n == 0 {
        return None;
    }
    if demand_mentions_fe {
        Some(format!(
            "· 需求里写的是**百兆**接入：本单按**千兆**出，库里 {n} 台百兆交换机没有参与比较（百兆机与千兆机不混池，免得低价百兆机顶掉千兆机）。若客户确实只要百兆，把那一层的品类写成「百兆交换机」再出一次。"
        ))
    } else {
        Some(format!(
            "· 按「百兆与千兆不混池」的口径，本次不选百兆接入机（库里 {n} 台百兆交换机未参与比较），这一单按千兆出。"
        ))
    }
}

fn num2(v: f64) -> String {
    let s = format!("{v:.2}");
    let t = s.trim_end_matches('0').trim_end_matches('.');
    if t.is_empty() { "0".into() } else { t.to_string() }
}

/// 「你点的是别家型号，我给你按参数找了一台」——那么**必须把逐项对比摆出来**（D-110）。
/// 只说一句「下单前请核对差异」，等于把核对这件事整个丢回给客户。
fn param_check(line: &LineSpec, cand: &Cand) -> String {
    let mut parts: Vec<String> = Vec::new();
    for r in &line.hard {
        let Some(v) = cand.supply.get(&r.slot) else { continue };
        match r.kind {
            ictwb_match::Kind::AtLeast(n) if n > 0.0 => {
                parts.push(format!("{} {} / 要 ≥{}", slot_label(&r.slot), num2(*v), num2(n)))
            }
            ictwb_match::Kind::Present => parts.push(format!("{} 有", slot_label(&r.slot))),
            _ => {}
        }
        if parts.len() >= 5 {
            break;
        }
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("本层硬指标对照：{}", parts.join("，"))
    }
}

/// 把备注和「硬指标对照」拼起来：只有发生「点名型号不在库」时才补对照。
/// D-899：交换机功能类软约束槽位（VLAN / Port VLAN / Trunk / LACP / DHCP Snooping / STP / RSTP）。
/// 端口数、端口速率、PoE、网管仍是硬约束；这 7 项只做评分偏好，不满足时必须写偏离。
pub fn is_soft_feature_slot(slot: &str) -> bool {
    matches!(
        slot,
        "ieee8021q_vlan" | "port_vlan" | "trunk" | "lacp" | "dhcp_snooping" | "stp" | "rstp"
    ) || crate::selected_constraints::is_soft(slot)
}

/// D-899：软约束型的交换机功能不淘汰，但选中机型不满足或官网没登记时必须写偏离，不能静默略过（R-10）。
fn soft_feature_deviation_note(line: &LineSpec, cand: &Cand) -> Option<String> {
    let mut unsupported = Vec::new();
    let mut below = Vec::new();
    let mut unknown = Vec::new();
    for e in &line.expect {
        if e.demand <= 0.0 {
            continue;
        }
        if !is_soft_feature_slot(&e.slot) {
            continue;
        }
        match cand.supply.get(&e.slot) {
            Some(v) if *v + 1e-9 >= e.demand => {}
            Some(v) if *v <= 0.0 && e.demand <= 1.0 => unsupported.push(slot_label(&e.slot)),
            Some(v) => below.push(format!("{}（实配 {:.0}，要求 {:.0}）", slot_label(&e.slot), v, e.demand)),
            None => unknown.push(slot_label(&e.slot)),
        }
    }
    if unsupported.is_empty() && below.is_empty() && unknown.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    if !unsupported.is_empty() {
        parts.push(format!("官网写不支持：{}", unsupported.join("、")));
    }
    if !below.is_empty() {
        parts.push(format!("低于要求：{}", below.join("、")));
    }
    if !unknown.is_empty() {
        parts.push(format!("官网未登记：{}", unknown.join("、")));
    }
    Some(format!(
        "[偏离] 软约束未满足（{}）——功能类参数可偏离，需人工确认",
        parts.join("；")
    ))
}

fn with_evidence(note: Option<String>, line: &LineSpec, cand: &Cand) -> Option<String> {
    let base = with_assembly(note, cand);
    let need = base.as_deref().is_some_and(|n| n.contains("不在产品库"));
    if !need {
        return base;
    }
    let chk = param_check(line, cand);
    match base {
        Some(b) if !chk.is_empty() => Some(format!("{b}；{chk}")),
        b => b,
    }
}

/// 点名的型号不在库时，先看是不是**拼错**。
///
/// 拼错一个字符就把整台换成别的机器，客户根本不会发现——所以只认不说、只提示不替客户拍板。
/// 判据：去掉空格/连字符/下划线/斜杠并转大写后完全相同（纯格式差异），
/// 或只差一个字符（编辑距离 1）。再远就不是笔误，是另一台设备了。
fn nearest_model(want: &str, cands: &[Cand]) -> Option<(String, bool)> {
    fn norm(s: &str) -> String {
        s.chars()
            .filter(|c| !matches!(c, ' ' | '-' | '_' | '/'))
            .flat_map(|c| c.to_uppercase())
            .collect()
    }
    fn lev1(a: &str, b: &str) -> bool {
        let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
        if a.len().abs_diff(b.len()) > 1 {
            return false;
        }
        let (mut i, mut j, mut diff) = (0usize, 0usize, 0usize);
        while i < a.len() && j < b.len() {
            if a[i] == b[j] {
                i += 1;
                j += 1;
                continue;
            }
            diff += 1;
            if diff > 1 {
                return false;
            }
            if a.len() > b.len() {
                i += 1;
            } else if b.len() > a.len() {
                j += 1;
            } else {
                i += 1;
                j += 1;
            }
        }
        diff + (a.len() - i) + (b.len() - j) <= 1
    }
    let w = norm(want);
    // 两轮：先认「去掉空格连字符就完全一样」的（纯格式差异，最可信），
    // 没有再看「差一个字符」。混在一轮里会挑错——实测把带尾空格的 E226 认成了 E126。
    if let Some(c) = cands.iter().find(|c| norm(&c.sku) == w) {
        return Some((c.sku.clone(), true));
    }
    let mut hit: Option<(String, bool)> = None;
    for c in cands {
        let n = norm(&c.sku);
        if lev1(&n, &w) && hit.as_ref().is_none_or(|h| h.0.len() < c.sku.len()) {
            hit = Some((c.sku.clone(), false));
        }
    }
    hit
}

/// 把装配明细并进这一行的备注：组合型整机必须让客户看见里面装了什么，
/// 否则结果表只显示机箱型号与整机价，等于藏了一张报价单（D-112 的可读性一面）。
fn with_assembly(base: Option<String>, cand: &Cand) -> Option<String> {
    match (base, cand.assembly.as_ref()) {
        (Some(b), Some(a)) => Some(format!("{b}；{a}")),
        (None, Some(a)) => Some(a.clone()),
        (b, None) => b,
    }
}

/// 全光族的「等价品类」（D-549）。
///
/// 全光是一条产品线：需求若写「24 口接入交换机」，全光网里承担这个位置的就是 ONU；
/// 写「无线 AP」就是光 AP。不认这两条，全光单的接入层永远只能落到以太网交换机上，
/// 用户口径「主楼还是易光为主」就无从落地。
///
/// 只对光族候选生效，安全性靠**池**保证：以太网单的候选池里根本不会出现光族整机
/// （`load_candidates` 已按 `optical_ok` 过滤），所以这里不会把 ONU 放进以太网单。
pub fn family_cls_equivalent(want: &str, have: &str) -> bool {
    matches!((want, have), ("switch", "onu") | ("ap", "optical_ap"))
}

/// D-557（round 193 Q2，P1）：ONU 只能顶**最后一层接入**，不能顶「汇聚 / 核心」——
/// ONU 的以太网口全是给终端的下行口，上联只有一个 PON 口（要接分光器），
/// 它没法给下游交换机供以太网上联。上一版只看品类映射 `switch←onu`，
/// 结果「汇聚 1 台 + 接入 2 台」那单把汇聚也选成 ONU，三台并列挂同一分光器，
/// 名义上的汇聚层物理上不存在，交付页零提示。
///
/// 三条都满足才允许（审查建议的三条限定，均可机检）：
/// ① 这单里有 OLT 和分光器（没有的话 ONU 本来就无上联，`expand_optical` 也会早退）；
/// ② 这行之后不再有 switch / chassis 行（必须是最后一个交换层），
///    **且这一层自己写明了是接入层**——只靠「排在最后」不够：
///    客户把「接入 2 台」写在「汇聚 1 台」前面时，行序末尾反而是汇聚层，
///    上一版就是这么让 ONU 当了汇聚、纯电口小机当了接入，拓扑整条反转还零提示。
///    新规则：**多层、又没写层位（label 不含「接入」），一律不许 ONU 顶**；
///    单层则末层即接入，照旧允许。
/// ③ 这层硬约束里没有「独立光口台数」要求——ONU 那几个光口是 SFP/PON 复用口，
///    按 D-552 三态口径算的是上联位，不是给下游供以太网上联的口。
/// D-569：把需求里写的层位归一成三档。中文英文都认，认不出返回 `None`——
/// 认不出就退回 D-559 的老规矩（按名字猜），**不猜层位**。
fn norm_layer(raw: &str) -> Option<&'static str> {
    let raw = raw.trim().to_ascii_lowercase();
    if raw.is_empty() {
        return None;
    }
    // round 210 审查：`非接入` 里含「接入」会被判成接入并放行 ONU——带层位否定的当「认不出」，
    // 走保守分支。但不能见「非」就否：`核心层 24口非网管交换机` 里的「非网管」是设备定语，
    // 一刀切会让核心/汇聚三层准入失效（R-30 第四轮复核 B7）。
    if ["非接入", "不是接入", "非核心", "不是核心", "非汇聚", "不是汇聚",
        "非聚合", "不是聚合", "not access", "not core", "not aggregation", "not distribution"]
        .iter()
        .any(|k| raw.contains(k))
    {
        return None;
    }
    let has = |keys: &[&str]| keys.iter().any(|k| raw.contains(k));
    // 「核心机房接入交换机」这种名字里同时出现两档：先认接入（IN 顺序有意为之）
    // 「边缘」在需求里就是接入层的意思（round 211 审查：edge 认、边缘不认，同义不同命）
    if has(&["接入", "access", "edge", "边缘"]) {
        Some("access")
    } else if has(&["汇聚", "聚合", "aggregation", "distribution", "dist"]) {
        Some("aggregation")
    } else if has(&["核心", "core"]) {
        Some("core")
    } else {
        None
    }
}

fn layer_kind(line: &LineSpec) -> Option<&'static str> {
    norm_layer(line.layer.as_deref()?)
}

/// 层位三档排序：数字越大越靠上，谁大听谁的（物理上汇聚/核心不能当接入用）。
/// round 327（review 319 P3②）：接线清单要就地标出「这条边跨过了没选出的层」，
/// 那是 bin 层（`plan_network`）在主 crate 外算的，两个函数因此公开。纯字符串映射，不碰状态。
pub fn layer_rank(k: &str) -> u8 {
    match k {
        "access" => 1,
        "aggregation" => 2,
        "core" => 3,
        _ => 0,
    }
}

/// D-569（round 210 审查重写）：一行到底算哪一档层位——**声明优先，名字兜底，
/// 两边打架时取更靠上的那档**。以前只在 ONU 闸里做这个判断，孤立汇聚、让位判据
/// 还在看名字，同一行在三个判据里身份不同，写对一个错字就能绕开 D-557。
/// 现在三处共用这一个函数，绕不过去。
/// 见 `layer_rank` 的同一条理由：bin 层也要按同一套层位口径判「跨没跨层」。
pub fn effective_layer(label: &str, layer: Option<&str>) -> Option<&'static str> {
    let declared = layer.and_then(norm_layer);
    let named = norm_layer(label);
    match (declared, named) {
        (Some(d), Some(n)) if d != n => {
            Some(if layer_rank(n) >= layer_rank(d) { n } else { d })
        }
        (Some(d), _) => Some(d),
        (None, n) => n,
    }
}

/// 核心 / 汇聚层必须是三层机型：需求写了这两层（名字或 layer 字段任一处判出）时，
/// 选型池只留官网已验证 layer3=true 的候选，不能拿二层接入交换机顶核心。
fn requires_layer3_pool(line: &LineSpec) -> bool {
    matches!(line.class.as_deref(), Some("switch") | Some("chassis"))
        && matches!(
            effective_layer(&line.label, line.layer.as_deref()),
            Some("core") | Some("aggregation")
        )
}

/// 只看「层位」这一侧能不能用 ONU：层位/名字判得出是汇聚/核心、或写了层位却认不出，都不行。
/// 与结构条件（有没有 OLT、后面还有没有交换层）分开——`expand_optical` 判断要不要补
/// OLT + 分光器时，结构条件还没成立（OLT 正是它要补的东西），只能先看层位。
fn onu_layer_block_reason(line: &LineSpec) -> Option<&'static str> {
    let declared = line
        .layer
        .as_deref()
        .map(str::trim)
        .filter(|x| !x.is_empty());
    // 声明了层位却认不出（非接入、IDC、三层、edge-uplink…）：不许拿 ONU 顶。
    // 认不出就放行等于「写错字比不写更宽松」，方向反了。
    if declared.is_some() && layer_kind(line).is_none() {
        return Some("本层写了层位但认不出是哪一档（接入/汇聚/核心），宁可按以太网交换机配");
    }
    match effective_layer(&line.label, line.layer.as_deref()) {
        Some("aggregation") | Some("core") => {
            // 声明写接入、名字写汇聚这种自相矛盾的，要把「哪边赢了、该改哪边」讲清楚，
            // 否则客户拿着「按层位或名字判定」这句话没法自纠（round 211 审查）。
            let declared_access = declared
                .map(|d| norm_layer(d) == Some("access"))
                .unwrap_or(false);
            let named_upper = matches!(
                norm_layer(&line.label),
                Some("aggregation") | Some("core")
            );
            if declared_access && named_upper {
                return Some(
                    "层位写的是接入，但名字写的是汇聚/核心，两边打架按更保守的汇聚算——\
                     若这层确实是接入，请把名字改成「接入交换机」再来配",
                );
            }
            Some("本层是汇聚 / 核心层（按层位或名字判定），ONU 只有一个 PON 上联，给不了下游交换机以太上联")
        }
        _ => None,
    }
}

/// 这层不能拿 ONU 顶的原因。空 = 可以顶。
/// round 210 审查：原来只返回 bool，提示只能写一句笼统的「下面还有交换层」，
/// 单层汇聚被拦时那句提示在说谎（客户看到「下面还有交换层」，可这单根本没有）。
fn onu_fill_block_reason(line: &LineSpec, idx: usize, lines: &[LineSpec]) -> Option<&'static str> {
    if line.class.as_deref() != Some("switch") {
        return None;
    }
    // 先判层位：层位就说不该用 ONU 的，别把原因说成「没有 OLT」——
    // 单层汇聚单本来就不该补 OLT，说成缺 OLT 会让人以为补上就行。
    if let Some(why) = onu_layer_block_reason(line) {
        return Some(why);
    }
    let has_olt = lines.iter().any(|l| l.class.as_deref() == Some("olt"));
    let has_splitter = lines.iter().any(|l| l.class.as_deref() == Some("splitter"));
    if !(has_olt && has_splitter) {
        return Some("这单没有 OLT / 分光器，ONU 无处上联");
    }
    // round 211 审查：这一段原来按**行序**判「下面还有交换层」，客户把两行顺序写反，
    // 同一份物理需求就变成另一份方案（实测差 7,730 元，还白配 OLT + 分光器），
    // 提示还会把方向说反。现在按**层位**判：只有存在「比本层更靠下」的交换层才算下游。
    let effective_here = effective_layer(&line.label, line.layer.as_deref());
    let lower_switch = lines.iter().enumerate().any(|(j, l)| {
        if j == idx || !matches!(l.class.as_deref(), Some("switch") | Some("chassis")) {
            return false;
        }
        let other = effective_layer(&l.label, l.layer.as_deref());
        match (effective_here, other) {
            // 两层都判得出：比本层靠下（rank 更小）的才算下游；同档时按行序，谁在后面谁是下联
            (Some(a), Some(b)) => {
                layer_rank(b) < layer_rank(a) || (layer_rank(b) == layer_rank(a) && j > idx)
            }
            // 有一层判不出层位：宁可按「可能有下游」保守处理
            _ => true,
        }
    });
    if lower_switch {
        return Some("本层下面还有交换层，ONU 顶上去下游就没以太上联了");
    }
    let switch_rows = lines
        .iter()
        .filter(|l| matches!(l.class.as_deref(), Some("switch") | Some("chassis")))
        .count();
    // 多层单里说不出是接入层的，一律不许 ONU 顶（D-559 保守口径）。
    if switch_rows > 1 && !matches!(effective_here, Some("access")) {
        return Some("这是多层单，本层没写明是接入层");
    }
    // 硬约束与期望项都算：客户把「上联 2 个万兆」写进 hard 还是 expectation，
    // 物理事实都一样——ONU 的那几个 SFP 口被 PON 上联占住，没有第二个独立万兆上联位。
    // round 200 Q2 实测：只拦 hard 时，写进 expect 的万兆上联会让 ONU 顶上且**一句提示都没有**（侧门）。
    let wants_uplink_ports = line.hard.iter().any(|r| {
        matches!(r.kind, Kind::AtLeast(_))
            && matches!(r.slot.as_str(), "fiber_ports" | "fiber_10g_ports")
    }) || line.expect.iter().any(|e| {
        e.demand > 0.0 && matches!(e.slot.as_str(), "fiber_ports" | "fiber_10g_ports")
    });
    if wants_uplink_ports {
        return Some("本层要求独立光口 / 万兆上联台数，ONU 的光口是 PON 复用口，不算以太上联");
    }
    None
}

fn onu_may_fill_switch(line: &LineSpec, idx: usize, lines: &[LineSpec]) -> bool {
    onu_fill_block_reason(line, idx, lines).is_none()
}

/// 槽位名的人话（结果页只说中文，别把 `wifi_standard` 这种字段名甩给客户）。
fn slot_human(slot: &str) -> String {
    match slot {
        "wifi_standard" | "wifi_gen" => "无线制式".to_string(),
        "copper_ports" | "copper_gige_ports" => "电口数".to_string(),
        "fiber_ports" | "fiber_gige_ports" => "光口数".to_string(),
        "fiber_10g_ports" => "万兆光口数".to_string(),
        "power_max_w" | "poe_budget_w" => "PoE 整机功率".to_string(),
        "poe_ports" | "poe_port_count" => "PoE 口数".to_string(),
        "switching_capacity_gbps" => "交换容量".to_string(),
        "forwarding_rate_mpps" => "包转发率".to_string(),
        "max_terminals" => "带机终端数".to_string(),
        other => crate::selected_constraints::label(other)
            .map(str::to_string)
            .unwrap_or_else(|| other.to_string()),
    }
}

/// 一层候选分流。**证据不足不进方案**：D-105 只说不许当不满足淘汰，
/// 放行会让最便宜、什么数据都没有的机型拿下经济档（实测踩过）。
/// 「这些电口能不能真跑千兆」（round 564，D-721）。
///
/// 背景：`copper_ports` 是千兆 + 百兆的合计（D-514 已把 `copper_gige_ports` 单列）。需求写
/// 「24 口电口」时，26 口里 25 个百兆的机型也算够——案例5 的 13 台千兆 AP 就是这么挂到百兆
/// PoE 交换机下面的，报价单和结果页都看不出来。
///
/// 判据：可用千兆及以上电口 = 千兆电口 + 2.5G 电口 + 复用口 ≥ 需求口数。
/// - 2.5G / 复用口都能跑千兆，**取窄会误杀**（D-514 的注释就是为这条写的）；
/// - 需求自己点名了百兆（`fe_switch`）→ 不判；
/// - 需求已经写了 `copper_gige_ports` → 交给它自己判，不重复；
/// - 三项都缺值 → 不判（缺值不制造假淘汰，R-11）。
fn copper_gig_short(line: &LineSpec, c: &Cand) -> Option<(f64, f64)> {
    if matches!(line.class.as_deref(), Some("fe_switch")) {
        return None;
    }
    // 点名了型号的层整层不判（不只是点名的那台）：停售替换时这一层会用替代表的目标机，
    // 而替代表（substitution_graph）是按「可替代」维护的，不由这条口径重新裁决。
    // 实测 t337：点名的机型已停售、替代表指向的是一台百兆 26 口机，若在这里拦掉，
    // 整层会掉到「框式装配·仅供参考」，比按替代表出还差。
    // 点名层的问题由既有的 [POE_PINNED_NO_POE] / 停售提示通道说出来，不在这里换掉客户的机器。
    if !line.models.is_empty() {
        return None;
    }
    if line.hard.iter().any(|r| r.slot == "copper_gige_ports") {
        return None;
    }
    let need = line.hard.iter().find_map(|r| match (&r.slot[..], &r.kind) {
        ("copper_ports", Kind::AtLeast(v)) if *v > 0.0 => Some(*v),
        _ => None,
    })?;
    // 只有带淘汰权的值算数（E0/E1）；人工补录 E1-s 与 E2/E3 不淘汰人（R-11）。
    let veto = |slot: &str| -> Option<f64> {
        c.facts
            .iter()
            .find(|f| f.slot == slot && matches!(f.grade, ictwb_evidence::Grade::E0 | ictwb_evidence::Grade::E1))
            .and_then(|f| f.value)
    };
    let gige = veto("copper_gige_ports");
    let g25 = veto("copper_2_5g_ports");
    let combo = veto("combo_ports");
    if gige.is_none() && g25.is_none() && combo.is_none() {
        return None;
    }
    let have = gige.unwrap_or(0.0) + g25.unwrap_or(0.0) + combo.unwrap_or(0.0);
    if have + 1e-9 >= need {
        return None;
    }
    Some((need, have))
}

/// 升档的能力单调判据（D-799，R-30 §5 B1）：槽位 / 整机容量 / 带机量三项都不得下降，
/// 且至少一项更大。只按成本位次升档会出现「更贵却更弱」（6 业务槽 → 3 业务槽还贵 163 元）。
/// 一侧没有数据时整项跳过——「不知道」不能用来证明更强，也不能用来凭空否决。
fn chassis_upgrade_is_monotonic(up: &Cand, base: &Cand) -> bool {
    let mut better = false;
    for key in ["card_slots", "switch_capacity_gbps", "onu_access_max"] {
        let (a, b) = (
            up.supply.get(key).copied(),
            base.supply.get(key).copied(),
        );
        match (a, b) {
            (Some(x), Some(y)) => {
                if x + 1e-9 < y {
                    return false;
                }
                if x > y + 1e-9 {
                    better = true;
                }
            }
            _ => {}
        }
    }
    better
}


/// 小交换机 9+1 → 8+2 端口互换容差（只对 ≤10 电口的小接入交换机生效）：
/// 少 1 个电口、多 1 个光口、总口数不减少。用于避免为了凑 9+1 把 8 口机顶成 18 口机。
fn small_switch_port_swap(line: &LineSpec, facts: &[Fact]) -> Option<(f64, f64, f64, f64)> {
    if line.class.as_deref() != Some("switch") {
        return None;
    }
    let val = |slot: &str| -> Option<f64> {
        facts.iter().find(|f| f.slot == slot && f.value.is_some()).and_then(|f| f.value)
    };
    let cu_req = line.hard.iter().find_map(|r| match (&r.slot[..], &r.kind) {
        ("copper_ports", Kind::AtLeast(v)) if *v > 0.0 => Some(*v),
        _ => None,
    })?;
    let fi_req = line.hard.iter().find_map(|r| match (&r.slot[..], &r.kind) {
        ("fiber_ports", Kind::AtLeast(v)) if *v > 0.0 => Some(*v),
        _ => None,
    })?;
    if cu_req > 10.0 || fi_req < 1.0 {
        return None;
    }
    let have_c = val("copper_ports")?;
    let have_f = val("fiber_ports")?;
    if have_c + 1e-9 >= cu_req {
        return None;
    }
    if have_c + 1e-9 < cu_req - 1.0 {
        return None;
    }
    if have_f + 1e-9 < fi_req + 1.0 {
        return None;
    }
    if have_c + have_f + 1e-9 < cu_req + fi_req {
        return None;
    }
    Some((cu_req, have_c, fi_req, have_f))
}

/// 经济 / 均衡档的数值硬指标容差（D-925 补充，2026-12-27 用户明确按成本价判断换型号差异）：
/// - 5% 以内直接接受；
/// - 5%～10% 仅在「换到完全合规型号的成本价高出 >50%」或「库内无完全合规型号」时接受；
/// - 性能档不接收任何数值容差候选。
const HARD_TOL_BASE: f64 = 0.05;
const HARD_TOL_EXTENDED: f64 = 0.10;
const HARD_TOL_COST_GAP: f64 = 0.50;

#[derive(Debug, Clone)]
struct HardDeviation {
    slot: String,
    need: f64,
    have: f64,
    pct: f64,
    at_most: bool,
}

fn tolerance_fact_value(c: &Cand, slot: &str, at_most: bool) -> Option<f64> {
    let mut best: Option<f64> = None;
    for f in &c.facts {
        if f.slot != slot || !matches!(f.effective_grade(), ictwb_evidence::Grade::E0 | ictwb_evidence::Grade::E1) {
            continue;
        }
        let Some(v) = f.value else { continue };
        best = Some(match best {
            None => v,
            Some(cur) if at_most => cur.max(v),
            Some(cur) => cur.min(v),
        });
    }
    best
}

fn numeric_deviation_of(r: &Requirement, c: &Cand) -> Option<HardDeviation> {
    match &r.kind {
        Kind::AtLeast(need) if *need > 0.0 => {
            let have = tolerance_fact_value(c, &r.slot, false)?;
            if have + 1e-9 < *need {
                Some(HardDeviation {
                    slot: r.slot.clone(),
                    need: *need,
                    have,
                    pct: (*need - have) / *need,
                    at_most: false,
                })
            } else {
                None
            }
        }
        Kind::AtMost(limit) if *limit > 0.0 => {
            let have = tolerance_fact_value(c, &r.slot, true)?;
            if have > *limit + 1e-9 {
                Some(HardDeviation {
                    slot: r.slot.clone(),
                    need: *limit,
                    have,
                    pct: (have - *limit) / *limit,
                    at_most: true,
                })
            } else {
                None
            }
        }
        _ => None,
    }
}

/// 数值硬指标偏离清单；9+1→8+2 端口互换单独记账，不重复算作通用端口偏离。
fn numeric_deviations(line: &LineSpec, c: &Cand) -> Vec<HardDeviation> {
    let swap = small_switch_port_swap(line, &c.facts);
    line.hard
        .iter()
        .filter_map(|r| {
            if r.slot == "copper_ports" && swap.is_some() {
                return None;
            }
            numeric_deviation_of(r, c)
        })
        .collect()
}

fn tolerance_class_matches(line: &LineSpec, c: &Cand) -> bool {
    match (&line.class, c.cls.as_deref()) {
        (None, _) => true,
        (Some(want), Some(have)) => {
            have == want || (c.is_optical() && family_cls_equivalent(want, have))
        }
        _ => false,
    }
}

/// 完全合规（原硬约束全部满足）的最低成本价，作为「换型号成本差异」的成本价基准。
fn min_strict_compliant_cost<'a, I>(line: &LineSpec, cands: I) -> f64
where
    I: IntoIterator<Item = &'a Cand>,
{
    cands
        .into_iter()
        .filter(|c| {
            tolerance_class_matches(line, c)
                && copper_gig_short(line, c).is_none()
                && judge_all(&line.hard, &c.facts).is_clean()
        })
        .map(|c| c.cost)
        .filter(|c| c.is_finite() && *c > 0.0)
        .fold(f64::INFINITY, f64::min)
}

fn tolerance_ceiling(c: &Cand, min_strict_cost: f64) -> f64 {
    if c.cost.is_finite() && c.cost > 0.0 {
        if !min_strict_cost.is_finite()
            || min_strict_cost > c.cost * (1.0 + HARD_TOL_COST_GAP) + 1e-9
        {
            return HARD_TOL_EXTENDED;
        }
    }
    HARD_TOL_BASE
}

/// 为了把容差候选放进候选池，按容差临时放宽判定用硬约束；原 hard 保留给偏离说明。
fn relaxed_hard_for_tolerance(line: &LineSpec, c: &Cand, min_strict_cost: f64) -> Vec<Requirement> {
    let facts = &c.facts;
    let mut reqs = line.hard.clone();
    let swap = small_switch_port_swap(line, facts);
    if let Some((_, have_c, _, _)) = swap {
        for r in &mut reqs {
            if r.slot == "copper_ports" {
                if let Kind::AtLeast(need) = r.kind {
                    if have_c + 1e-9 < need {
                        r.kind = Kind::AtLeast(have_c);
                    }
                }
            }
        }
    }
    let ceiling = tolerance_ceiling(c, min_strict_cost);
    for r in &mut reqs {
        if r.slot == "copper_ports" && swap.is_some() {
            continue;
        }
        let Some(dev) = numeric_deviation_of(r, c) else { continue };
        if dev.pct > ceiling + 1e-9 {
            continue;
        }
        match &mut r.kind {
            Kind::AtLeast(_) => r.kind = Kind::AtLeast(dev.have),
            Kind::AtMost(_) => r.kind = Kind::AtMost(dev.have),
            _ => {}
        }
    }
    reqs
}

/// 所选机型触发容差时，在方案行备注（并随导出「偏离说明」列）写清偏离幅度与放宽依据。
fn hard_tolerance_deviation_note(line: &LineSpec, c: &Cand, min_strict_cost: f64) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    let mut reasons: Vec<String> = Vec::new();
    let cu_need = line.hard.iter().find_map(|r| match (&r.slot[..], &r.kind) {
        ("copper_ports", Kind::AtLeast(v)) if *v > 0.0 => Some(*v),
        _ => None,
    });
    let fi_need = line.hard.iter().find_map(|r| match (&r.slot[..], &r.kind) {
        ("fiber_ports", Kind::AtLeast(v)) if *v > 0.0 => Some(*v),
        _ => None,
    });
    if let (Some(cn), Some(fn_)) = (cu_need, fi_need) {
        if cn <= 10.0 {
            let have_c = c.supply.get("copper_ports").copied().unwrap_or(0.0);
            let have_f = c.supply.get("fiber_ports").copied().unwrap_or(0.0);
            if have_c > 0.0 && have_c + 1e-9 < cn && have_c + 1e-9 >= cn - 1.0
                && have_f + 1e-9 >= fn_ + 1.0
            {
                let cu_gap = cn - have_c;
                let fi_extra = have_f - fn_;
                parts.push(format!(
                    "电口少{:.0}个（实配{:.0}，清单要求{:.0}，少{:.1}%）",
                    cu_gap, have_c, cn, cu_gap / cn * 100.0
                ));
                parts.push(format!(
                    "光口多{:.0}个（实配{:.0}，清单要求{:.0}，多{:.1}%）",
                    fi_extra, have_f, fn_, fi_extra / fn_ * 100.0
                ));
                reasons.push("9+1→8+2 端口互换".to_string());
            }
        }
    }
    let devs = numeric_deviations(line, c);
    for d in &devs {
        let pct = d.pct * 100.0;
        if d.slot == "poe_budget_w" && !d.at_most {
            parts.push(format!(
                "PoE总功率少{:.0}W（实配{:.0}W，清单要求{:.0}W，少{:.1}%）",
                d.need - d.have, d.have, d.need, pct
            ));
        } else if d.at_most {
            parts.push(format!(
                "{}多{:.0}（实配{:.0}，清单上限{:.0}，多{:.1}%）",
                slot_human(&d.slot), d.have - d.need, d.have, d.need, pct
            ));
        } else {
            parts.push(format!(
                "{}少{:.0}（实配{:.0}，清单要求{:.0}，少{:.1}%）",
                slot_human(&d.slot), d.need - d.have, d.have, d.need, pct
            ));
        }
    }
    if !devs.is_empty() {
        let max_pct = devs.iter().map(|d| d.pct).fold(0.0_f64, f64::max);
        let ceiling = tolerance_ceiling(c, min_strict_cost);
        if max_pct > HARD_TOL_BASE + 1e-9 && ceiling >= HARD_TOL_EXTENDED - 1e-9 {
            let basis = if min_strict_cost.is_finite() && c.cost > 0.0 {
                format!(
                    "合规替代成本价高 {:.0}%（{:.0} → {:.0} 元）",
                    (min_strict_cost - c.cost) / c.cost * 100.0,
                    c.cost,
                    min_strict_cost
                )
            } else {
                "库内无完全合规型号可比".to_string()
            };
            reasons.push(format!(
                "经济 / 均衡档：5% 内直接接受；换型号成本价差 >50% 放宽到 10%（本行 {}）",
                basis
            ));
        } else {
            reasons.push("经济 / 均衡档 5% 以内直接接受".to_string());
        }
    }
    if parts.is_empty() {
        return None;
    }
    let why = if reasons.is_empty() {
        "数值硬指标容差".to_string()
    } else {
        reasons.join("；")
    };
    Some(format!(
        "[偏离] 硬指标容差：{}——已按容差放行（{}），需人工确认",
        parts.join("；"),
        why
    ))
}

/// 三档对数值容差候选的准入：只有经济 / 均衡档接收，性能档必须原硬约束全满足。
fn tier_accepts_candidate(tier: Tier, line: &LineSpec, c: &Cand) -> bool {
    tier != Tier::Performance || numeric_deviations(line, c).is_empty()
}

pub fn triage(line: &LineSpec, cands: &[Cand]) -> Triage {
    let mut ok = Vec::new();
    let mut unsure = Vec::new();
    let mut blocked = 0;
    let min_strict_cost = min_strict_compliant_cost(line, cands.iter());
    for c in cands {
        // 品类先判：端口对得上但东西不对，比参数差一点更难被发现
        let mut class_note = None;
        if let Some(want) = &line.class {
            match c.cls.as_deref() {
                Some(have) if have == want => {}
                // D-549：全光族的等价品类（ONU 顶"接入交换机"、光 AP 顶"无线 AP"）。
                // 只对光族候选开口；以太网单的池里没有光族整机，这条不会误放。
                Some(have) if c.is_optical() && family_cls_equivalent(want, have) => {}
                Some(have) => {
                    blocked += 1;
                    let _ = have;
                    continue;
                }
                None => class_note = Some(format!("品类未定（需求要 {}）", cls_label(want))),
            }
        }
        // D-528（用户 2026-12-09 定「万兆口插千兆模块降速顶千兆光，算，交付页标注」）：
        // 高速口向下兼容，按 40G → 万兆 → 千兆 三级补缺口，只补缺口、不重复占用：
        //   ① 万兆不够时，富余 40G 拆 4×10G（整口拆，多出来的闲置）；
        //   ② 千兆不够时，先用满足万兆要求后的富余万兆口顶；
        //   ③ 还不够，再从富余 40G 拆一组出来顶千兆。
        // 官网写「千兆SFP光口 0」不等于接不了千兆——是没写，不是没有。但这是降速使用，
        // 占用的是高速口，必须把被顶上的数量带出去（supply: gig_via_10g / gig_via_40g），
        // 结果页据此标注，不许静默。
        let mut facts = c.facts.clone();
        let mut gig_via_10g = 0.0f64;
        let mut gig_via_40g = 0.0f64;
        {
            let need_of = |slot: &str| {
                line.hard.iter().find(|r| r.slot == slot).and_then(|r| match r.kind {
                    Kind::AtLeast(v) => Some(v),
                    _ => None,
                })
            };
            let fact_of = |facts: &[ictwb_match::Fact], slot: &str| -> Option<f64> {
                facts.iter().find(|f| f.slot == slot).and_then(|f| f.value)
            };
            let need1 = need_of("fiber_ports");
            let need10 = need_of("fiber_10g_ports");
            if need1.is_some() || need10.is_some() {
                let mut have40 = fact_of(&facts, "fiber_40g_ports").unwrap_or(0.0);
                let need40 = need_of("fiber_40g_ports").unwrap_or(0.0);
                let mut have10 = fact_of(&facts, "fiber_10g_ports").unwrap_or(0.0);
                let mut have1 = fact_of(&facts, "fiber_ports").unwrap_or(0.0);

                // ① 40G 拆 10G 补万兆缺口
                if let Some(n10) = need10 {
                    if have10 + 1e-9 < n10 {
                        let short = n10 - have10;
                        let spare40 = (have40 - need40).max(0.0);
                        let use40 = (short / 4.0).ceil().min(spare40);
                        if use40 > 0.0 {
                            let add = (use40 * 4.0).min(short);
                            have10 += add;
                            have40 -= use40;
                        }
                    }
                }
                // ② 富余万兆顶千兆
                if let Some(n1) = need1 {
                    if have1 + 1e-9 < n1 {
                        let spare10 = (have10 - need10.unwrap_or(0.0)).max(0.0);
                        let add = (n1 - have1).min(spare10);
                        if add > 0.0 {
                            have1 += add;
                            gig_via_10g = add;
                        }
                    }
                    // ③ 千兆还缺，再从富余 40G 拆整口（一口出 4 个 10G）
                    while have1 + 1e-9 < n1 && have40 - need40 >= 1.0 {
                        have40 -= 1.0;
                        let add = (n1 - have1).min(4.0);
                        have1 += add;
                        gig_via_40g += add;
                    }
                }

                for f in facts.iter_mut() {
                    match f.slot.as_str() {
                        "fiber_40g_ports" => f.value = Some(have40),
                        "fiber_10g_ports" => f.value = Some(have10),
                        "fiber_ports" => f.value = Some(have1),
                        _ => {}
                    }
                }
            }
        }
        // D-538（2026-12-09 用户拍板「直接淘汰，不进方案」）：需求要 PoE 供电时，
        // 型号必须写得出 PoE 总功率。只判「支持 PoE」（poe=1）不够——整网预算算的是
        // `poe_budget_w`，缺这一项会让整单判 POWER_UNKNOWN（不可交付），
        // 等于先选中一台、再交出一份带不动的方案。缺功率的候选在这里直接淘汰。
        if line.need_poe_budget {
            // 供电侧：会 PoE 但没写总功率 → 整网预算算不出 → 淘汰。
            // **判据必须是 `poe > 0`，不能是「有这个键」**（round 188 P2）：库里明确「不带 PoE」的
            // 交换机也会写 `poe=0`，用 contains_key 就会把不碰 PoE 的机型当「缺预算」误杀。
            // round 339：结果页那句「这行带不带 PoE」用 `has_poe_supply`（poe>0 或写了预算即为真），
            // 与本条淘汰判据同一把尺子的前半段——这里多判一层「有 poe 却没预算」，是淘汰的专属条件。
            if c.supply.get("poe").copied().unwrap_or(0.0) > 0.0
                && c.supply.get("poe_budget_w").copied().unwrap_or(0.0) <= 0.0
            {
                blocked += 1;
                continue;
            }
            // 接法不匹配（D-543）：上联是**分光口**的 AP 是光 AP（PON 侧），
            // 它需要分光器/ONU 上联 + 本地 DC 电源，不能挂在 PoE 交换机下走网线。
            // 本单要的是「AP 挂在 PoE 交换机下面」，这类机型即使参数齐全也接不上，
            // 属形态/接法层面的不符（第 1 优先级），必须判死，不能靠「参数不缺」混过去。
            // round 189 P1-2：只按「上联是分光口」判死会误杀**网线/光纤双模机**——
            // 实测那台双模 AP 官网写「PoE 受电接口数量 = 1」「受电类型含 PoE/PoE+」，
            // 它光纤能上、网线也能上，挂在 PoE 交换机下是合法接法。
            // 所以判死要两个条件同时成立：上联是分光口 **且** 没有 PoE 受电口。
            if matches!(c.cls.as_deref(), Some("ap"))
                && c.supply.get("uplink_split").copied().unwrap_or(0.0) > 0.0
                && c.supply.get("poe_in_ports").copied().unwrap_or(0.0) <= 0.0
            {
                blocked += 1;
                continue;
            }
            // 受电侧（AP / 摄像头）：**受电功率与整机最大功耗同义不同名**（D-541，
            // 用户 2026-12-09 口头纠正）。官网写受电标准就用它，没写就用整机最大功耗，
            // 两者都取不到才算「真不知道」，此时才淘汰（整网需求算不出，会判 POWER_UNKNOWN）。
            if matches!(c.cls.as_deref(), Some("ap") | Some("camera"))
                && pd_watts(&c.supply).is_none()
            {
                blocked += 1;
                continue;
            }
        }
        // round 564（D-721）：需求写「N 个电口」、没点名百兆 → 这 N 个口要能跑千兆。
        // `copper_ports` 是「千兆 + 百兆」合计：案例5 的 26 口 PoE 交换机里 25 个是百兆，
        // 照样算「够 24 口」，13 台千兆 AP 挂在它下面全部跑 100M——清单看不出、报价单也看不出。
        let port_swap_tol = small_switch_port_swap(line, &facts);
        if let Some((need, have)) = copper_gig_short(line, c) {
            if port_swap_tol.is_none() {
                blocked += 1;
                let _ = (need, have);
                continue;
            }
        }
        let relaxed_hard = relaxed_hard_for_tolerance(line, c, min_strict_cost);
        let j = judge_all(&relaxed_hard, &facts);
        if j.is_blocked() {
            blocked += 1;
            continue;
        }
        let mut notes: Vec<String> =
            j.needs_review.iter().map(|(s, u)| format!("{}: {}", slot_human(s), describe(u))).collect();
        if let Some(n) = class_note {
            notes.push(n);
        }
        let mut cc = c.clone();
        if gig_via_10g > 0.0 {
            cc.supply.insert("gig_via_10g".to_string(), gig_via_10g);
        }
        if gig_via_40g > 0.0 {
            cc.supply.insert("gig_via_40g".to_string(), gig_via_40g);
        }
        if notes.is_empty() {
            ok.push(cc);
        } else {
            unsure.push((cc, notes));
        }
    }
    Triage { ok, unsure, blocked }
}

pub struct Scored {
    pub cand: Cand,
    pub score: f64,
    pub headroom: Option<f64>,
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

/// D-520：口数倍数。接入层的电口 / PoE 口给到需求的 2 倍以上，就是「大马拉小车」——
/// 口数用不上、还更贵，本层没有更贴合的机型时才允许用它。
/// 只看 `copper_ports` 与 `poe`：上联光口留富余是合理的，不能按同一把尺子卡。
/// D-585（原 D-520，2026-12-12 用户拍板）：超配线 1.5 倍。
/// 单测要能验到「谓词本身」，所以把阈值和判定提出来，别只测比值。
const PORT_OVER_MAX: f64 = 1.5;

/// round 437（P3-436-2 的返工）：把「超配线」从内联闭包提成可测函数。
///
/// **它不是淘汰线，是排序分区**：贴合的先排、超配的垫后；只要贴合组非空，
/// 超配机永远选不到（哪怕它更便宜）。这是 433 那 4 台「不出现」的真实机理——
/// 不是被拒之门外，而是排到了贴合组后面。把这层说成「进不了池」会误导下一轮
/// （以为有条淘汰规则，去找却找不到）。
/// round 438（P3-437-3）：超配不是淘汰，但**选中了就必须说**。
/// D-585 把 1.5 倍收线的本意是「别无声多花钱」；现在超配机在贴合组为空时会上场，
/// 客户看到一台 48 口机顶 26 口需求，却一个字不提——回到老毛病。
/// 返回 Some 时 caller 必须打出来，别当备注藏。
pub fn port_over_note(line: &LineSpec, c: &Cand) -> Option<String> {
    let need = line
        .hard
        .iter()
        .filter_map(|r| match r.kind {
            Kind::AtLeast(v) if r.slot == "copper_ports" || r.slot == "copper_gige_ports" => Some((r.slot.clone(), v)),
            _ => None,
        })
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))?;
    // 槽位名两边都有：需求写「千兆电口」，机型可能只登记了 `copper_ports`（电口总数）。
    // 取不到同名就退回电口总数，别因为命名不同就当「没口」而静默。
    let have = c
        .supply
        .get(&need.0)
        .copied()
        .or_else(|| c.supply.get("copper_ports").copied())
        .unwrap_or(0.0);
    if have <= 0.0 || need.1 <= 0.0 {
        return None;
    }
    let ratio = have / need.1;
    if ratio <= PORT_OVER_MAX + 1e-9 {
        return None;
    }
    // round 439（P3-438-3）：比值只说明「不贴合」，不说明「值得唠叨」。
    // 2 口需求配 5 口机也是 2.5 倍，喊「多花的钱在这里」纯噪音——加绝对门槛：
    // 多出 8 口以上才报（小单、几口之差不值得占客户注意力）。
    if have - need.1 < 8.0 {
        return None;
    }
    Some(format!(
        "这层要 {:.0} 个{}，选的是 {} 个口的机型（{:.2} 倍，超过 {:.1} 倍贴合线，多 {:.0} 个口）——更贴合的档位这次没进候选（可能缺参或不满足其他条件），钱多花在这里",
        need.1,
        if need.0 == "copper_gige_ports" { "千兆电口" } else { "电口" },
        have,
        ratio,
        PORT_OVER_MAX,
        have - need.1
    ))
}

pub fn order_by_port_fit<'a>(group: Vec<&'a Scored>, line: &LineSpec) -> Vec<&'a Scored> {
    let (fit, over): (Vec<&Scored>, Vec<&Scored>) =
        group.into_iter().partition(|s| port_fits(line, &s.cand));
    if fit.is_empty() || over.is_empty() {
        return if fit.is_empty() { over } else { fit };
    }
    fit.into_iter().chain(over).collect()
}

fn port_fits(line: &LineSpec, c: &Cand) -> bool {
    port_over_ratio(line, c) <= PORT_OVER_MAX
}

fn port_over_ratio(line: &LineSpec, c: &Cand) -> f64 {
    let mut worst = 0.0_f64;
    let (mut cu_need, mut fi_need) = (0.0_f64, 0.0_f64);
    for r in &line.hard {
        let need = match r.kind {
            ictwb_match::Kind::AtLeast(n) => n,
            _ => continue,
        };
        if need <= 0.0 {
            continue;
        }
        match r.slot.as_str() {
            "copper_ports" => {
                cu_need = need;
                if let Some(have) = c.supply.get(&r.slot) {
                    worst = worst.max(have / need);
                }
            }
            "poe" => {
                // 需求写 poe>=1 只是「要带 PoE 供电」能力门槛，不是口数配比；
                // 用 have/1 会把每台 PoE 机都算成超配，必须只在明确要多个 PoE 口时才算倍数。
                if need > 1.0 {
                    if let Some(have) = c.supply.get(&r.slot) {
                        worst = worst.max(have / need);
                    }
                }
            }
            "fiber_ports" => fi_need = need,
            _ => {}
        }
    }
    // D-521（round 180）：只看电口会让「8 电 + 28 光」的机器冒充贴合——
    // 它电口一个不多、光口堆一堆，案例 1 因此多花 7,230。总端口也要算一笔：
    // 「电口 + 光口」的合计对需求的合计，超过 2 倍一样算超配。
    // 拿不到端口值（机框装配产物没有 fiber 行）就跳过，宁可漏判也不误伤。
    let need_all = cu_need + fi_need;
    if need_all > 0.0 {
        if let (Some(cu_have), Some(fi_have)) =
            (c.supply.get("copper_ports"), c.supply.get("fiber_ports"))
        {
            worst = worst.max((cu_have + fi_have) / need_all);
        }
    }
    worst
}

/// 需求没写任何「希望更好」的项时，性能档拿什么比？
///
/// 原来富余度只看 `expect`（软期望），`expect` 为空就返回 None，于是三档的
/// 排序键退化成「综合分 → 型号名」，性能档和经济档必然同一台——案例10 三档
/// 一模一样就是这个原因，不是数据不够，是没东西可比。
///
/// 现在用**硬约束的富余**兜底：需求写「48 口 + 4 万兆」，一台 48 口 4 万兆是
/// 1.0 倍，一台 48 口 6 万兆是 1.5 倍——后者更宽裕，性能档该选它。
/// 封顶仍在 `core/tier` 的 HEADROOM_CAP 里控制，这里只负责算出比值。
fn headroom_from_hard(hard: &[ictwb_match::Requirement], supply: &Supply) -> Option<f64> {
    let mut best: Option<f64> = None;
    for r in hard {
        if let ictwb_match::Kind::AtLeast(need) = r.kind {
            if need <= 0.0 {
                continue;
            }
            let Some(s) = supply.get(&r.slot) else { continue };
            let ratio = *s / need;
            // 取**最大**的一项，不是最小：需求写「48 口 + 4 万兆」时，口数所有候选都刚好够（1.0），
            // 真正拉开差距的是**万兆口数**（4 个 → 1.0，6 个 → 1.5）。取最小会被 1.0 淹掉。
            //
            // 两条边界（都是实测撞出来的）：
            // · **主口数超 1.5 倍 = 大材小用，记 0 分**：24 口需求配 48 口机（2.0 倍），
            //   若只封到 1.0，性能档照样拿 48 口顶 24 口——实测多花 2.6 万，只换来一个用不上的万兆口。
            //   记 0 分让它排在同口数候选后面；库里只剩大口机时仍能选出来（并列看综合分）。
            // · 其它项超 1.5 倍归 1.0：万兆口 6 个对 4 个是 1.5 倍，属于合理余量，不该再往上加价。
            // 主口数超 1.5 倍是**一票否决**，不能靠别的项（比如多两个万兆口）把它顶回来：
            // 24 口需求配 48 口机，多出来的口用不上，多花的钱是实打实的。
            if r.slot == "copper_ports" && ratio > 1.5 {
                return Some(0.0);
            }
            let h = if ratio > 1.5 { 1.0 } else { ratio };
            best = Some(best.map_or(h, |m: f64| m.max(h)));
        }
    }
    best
}

/// 从库里读生效中的规则（D-441）。需求 JSON 里显式带 `rules` 时以需求为准——
/// 那是这一次性的临时调整，不该被库里的长期规则覆盖掉。
pub fn load_rules(db: &ictwb_db::Db) -> Vec<(String, String)> {
    let conn = db.connection();
    let mut stmt = conn
        .prepare("SELECT rule_id, text FROM rule WHERE enabled = 1 AND status = 'active' ORDER BY rule_id")
        .expect("读 rule");
    stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .expect("query")
        .filter_map(Result::ok)
        .collect()
}

/// 需求里点名的型号：`models: ["X","Y"]` 或单个 `model: "X"` 两种写法都认。
fn models_for(v: &serde_json::Value) -> Vec<String> {
    if let Some(arr) = v.get("models").and_then(|x| x.as_array()) {
        return arr.iter().filter_map(|m| m.as_str()).map(String::from).collect();
    }
    v.get("model")
        .and_then(|x| x.as_str())
        .map(|m| vec![m.to_string()])
        .unwrap_or_default()
}

/// 给一层的合规候选打分（只排不淘汰）。
pub fn score_line(line: &LineSpec, ok: &[Cand], cfg: &ictwb_scoring::Config) -> Vec<Scored> {
    let mut v: Vec<Scored> = ok
        .iter()
        .map(|c| {
            let inp = Input {
                expect: &line.expect,
                supply: &c.supply,
                grade: c.grade,
                alt_cost: 0.0,
                weak_match: 0.0,
            };
            let Score { total, .. } = ictwb_scoring::score(&inp, cfg);
            // 软期望优先；需求没写软期望时用硬约束富余兜底（否则性能档无从比较）
            let hr = headroom(&line.expect, &c.supply)
                .or_else(|| headroom_from_hard(&line.hard, &c.supply));
            Scored { cand: c.clone(), score: total, headroom: hr }
        })
        .collect();
    v.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.cand.sku.cmp(&b.cand.sku))
    });
    v
}

/// 按某档的排序键取本层第一名。
/// 经济档的「售价护栏」容差（D-529，用户 2026-12-09 拍板）。
///
/// 事情起因：经济档只看成本，会挑到「成本 1,598 / 报价 8,000」而不是「成本 1,672 / 报价 6,688」，
/// 成本确实低了 4.4%，但客户看到的经济档比均衡档还贵——经济档在最贵的位置，没法解释。
///
/// 口径：**成本仍是主键**（成本高出 5% 以上的候选直接不参与），在容差内改按**报价**取最低。
/// 成本优先没有被推翻，只是在「成本几乎一样」的那一小撮候选里，选客户实付低的那个。
/// D-533（round 185 P1）：容差从 `config/weights.json` 的 `tolerance.economy_cost_tolerance` 读，
/// **代码里不再有魔法数**。0.05 只是配置初值，未经第一性原理校准；改值走 D-117 + 决策编号。
pub fn economy_cost_tolerance(cfg: &Config) -> f64 {
    cfg.tolerance.economy_cost_tolerance
}

/// 受电功率（D-541，用户 2026-12-09 口头纠正）：
/// **AP 不存在「缺受电功率」**——官网没给受电标准时，「整机最大功耗」就是它，同义不同名。
/// 取 `poe_in_w`（受电标准换算），取不到回落 `power_max_w`（整机最大功耗）；
/// 两者都取不到才算「真的不知道」，此时才允许判不可知。
/// 只对受电设备（AP / 摄像头）有意义：交换机的 `power_max_w` 是它自己耗多少电，不是受电需求。
pub fn pd_watts(supply: &Supply) -> Option<f64> {
    // 顺序很重要（D-543）：**整机最大功耗优先**，它是设备实际能吃到多少电；
    // `poe_in_w` 是「受电标准」换算出的上限（af=15.4 / at=30），拿它当需求会系统性高估
    // （实测：一台 7.5 W 的 AP 会被按 15.4 W 记账，预算平白多一倍）。
    // 只有官网没写整机功耗时，才退到标准上限兜底。
    supply
        .get("power_max_w")
        .copied()
        .filter(|w| *w > 0.0)
        .or_else(|| supply.get("poe_in_w").copied().filter(|w| *w > 0.0))
}

/// 排序用的「成本」。**成本缺失时不许拿售价顶**（round 187 抓到 `COALESCE(cost, price)`）：
/// 售价顶成本等于让报价混进成本口径，和 R-32 / D-257 / D-343 直接冲突，而且静默无痕。
/// 缺成本返回 `INFINITY`——经济档的 `within_cost_cap` 会把它判到带外排最后，
/// 效果是「成本不知道就不许当经济档首选」，而不是「用报价假装便宜」。
fn eff_cost(c: &Cand) -> f64 {
    if c.cost > 0.0 { c.cost } else { f64::INFINITY }
}

/// 经济档：成本容差内取报价最低。返回 `None` 表示没有落在容差内的候选（交给正常排序）。
/// 成本是否落在容差带内。**含等号**：正好高出容差比例仍算在内。
///
/// round 186 P3 说「边界单测走不到判定」。抽成函数后，过滤与排序都走这一处，
/// 测试可以直接钉边界，而不是只断言一个和代码无关的算式。
pub(crate) fn within_cost_cap(cost: f64, min_cost: f64, tol: f64) -> bool {
    cost > 0.0 && cost <= min_cost * (1.0 + tol)
}

/// 经济档排序（D-540，用户 2026-12-09 拍板「恢复容差本意」）：
/// **容差带内按综合分降序挑更贴合的机型**（分数相同再按成本升序），带外按成本升序垫后。
/// 报价（price）不参与任何比较——R-32 / D-257 / D-343 三条红线原样成立，
/// 所以「按分数挑」不会把贵的报价挑出来，只会把**同样成本带里更贴合需求**的挑出来。
/// 容差取 0 时退化为纯成本升序（即 D-534 的行为），可作证伪对照。
fn sort_economy(ordered: &mut [&Scored], tol: f64) {
    let min_cost = ordered
        .iter()
        .map(|s| eff_cost(&s.cand))
        .filter(|c| *c > 0.0)
        .fold(f64::INFINITY, f64::min);
    if !min_cost.is_finite() {
        return;
    }
    ordered.sort_by(|a, b| {
        let over_a = !within_cost_cap(eff_cost(&a.cand), min_cost, tol);
        let over_b = !within_cost_cap(eff_cost(&b.cand), min_cost, tol);
        over_a
            .cmp(&over_b)
            .then_with(|| b.score.total_cmp(&a.score))
            .then_with(|| eff_cost(&a.cand).total_cmp(&eff_cost(&b.cand)))
    });
}

/// 经济档单点挑选（`pick_top` 用）。与整单路径共用 `sort_economy`，避免两处规则分叉。
fn pick_economy_guarded(scored: &[Scored], tol: f64) -> Option<&Scored> {
    let min_cost = scored
        .iter()
        .map(|s| eff_cost(&s.cand))
        .filter(|c| *c > 0.0)
        .fold(f64::INFINITY, f64::min);
    if !min_cost.is_finite() {
        return None;
    }
    let mut v: Vec<&Scored> = scored.iter().collect();
    sort_economy(&mut v, tol);
    v.first().copied()
}

pub fn pick_top(tier: Tier, scored: &[Scored]) -> Option<&Scored> {
    pick_top_with(tier, scored, economy_cost_tolerance(&Config::default()))
}

/// 带容差参数的版本：正式路径一律走这个（容差来自加载进来的 config，不是默认值）。
pub fn pick_top_with(tier: Tier, scored: &[Scored], tol: f64) -> Option<&Scored> {
    // D-529：经济档先按售价护栏挑一次；挑不出来（例如成本全为 0 的脏数据）再走正常排序。
    if tier == Tier::Economy {
        if let Some(s) = pick_economy_guarded(scored, tol) {
            return Some(s);
        }
    }
    scored.iter().min_by(|a, b| {
        let pa = Pick::new(&a.cand.sku, a.score, a.cand.price, a.cand.cost, a.headroom);
        let pb = Pick::new(&b.cand.sku, b.score, b.cand.price, b.cand.cost, b.headroom);
        compare(tier, &pa, &pb)
    })
}

/// 一套方案里的一行。
pub struct PlanRow {
    pub label: String,
    /// D-569：层位原样带过来（可选）。孤立汇聚 / 让位判据都按它判，不再只看名字。
    pub layer: Option<String>,
    pub qty: u32,
    pub cand: Cand,
    pub score: f64,
    pub headroom: Option<f64>,
    /// 替代说明（点名型号被换掉 / 有可替代型号未换）。空表示没发生替代。
    /// **这是给人看的文案，不许当判据**（round 344）。
    pub note: Option<String>,
    /// 替代表自动替换的目标型号（`pointed → to`）。`Some` = 这行真发生了自动替换。
    /// round 344（收 review 341 P3-341-1）：原来下游靠 `note` 里「按替代表换为」这几个字
    /// 反推，改一个字就静默失效；现在把事件本身挂在行上，文案随便改。
    pub sub_to: Option<String>,
    /// 这行是引擎自动补的（网关 / 无线控制器 / 完善需求推导出来的层）。
    /// 界面据此决定是否展示「自动补层」说明与删除入口，不靠解析层名里的中文括号。
    pub auto_added: bool,
}

/// 这行有没有真的「按替代表换成实选的那台」。
///
/// 只看结构化事件与实选型号是否同一台——不看 `note` 里的中文字，也不靠「名字不等」反推。
/// 装配产物（机箱+板卡）的 sku 不是替代表目标，因此天然为 false。
pub fn row_substituted(row: &PlanRow) -> bool {
    row.sub_to
        .as_deref()
        .map_or(false, |t| t.eq_ignore_ascii_case(&row.cand.sku))
}

/// 这行点名里有没有命中「替代表自动替换」；有就返回 (原型号, 目标型号)。
pub fn substitution_event(
    line: &LineSpec,
    subs: &BTreeMap<String, Vec<Sub>>,
) -> Option<(String, String)> {
    for m in &line.models {
        if let Some(sub) = auto_sub_for(m, subs) {
            // round 345（收 review 344 建议②）：目标与原名是同一台就不算「替换事件」。
            // 今天库里没有这种记录（自替换 0 条），但语义先钉死：换成自己不叫换过。
            if !same_model(m, &sub.to) {
                return Some((m.clone(), sub.to.clone()));
            }
        }
    }
    None
}

/// 两个型号名是不是同一台：只吃掉大小写与空白差异（与点名校验同一口径）。
fn same_model(a: &str, b: &str) -> bool {
    let norm = |s: &str| s.split_whitespace().collect::<String>().to_uppercase();
    norm(a) == norm(b)
}

/// 取某型号的自动替代记录（`scope = auto` 优先，其次第一条）。唯一来源：
/// `layer_pool` 与实际替换事件都调它，别处不要再各写一遍匹配。
fn auto_sub_for<'a>(model: &str, subs: &'a BTreeMap<String, Vec<Sub>>) -> Option<&'a Sub> {
    subs.get(&model.to_ascii_uppercase())
        .and_then(|v| v.iter().find(|s| s.scope == "auto"))
}

/// 全局自动替换：候选池里任何被标记为「自动替换」的原型号都不允许再被引擎输出，
/// 只能换成替代型号的候选再参与后续筛选/打分。
///
/// 规则（用户 2026-12-19）：
/// - 原型号有 `scope = auto` 的替代记录 → 从候选池中移除原型号，改用目标型号候选；
/// - 目标型号本身也配置了自动替换时继续跟到最终目标（防止链式替换后漏出中间型号）；
/// - 出现循环或目标型号不在候选池时，原型号直接剔除（绝不退回输出原型号）；
/// - `scope = ask`（仅做提示）不在此处替换，保持原行为。
fn apply_auto_substitutions(cands: &[Cand], subs: &BTreeMap<String, Vec<Sub>>) -> Vec<Cand> {
    let mut out: Vec<Cand> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for c in cands {
        let mut current: Option<&Cand> = Some(c);
        let mut visited: BTreeSet<String> = BTreeSet::new();
        while let Some(cur) = current {
            let key = cur.sku.to_ascii_uppercase();
            if !visited.insert(key.clone()) {
                // 循环替代：不输出任何一台原型号 / 中间型号
                current = None;
                break;
            }
            if let Some(sub) = auto_sub_for(&cur.sku, subs) {
                if !same_model(&cur.sku, &sub.to) {
                    current = cands
                        .iter()
                        .find(|x| x.sku.eq_ignore_ascii_case(&sub.to));
                    continue;
                }
            }
            if seen.insert(key) {
                out.push(cur.clone());
            }
            break;
        }
    }
    out
}

/// 一套方案：要么完整，要么明确缺哪层——**不许用「换一档」掩盖缺口**（R-09）。
pub struct PlanSet {
    pub tier: Tier,
    pub rows: Vec<PlanRow>,
    /// 缺的层（有值则整套不可交付）
    pub missing: Vec<String>,
    /// 孤儿（子件在、父整机不在，D-512）。有值同样整套不可交付——R-06 不许子件单列当成品。
    pub orphans: Vec<String>,
}

impl PlanSet {
    /// **只判结构性完整**：每层都有货、没有孤儿件。
    ///
    /// review 258 建议②：这个布尔**不含**「光拓扑接不接得上」（缺 OLT / 分光口不够 /
    /// 按层买不够），所以它对「客户写 22 台、按层要 23 台」这种单仍返回 true，
    /// 而 CLI 正打印「不可交付」——两处不同源，将来把 PlanSet 接去 JSON/API 就会漏报。
    /// 判「能不能当成品交付」一律用 [`PlanSet::is_deliverable`]（内部调 `deliverability_blockers`），
    /// 不要再拿这个布尔当最终结论。
    pub fn is_structurally_complete(&self) -> bool {
        self.missing.is_empty() && self.orphans.is_empty()
    }

    /// 「这一档能不能当成品交付」的唯一口径：结构完整 **且** 没有交付阻断项。
    ///
    /// 阻断项由 [`deliverability_blockers`] 给出（全光拓扑 + 按层交付闸），
    /// CLI 打印的 `⚠【全光拓扑不成立】` 与这里读的是同一份判断。
    pub fn is_deliverable(&self, demand: &Demand, cands: &[Cand]) -> bool {
        self.is_structurally_complete() && deliverability_blockers(self, demand, cands).is_empty()
    }

    /// 转成交付行的同时保序（层顺序 = 需求顺序）。
    pub fn delivery_lines(&self) -> Vec<Line> {
        self.rows
            .iter()
            .map(|r| {
                let mut l = Line::new(&r.cand.sku, r.qty, r.cand.price, r.cand.cost, r.cand.grade);
                l.layer = Some(r.label.clone());
                l.source = Some("报价单 + 官网参数".into());
                if let Some(asm) = &r.cand.assembly {
                    l.components = crate::assemble::assembly_child_models(asm, &r.cand.sku);
                }
                l
            })
            .collect()
    }

    /// 方案签名（型号×数量），用于判三档是否同单。
    pub fn signature(&self) -> String {
        let mut v: Vec<String> = self.rows.iter().map(|r| format!("{}×{}", r.cand.sku, r.qty)).collect();
        v.sort();
        v.join("+")
    }
}

/// D-870：需求写了「标配硬盘」时，按用户口径落成「网关有硬盘槽位 + 1 个硬盘」。
///
/// 这一步只在选完网关后补配件行，不放回候选池：
/// - 兼容配件来自官网参数表「硬盘扩展模块」（`scripts/import_gateway_security_storage.py`
///   写入 `composition_edge`，relation=optional、evidence_grade=E1）；
/// - 优先选机械硬盘（HDD），没有再退 SSD；同档按成本升序，避免无依据地推贵配件；
/// - 选中网关的槽位/容量是产品能力，硬盘是单列配件行，不把配件冒充整机能力（R-06）。
pub fn append_expandable_storage_drive(
    sets: &mut [PlanSet],
    demand: &Demand,
    db: &ictwb_db::Db,
) -> Vec<String> {
    let mut notices = Vec::new();
    if demand.ctx.get("storage_drive").map(String::as_str) != Some("1") {
        return notices;
    }
    let conn = db.connection();
    const LABEL: &str = "扩展硬盘（随网关配）";
    for set in sets.iter_mut() {
        let gateways: Vec<(String, u32)> = set
            .rows
            .iter()
            .filter(|r| matches!(r.cand.cls.as_deref(), Some("gateway" | "router")))
            .map(|r| (r.cand.sku.clone(), r.qty))
            .collect();
        for (gw, gw_qty) in gateways {
            let children: Vec<String> = conn
                .prepare(
                    "SELECT ce.child_sku
                     FROM composition_edge ce
                     JOIN sku s ON s.sku_id = ce.child_sku
                     WHERE ce.parent_sku = ?1
                       AND ce.relation = 'optional'
                       AND ce.evidence_grade = 'E1'
                       AND ce.evidence_ref = 'official-params:硬盘扩展模块'
                       AND s.role = 'accessory'
                     ORDER BY CASE
                         WHEN UPPER(ce.child_sku) LIKE '%HDD%' THEN 0
                         WHEN UPPER(ce.child_sku) LIKE '%SSD%' THEN 1
                         ELSE 2 END,
                       s.cost ASC, ce.child_sku ASC",
                )
                .ok()
                .and_then(|mut st| {
                    st.query_map([&gw], |r| r.get::<_, String>(0))
                        .ok()
                        .map(|it| it.filter_map(Result::ok).collect())
                })
                .unwrap_or_default();
            let Some(child) = children.first() else {
                set.missing.push(format!("扩展硬盘配件（{gw}）"));
                notices.push(format!(
                    "· {gw} 官网参数表没有可用的硬盘扩展模块型号，{LABEL}未能补齐"
                ));
                continue;
            };
            let Some((price, cost)) = conn
                .query_row(
                    "SELECT price, cost FROM sku WHERE sku_id = ?1 AND role = 'accessory'",
                    [child],
                    |r| Ok((r.get::<_, f64>(0)?, r.get::<_, f64>(1)?)),
                )
                .ok()
            else {
                set.missing.push(format!("扩展硬盘配件（{gw}）"));
                notices.push(format!("· 官网列出的硬盘配件 {child} 不在报价单里，未补入方案"));
                continue;
            };
            if let Some(existing) = set
                .rows
                .iter_mut()
                .find(|r| r.label == LABEL && r.cand.sku.eq_ignore_ascii_case(child))
            {
                existing.qty += gw_qty;
                continue;
            }
            let mut supply = ictwb_scoring::Supply::new();
            supply.insert("storage_expandable".to_string(), 1.0);
            set.rows.push(PlanRow {
                label: LABEL.to_string(),
                layer: Some(LABEL.to_string()),
                qty: gw_qty,
                cand: Cand {
                    sku: child.clone(),
                    series: None,
                    cls: Some("storage".to_string()),
                    price,
                    cost,
                    grade: ictwb_schema::Grade::E1,
                    supply,
                    facts: Vec::new(),
                    assembly: None,
                    over: Vec::new(),
                    no_engine: false,
                    gateway_model: None,
                    gateway_lock: None,
                },
                score: 0.0,
                headroom: None,
                note: Some(format!(
                    "官网「硬盘扩展模块」兼容，随网关 {gw} 配 1 个硬盘（可扩展硬盘槽位）"
                )),
                sub_to: None,
                auto_added: true,
            });
        }
    }
    notices
}

/// 把清单明确写出的千兆/万兆光模块，或「满配光模块 / 配齐光模块」按光口数补成方案行。
///
/// 之前这段只在命令行工具里实现，B 版界面 / 导出走的是 `plan_preview`，所以客户清单里
/// 明明写了「千兆光模块 218 个、万兆光模块 22 个」，界面既不配也不报价。这里放到 core 公共路径，
/// 界面和导出共用同一份结果。
pub fn append_explicit_optical_modules(
    sets: &mut [PlanSet],
    demand: &Demand,
    db: &ictwb_db::Db,
) -> Vec<String> {
    let mut notices = Vec::new();
    let ctx_qty = |key: &str| -> u32 {
        demand
            .ctx
            .get(key)
            .and_then(|v| v.trim().parse::<u32>().ok())
            .unwrap_or(0)
    };
    let explicit = (
        ctx_qty("module_10g_sm_qty"),
        ctx_qty("module_10g_mm_qty"),
        ctx_qty("module_gigabit_sm_qty"),
        ctx_qty("module_gigabit_mm_qty"),
    );
    let has_explicit = explicit.0 + explicit.1 + explicit.2 + explicit.3 > 0;
    let full = demand.ctx.get("modules").map(String::as_str) == Some("full");

    // (万兆?, 多模?, 显示名, 数量, 是否清单指定)
    let mut needs: Vec<(bool, bool, &'static str, u32, bool)> = Vec::new();
    if has_explicit {
        for (n, ten, mm, name) in [
            (explicit.0, true, false, "万兆光模块"),
            (explicit.1, true, true, "万兆光模块"),
            (explicit.2, false, false, "千兆光模块"),
            (explicit.3, false, true, "千兆光模块"),
        ] {
            if n > 0 {
                needs.push((ten, mm, name, n, true));
            }
        }
    } else if full {
        if let Some(first) = sets.first() {
            let (mut ten, mut gig) = (0u32, 0u32);
            for r in &first.rows {
                if !matches!(r.cand.cls.as_deref(), Some("switch") | Some("chassis")) {
                    continue;
                }
                let q = f64::from(r.qty);
                let get = |slot: &str| r.cand.supply.get(slot).map(|v| (v * q).round() as u32);
                ten += get("fiber_10g_ports").unwrap_or(0);
                gig += get("fiber_ports").unwrap_or(0);
            }
            if ten > 0 {
                needs.push((true, false, "万兆光模块", ten, false));
            }
            if gig > 0 {
                needs.push((false, false, "千兆光模块", gig, false));
            }
        }
    }
    if needs.is_empty() {
        return notices;
    }

    let conn = db.connection();
    let mut picked: Vec<(bool, bool, &'static str, u32, bool, String, f64, f64)> = Vec::new();
    for (ten, mm, name, n, explicit_flag) in needs {
        let pat = match (ten, mm) {
            (true, false) => "%万兆单模%",
            (true, true) => "%万兆多模%",
            (false, false) => "%千兆单模%",
            (false, true) => "%千兆多模%",
        };
        let got = conn
            .prepare(
                "SELECT sku_id, price, cost FROM sku \
                 WHERE role IN ('subassembly','accessory') \
                   AND note LIKE ?1 \
                   AND note NOT LIKE '%分光%' AND note NOT LIKE '%ONU%' AND note NOT LIKE '%OLT%' \
                 ORDER BY (CASE WHEN cost IS NULL OR cost <= 0 THEN 1 ELSE 0 END), cost ASC, sku_id ASC \
                 LIMIT 1",
            )
            .ok()
            .and_then(|mut st| {
                st.query_row([pat], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?, r.get::<_, f64>(2)?))
                })
                .ok()
            });
        match got {
            Some((sku, price, cost)) => {
                picked.push((ten, mm, name, n, explicit_flag, sku, price, cost));
            }
            None => {
                // 找不到对应模块：把这一层记为缺口，不能静默少报钱。
                for set in sets.iter_mut() {
                    let label = format!("{name}（{}）", if explicit_flag { "清单指定" } else { "按光口满配" });
                    if !set.missing.iter().any(|m| m == &label) {
                        set.missing.push(label);
                    }
                }
                let mode = if mm { "多模" } else { "单模" };
                notices.push(format!(
                    "{}×{n}：报价单里没有可用的{mode}{name}，已列为缺口——请人工选择模块型号或补采",
                    name
                ));
            }
        }
    }

    let mut first_summary: Vec<String> = Vec::new();
    for (si, set) in sets.iter_mut().enumerate() {
        for (ten, _mm, name, n, explicit_flag, sku, price, cost) in &picked {
            let suffix = if *explicit_flag { "清单指定" } else { "按光口满配" };
            let label = format!("{name}（{suffix}）");
            if si == 0 {
                first_summary.push(format!("{name}×{n}（{sku}，单价 {price:.0} 元）"));
            }
            if let Some(existing) = set
                .rows
                .iter_mut()
                .find(|r| r.label == label && r.cand.sku.eq_ignore_ascii_case(sku))
            {
                existing.qty += *n;
                continue;
            }
            let mut supply = ictwb_scoring::Supply::new();
            supply.insert(if *ten { "optical_10g" } else { "optical_gigabit" }.to_string(), 1.0);
            set.rows.push(PlanRow {
                label: label.clone(),
                layer: Some(label),
                qty: *n,
                cand: Cand {
                    sku: sku.clone(),
                    series: None,
                    cls: Some("optical_module".to_string()),
                    price: *price,
                    cost: *cost,
                    grade: ictwb_schema::Grade::E2,
                    supply,
                    facts: Vec::new(),
                    assembly: None,
                    over: Vec::new(),
                    no_engine: false,
                    gateway_model: None,
                    gateway_lock: None,
                },
                score: 0.0,
                headroom: None,
                note: Some(if *explicit_flag {
                    "按客户清单写明的数量配置，不按交换机光口数推定".to_string()
                } else {
                    "客户写了满配光模块，按交换机光口数配置".to_string()
                }),
                sub_to: None,
                auto_added: !*explicit_flag,
            });
        }
    }
    if !first_summary.is_empty() {
        notices.push(format!("已配光模块：{}", first_summary.join("、")));
    }
    notices
}

/// 交付前的孤儿守卫（D-512 / R-06）。
///
/// 与 `assemble.rs` 的分工说清楚，免得两份逻辑打架：
/// - `assemble.rs` 负责**把子件折进机箱行**（机箱 + 线卡 + 引擎 + 电源 → 一台整机）；
/// - 这里负责**没折进去的单列子件**——方案里出现一块板卡、一个电源、一个授权，
///   而它可配的整机一台都不在，客户拿到手就是「有电源没机箱」。
///
/// `ictwb_aggregation_check` 早就写好了，一直没人调用（T13 点名的待做项）。
/// 只取它的 `findings` 做拦截，**不用它折行**：光模块现行口径是单独一行、注明「随交换机配」
/// （D-493），折叠会改掉这个展示口径与合计口径，那是另一件事。
fn orphan_guard(rows: &[PlanRow], rig: &Rig) -> Vec<String> {
    use ictwb_aggregation_check as agg;
    if rig.edges.is_empty() || rows.is_empty() {
        return Vec::new();
    }
    let rs: Vec<agg::Row> = rows.iter().map(|r| agg::Row::new(&r.cand.sku, r.qty)).collect();
    // 方向混用是既有事实（112 条边实测）：`fits_chassis` 写成「板卡 → 机箱」、
    // `license_for` 写成「授权 → 设备」，其余写成「设备 → 子件」。
    // 按 relation 逐条摆正，**不靠型号前缀猜**。
    let es: Vec<agg::Edge> = rig
        .edges
        .iter()
        .map(|e| {
            let kind = match e.relation.as_str() {
                "fits_chassis" => agg::PartKind::Board,
                "engine_for" => agg::PartKind::Engine,
                "power_for" | "requires" => agg::PartKind::Psu,
                "license_for" => agg::PartKind::License,
                "optical_module_for" => agg::PartKind::Module,
                _ => agg::PartKind::Other,
            };
            if matches!(e.relation.as_str(), "fits_chassis" | "license_for") {
                agg::Edge::new(&e.child, &e.parent, kind)
            } else {
                agg::Edge::new(&e.parent, &e.child, kind)
            }
        })
        .collect();
    agg::aggregate(&rs, &es)
        .findings
        .into_iter()
        .filter(|f| f.severity == ictwb_consistency::Severity::Block)
        .map(|f| format!("{}：{}", f.code, f.detail))
        .collect()
}

/// 对全部层跑一遍打分，再按档位组装三套方案——**只给测试用的简化入口**。
///
/// round 345（收 review 344 建议①）：这个入口不带替代表、不做机框剔除与配套容量回填，
/// 和生产路径不是同一条装配线。名字和 `#[cfg(debug_assertions)]` 一起把「别拿它出方案」
/// 钉死：release 构建里根本不存在这个函数，谁想在生产路径上用它直接编译不过。
#[doc(hidden)]
#[cfg(debug_assertions)]
pub fn plan_all_tiers_for_tests(
    demand: &Demand,
    cands: &[Cand],
    cfg: &ictwb_scoring::Config,
) -> (Vec<Triage>, Vec<PlanSet>) {
    // 本函数不带替代表（测试从简）：点名型号照样生效，但不会被自动换掉。
    // 生产路径走 `plan_all_tiers_with_rules`，那里才注入 `substitution_graph`。
    let no_subs: BTreeMap<String, Vec<Sub>> = BTreeMap::new();
    let pools: Vec<Vec<Cand>> = demand
        .lines
        .iter()
        .map(|l| layer_pool(l, cands, &no_subs).0)
        .collect();
    let mut notes_for: Vec<Option<String>> = demand
        .lines
        .iter()
        .map(|l| layer_pool(l, cands, &no_subs).1)
        .collect();
    let mut triages: Vec<Triage> = demand
        .lines
        .iter()
        .zip(pools.iter())
        .map(|(l, p)| triage(l, p))
        .collect();
    // round 211 审查：这个入口原来**整条路没有 ONU 闸**（`onu_blocked` 直接全 false），
    // 今天只有测试调它，明天就是新调用方的坑。与生产路径共用同一个闸。
    let mut gate_notes = Vec::new();
    let onu_blocked = apply_onu_layer_gate(demand, &mut triages, &mut gate_notes);

    // 族偏好（D-549）：全光单默认全用易光，以太网只作备选。利旧单不强制。
    if demand.optical_ok && !demand.legacy_ethernet {
        let mut fam_notes = apply_optical_preference(&mut triages, &demand.lines, &onu_blocked);
        // 说明合并进本层 note：客户在结果页能看到「这层为什么不是易光」
        for (i, line) in demand.lines.iter().enumerate() {
            if let Some(pos) = fam_notes.iter().position(|n| n.contains(&line.label)) {
                let n = fam_notes.remove(pos);
                notes_for[i] = Some(match notes_for[i].take() {
                    Some(prev) => format!("{n}；{prev}"),
                    None => n,
                });
            }
        }
    }

    let scored: Vec<Vec<Scored>> = demand
        .lines
        .iter()
        .zip(triages.iter())
        .map(|(l, t)| score_line(l, &t.ok, cfg))
        .collect();

    let mut sets = Vec::new();
    for tier in Tier::all() {
        let mut rows = Vec::new();
        let mut missing = Vec::new();
        for (i, line) in demand.lines.iter().enumerate() {
            match pick_top_with(tier, &scored[i], economy_cost_tolerance(cfg)) {
                Some(s) => rows.push(PlanRow {
                    label: line.label.clone(),
                    layer: line.layer.clone(),
                    qty: line.qty,
                    cand: s.cand.clone(),
                    score: s.score,
                    headroom: s.headroom,
                    note: with_evidence(notes_for[i].clone(), line, &s.cand),
                    // 本入口不带替代表（见函数头说明），所以永远没有自动替换事件
                    sub_to: None,
                    auto_added: line.auto_added,
                }),
                None => missing.push(line.label.clone()),
            }
        }
        let orphans = orphan_guard(&rows, &Rig::none());
        sets.push(PlanSet { tier, rows, missing, orphans });
    }
    (triages, sets)
}

/// 带规则择优的三档组装。规则只**换位**，不增不减不淘汰——被硬约束淘汰的型号
/// 根本不在 `scored` 里，规则碰不到它（D-417 的分层就在这里兑现）。
pub fn plan_all_tiers_with_rules(
    demand: &Demand,
    cands: &[Cand],
    cfg: &ictwb_scoring::Config,
    known: &ictwb_match::rule_text::Known<'_>,
    subs: Option<&BTreeMap<String, Vec<Sub>>>,
) -> (Vec<Triage>, Vec<PlanSet>, Vec<String>) {
    plan_all_tiers_full(demand, cands, cfg, known, subs, &[], &Rig::none())
}

/// 带案例参考的完整入口（D-446）。
///
/// 案例是**旁证**，力度明确弱于规则：排序顺序是「引擎分 → 案例置顶 → 规则置顶」。
/// 规则能把案例挤下去，案例挤不动规则——因为规则是用户显式表达过的偏好，
/// 案例只是「以前这么配过」的历史。这一条别反过来，反了就等于拿旧方案压用户的嘴。
/// D-572：从官网原文抽「配哪台网关可到 N 台」里的那个网关型号。
///
/// 原文形如 `500（配套GW-X使用） | 400（产品自身能力）`。抽不到就 `None`——
/// 抽不到不代表「没有这句」，只是这句没写型号，那种情况不许锁、也不许按配套容量放行。
/// D-572：从库里取「配套网关型号」表（型号 → 网关型号）。
///
/// 成品池和子件池都要用同一份：机框在子件池里（role=subassembly），装配出来的整机
/// 从机箱继承这句话；只在成品池装一份，装配路径就拿不到型号，500 点位照样不可交付。
fn gateway_models_of(conn: &rusqlite::Connection) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    if let Ok(mut st) = conn.prepare(
        "SELECT sku_model, param_value_raw FROM sku_param_live \
         WHERE slot_id = 'onu_access_max_with_gateway' AND param_value_raw IS NOT NULL",
    ) {
        if let Ok(rows) = st.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        }) {
            for (model, raw) in rows.flatten() {
                if let Some(g) = gateway_model_in(&raw) {
                    out.insert(model, g);
                }
            }
        }
    }
    out
}

pub fn gateway_model_in(raw: &str) -> Option<String> {
    let (_, rest) = raw.split_once("配套")?;
    let mut model = String::new();
    for ch in rest.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            model.push(ch);
        } else {
            break;
        }
    }
    // 型号至少 3 个字符且含字母：「可到 500 台」这种也能被 `配套` 前面带出来，要挡掉
    if model.len() >= 3 && model.chars().any(|c| c.is_ascii_alphabetic()) {
        Some(model)
    } else {
        None
    }
}

/// D-572：本单要不要锁配套网关，返回 `(OLT 层下标, 网关型号, 需要的点数)`。
///
/// 只在「OLT 自身能力不够、但官网写明配套网关够、且那台网关在报价单里」时才返回。
/// 三条缺一不可：缺第一条不用锁；缺第二条不该放行；缺第三条锁了等于锁定一台买不到的机器。
/// 配套网关的三种结论（D-572）。**「没锁」不等于「不需要解释」**——round 247 抓到的
/// 反例就是：网关不在库时整单只打「这 1 层没选出机型」，客户看不出缺的是哪台、
/// 买回来能不能解决。
#[derive(Debug, Clone, PartialEq)]
pub enum GatewayNeed {
    /// 自身容量够，什么都不用做
    NotNeeded,
    /// 需要且可以锁：型号在报价单里、容量够
    Locked { idx: usize, model: String, need: f64 },
    /// 需要但锁不成：三要素（要多少点 / 自身多少 / 差哪台、为什么差）
    Blocked {
        need: f64,
        own_best: f64,
        model: Option<String>,
        cap: Option<f64>,
        why: &'static str,
    },
}

/// round 255（P1）：**逐层判**。一单里可以有两级 OLT（汇聚 + 接入），
/// 每级的点位需求不同，要不要锁网关、锁哪台，只能按**那一层自己的需求**判。
/// 旧写法只 `find` 第一条 olt 行：第一层（汇聚 200，自身够）判成「不需要锁」，
/// 第二层（接入 450，必须配网关）从头到尾没得到过锁的机会，于是整单「不可交付」，
/// 备注还写「本单没选那台网关」——它没选是因为根本没问过它。
pub fn decide_gateways(lines: &[LineSpec], cands: &[Cand]) -> Vec<(usize, GatewayNeed)> {
    lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.class.as_deref() == Some("olt"))
        .filter_map(|(idx, line)| decide_gateway_for(idx, line, cands).map(|d| (idx, d)))
        .collect()
}

/// 兼容旧签名的薄封装：只回答「第一条 olt 行怎么判」。
///
/// 结果页与文档示例还在用它（单层 OLT 的单子占绝大多数）；**计算路径一律走
/// `decide_gateways`**，否则多层 OLT 会退回「只问第一层」的老毛病。
pub fn decide_gateway(lines: &[LineSpec], cands: &[Cand]) -> GatewayNeed {
    match lines
        .iter()
        .enumerate()
        .find(|(_, l)| l.class.as_deref() == Some("olt"))
    {
        Some((idx, line)) => decide_gateway_for(idx, line, cands).unwrap_or(GatewayNeed::NotNeeded),
        None => GatewayNeed::NotNeeded,
    }
}

fn decide_gateway_for(idx: usize, line: &LineSpec, cands: &[Cand]) -> Option<GatewayNeed> {
    let Some(need) = line
        .hard
        .iter()
        .find(|r| r.slot == "onu_access_max")
        .and_then(|r| match r.kind {
            Kind::AtLeast(v) => Some(v),
            _ => None,
        })
    else {
        return None;
    };
    let own = |c: &Cand| c.supply.get("onu_access_max").copied().unwrap_or(0.0);
    let is_olt = |c: &Cand| c.cls.as_deref() == Some("olt");
    let olt_pool: Vec<Cand> = cands.iter().filter(|c| is_olt(c)).cloned().collect();
    let own_best = olt_pool.iter().map(&own).fold(0.0_f64, f64::max);
    // round 248 Q2：判「要不要锁」不能只看「库里有谁够」，要看「**本单**能不能选出一台够的」。
    // 库里若有台自身够、但接不下本单分光器 / 端口 / 形态的 OLT，旧写法会把整条「配网关」
    // 出路静默关掉——同一单从「157,685 可交付」变成「不可交付」且不给任何提示。
    if triage(line, &olt_pool).ok.iter().any(|c| own(c) >= need) {
        return Some(GatewayNeed::NotNeeded);
    }
    let mut best: Option<(f64, String, f64)> = None;
    let mut blocked: Option<(String, f64)> = None;
    for c in cands.iter().filter(|c| is_olt(c)) {
        let Some(model) = c.gateway_model.as_deref() else { continue };
        let cap = c
            .supply
            .get("onu_access_max_with_gateway")
            .copied()
            .unwrap_or(0.0);
        if cap < need {
            continue;
        }
        // 网关本身必须是**能作为成品被选中**的整机，否则「锁」等于锁一台买不到 /
        // 选不出来的东西。round 248 Q1③：原来只判「cands 里有这个 sku」，而 cands 含
        // 品类未定、未过证据门禁的候选——于是出现「上一行说已锁定、下一行说这层可选 0」。
        if !cands
            .iter()
            .any(|g| g.sku.eq_ignore_ascii_case(model) && g.cls.is_some())
        {
            if blocked.is_none() {
                blocked = Some((model.to_string(), cap));
            }
            continue;
        }
        if best.as_ref().map_or(true, |(b, _, _)| c.cost < *b) {
            best = Some((c.cost, model.to_string(), cap));
        }
    }
    if let Some((_, model, _cap)) = best {
        // round 248 Q1①：**不带 cap**。cap 是「某台机器官网写的配套上限」，只有在选中
        // 具体机型后才知道是哪台的；在这里取「最便宜那台的 cap」，450 单会拿空壳机箱的
        // 500 去当整机的口径（实际用的是装配件 800），同一屏两个数。
        // 容量统一由真正被选中的候选在渲染时给（行内注与页脚共用同一取值）。
        return Some(GatewayNeed::Locked { idx, model, need });
    }
    Some(match blocked {
        Some((model, cap)) => GatewayNeed::Blocked {
            need,
            own_best,
            model: Some(model),
            cap: Some(cap),
            why: "该配套网关在报价单里查不到、或查到了也选不出成品（未上架 / 品类未定 / 证据不足），锁了也用不上",
        },
        None => GatewayNeed::Blocked {
            need,
            own_best,
            model: None,
            cap: None,
            why: "库内没有任何机型官网写明配网关可扩到该容量",
        },
    })
}

/// 兼容旧签名的薄封装：只关心「锁了没有 + 锁谁」的调用方用它。
pub fn resolve_gateway_lock(lines: &[LineSpec], cands: &[Cand]) -> Option<(usize, String, f64)> {
    match decide_gateway(lines, cands) {
        GatewayNeed::Locked { idx, model, need, .. } => Some((idx, model, need)),
        _ => None,
    }
}

/// D-572：把「配了这台网关」的容量记到候选身上，并把锁定型号写进 `gateway_lock`。
///
/// 为什么直接改 `supply["onu_access_max"]`：硬约束是按槽位判的，放行的依据就是这一格。
/// 改值不改判据，等于把「配网关之后的能力」当成这台机器在本单的能力；
/// `gateway_lock` 同步记下凭据，结果页据此写「容量由谁达成」，不允许只改数不留痕。
/// round 251：`pub` 出去是为了让结果页能按「回填后」的有效值算差集——
/// 私有版只有 plan 内部用，结果页拿的是未回填的候选，于是「有效值 800 ≥ 769」和
/// 「它只有 400，差 2」同时出现在一屏上。两边必须用同一份回填逻辑，不许各抄一遍。
pub fn apply_gateway_capacity(pool: &mut [Cand], lock: &str, points: f64) -> usize {
    let mut n = 0;
    for c in pool.iter_mut() {
        if c.gateway_lock.is_some() {
            continue;
        }
        let Some(model) = c.gateway_model.clone() else { continue };
        if !model.eq_ignore_ascii_case(lock) {
            continue;
        }
        let cap = c.supply.get("onu_access_max_with_gateway").copied().unwrap_or(0.0);
        if cap < points {
            continue;
        }
        c.supply.insert("onu_access_max".into(), cap);
        // 门禁看的是 facts，不是 supply（D-554 的老坑：只塞 supply 会得到「有值但无证据」）。
        // 配套容量这条事实的证据等级跟那句官网原文走，原文多强它就多强。
        let grade = c
            .facts
            .iter()
            .find(|f| f.slot == "onu_access_max_with_gateway")
            .map(|f| f.grade)
            .unwrap_or(ictwb_evidence::Grade::E1);
        match c.facts.iter_mut().find(|f| f.slot == "onu_access_max") {
            Some(f) => f.value = Some(cap),
            None => c.facts.push(ictwb_match::Fact {
                slot: "onu_access_max".into(),
                value: Some(cap),
                tier: None,
                grade,
                manual_entry: false,
                verified: true,
            }),
        }
        c.gateway_lock = Some(model);
        n += 1;
    }
    n
}

fn is_low_power_poe(c: &Cand) -> bool {
    // 低功率只看型号命名里的 `-LP` 标记（低功率 PoE 系列）；`-P` 是全功率 PoE。
    // 官网「单口最大PoE输出功率」在 -LP / -P 上同为 30W，报价描述也只写总功率，
    // 两者都不能区分低功率与全功率；整机预算低于「口数×15.4W×0.9」只说明总预算有限
    // （预算约束在选型期按 `poe_budget_w` 校验），不能当成低功率机排除。
    c.sku.to_ascii_uppercase().contains("-LP")
}

fn corpus_of_demand(demand: &Demand) -> String {
    let mut s = demand.title.clone();
    for l in &demand.lines {
        s.push_str(&l.label);
        for m in &l.models {
            s.push_str(m);
        }
    }
    for (k, v) in &demand.ctx {
        s.push_str(k);
        s.push_str(v);
    }
    s
}

fn has_industrial_keyword(s: &str) -> bool {
    ["工业级", "工业以太网", "工业交换机", "工业POE", "工业PoE", "宽温", "导轨", "IP40", "三冗余", "-40℃", "-40°C", "-40度"]
        .iter()
        .any(|k| s.contains(k))
}

/// D-251：「8+2 口」「24+2 口」 = 下联数 + 上联数。
fn plus_port_spec(s: &str) -> Option<(u32, u32)> {
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let a0 = i;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        let Ok(a) = chars[a0..i].iter().collect::<String>().parse::<u32>() else {
            continue;
        };
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() || chars[i] != '+' {
            continue;
        }
        i += 1;
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        let b0 = i;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        let Ok(b) = chars[b0..i].iter().collect::<String>().parse::<u32>() else {
            continue;
        };
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i < chars.len() && chars[i] == '口' && a > 0 && b > 0 {
            return Some((a, b));
        }
    }
    None
}

fn physical_port_count(c: &Cand) -> f64 {
    let copper = ["copper_ports", "copper_gige_ports", "copper_2_5g_ports", "copper_10g_ports"]
        .iter()
        .filter_map(|k| c.supply.get(*k).copied())
        .fold(0.0_f64, f64::max);
    let fiber = ["fiber_ports", "fiber_10g_ports", "fiber_40g_ports", "uplink_sfp_ports"]
        .iter()
        .filter_map(|k| c.supply.get(*k).copied())
        .sum::<f64>();
    copper + fiber
}

/// D-346：工业线只在明确要求的那一层配；文档里一行是工业交换机，不能把整份单的
/// 核心交换机 / 非工业层也一起锁死到工业池。自然语言标题里明写工业/宽温时对全单生效。
fn line_requests_industrial(line: &LineSpec, title: &str) -> bool {
    let mut lc = line.label.clone();
    for m in &line.models {
        lc.push_str(m);
    }
    has_industrial_keyword(&lc) || has_industrial_keyword(title)
}

fn demand_requests_industrial(demand: &Demand) -> bool {
    if has_industrial_keyword(&demand.title) {
        return true;
    }
    demand.lines.iter().any(|l| {
        let mut lc = l.label.clone();
        for m in &l.models {
            lc.push_str(m);
        }
        has_industrial_keyword(&lc)
    })
}

fn demand_is_monitoring(demand: &Demand) -> bool {
    if demand.ctx.get("monitoring").map(|v| v == "true").unwrap_or(false) {
        return true;
    }
    let mut c = corpus_of_demand(demand);
    // D-249 的监控例外只在「确实是监控单」时放行；否定句「不接摄像头 / 非监控」不能当成监控单。
    for neg in ["不接摄像头", "不接摄像机", "不接监控", "非监控", "不是监控", "无需监控", "无监控", "不需要监控"] {
        c = c.replace(neg, "");
    }
    ["监控", "安防", "摄像头", "摄像机", "camera", "CCTV"]
        .iter()
        .any(|k| c.contains(k) || c.to_uppercase().contains(&k.to_uppercase()))
}

/// D-357 / D-363：客户明说「非网管 / 性价比 / 给摄像头供电」时，均衡档不强制网管机型（用小易）。
fn demand_allows_non_managed(demand: &Demand) -> bool {
    if demand_is_monitoring(demand) {
        return true;
    }
    let c = corpus_of_demand(demand);
    ["非网管", "无网管", "不要网管", "不用网管", "无需网管", "不要求网管", "性价比"]
        .iter()
        .any(|k| c.contains(k))
}

/// 这一行有没有要 PoE 供电（写进硬约束，或层名/标题里点名 PoE）。
fn line_requests_poe(line: &LineSpec, title: &str) -> bool {
    line.hard.iter().any(|r| {
        matches!(r.slot.as_str(), "poe" | "poe_budget_w" | "poe_ports" | "poe_port_w")
    }) || line.label.to_uppercase().contains("POE")
        || title.to_uppercase().contains("POE")
}

/// 性能档的「高速口」判据（D-357）：库内没有 24 口 2.5G 接入机时退为「全千兆 + 万兆上联」。
fn cand_has_fast_port(c: &Cand) -> bool {
    c.supply.get("copper_2_5g_ports").copied().unwrap_or(0.0) > 0.0
        || c.supply.get("fiber_10g_ports").copied().unwrap_or(0.0) > 0.0
}

/// D-874：异地组网没有说明总部有公网 IP 时，按 SD-WAN 口径处理：
/// 给所有网关 / 路由行补 `sdwan >= 1` 硬约束（E1 官网直读，支持=true / 不支持=false）。
/// 已有 `sdwan` 硬约束的行不重复追加；本函数只补需求，不直接改候选池。
pub fn apply_sdwan_requirement(demand: &mut Demand) -> Option<String> {
    let need = demand.ctx.get("need_sdwan").map(|v| v == "true").unwrap_or(false);
    if !need {
        return None;
    }
    let mut touched = 0usize;
    for line in &mut demand.lines {
        if !matches!(line.class.as_deref(), Some("gateway") | Some("router")) {
            continue;
        }
        if line.hard.iter().any(|r| r.slot == "sdwan") {
            continue;
        }
        line.hard.push(Requirement {
            slot: "sdwan".into(),
            kind: Kind::AtLeast(1.0),
        });
        touched += 1;
    }
    if touched == 0 {
        return None;
    }
    Some(format!(
        "异地组网按 SD-WAN 处理：本单 {touched} 层网关 / 路由要求支持 SD-WAN（未说明总部有公网 IP 时优先 SD-WAN，不按普通公网 VPN 出口配）"
    ))
}

pub fn plan_all_tiers_full(
    demand: &Demand,
    cands: &[Cand],
    cfg: &ictwb_scoring::Config,
    known: &ictwb_match::rule_text::Known<'_>,
    subs: Option<&BTreeMap<String, Vec<Sub>>>,
    cases: &[CaseRef],
    rig: &Rig,
) -> (Vec<Triage>, Vec<PlanSet>, Vec<String>) {
    // 规则先解析：解析不了的直接说原因，不进择优（D-415 不猜）
    let mut prefs = Vec::new();
    let mut notices = Vec::new();
    if let Some(p) = demand.ctx.get("pending_spec") {
        notices.push(format!(
            "这些项目前**没有计入报价**：{p}——写清「N 个电口 / N 个光口」后才进选型，别按现在的合计下单"
        ));
    }
    for (id, text) in &demand.rules {
        match ictwb_match::rule_text::parse(text, known) {
            Ok(mut p) => {
                p.rule_id = id.clone();
                prefs.push(p);
            }
            Err(e) => notices.push(format!("规则 {id} 未采用：{}", e.message())),
        }
    }
    // 同条件不同偏好的规则：报冲突，**不静默取其一**
    for (i, p) in prefs.iter().enumerate() {
        if let Some((other, model)) = ictwb_match::rule_text::conflict(p, &prefs[i + 1..]) {
            notices.push(format!(
                "规则 {} 与 {other} 条件相同但偏好不同（{}）——本单不执行规则，请先裁决",
                p.rule_id,
                ictwb_match::prefer::display_prefer(&model)
            ));
        }
    }

    // 需求点名型号时先过一遍替代表：能自动换的直接换，不能换的只提示
    let empty_subs = BTreeMap::new();
    let subs = subs.unwrap_or(&empty_subs);

    // 全局自动替换：替代表里设为「自动替换」的原型号，无论是否被需求点名，
    // 都不能作为最终配置输出，统一改用替代型号候选（用户 2026-12-19，D-851）。
    let auto_cands = apply_auto_substitutions(cands, subs);

    // 池级硬口径（先于一切选型/打分/放宽执行）：
    // - D-346：工业线只在明确要求时配，否则整池剔除（看产品描述里的工业特征，不写死型号）。
    // - D-244 / D-384 / D-810：默认不配低功率 PoE 机（只认型号 `-LP` 标记；SMB 监控/安防单 D-249 例外）。
    let monitoring_ok = demand_is_monitoring(demand);
    let policy_cands: Vec<Cand> = auto_cands
        .iter()
        .filter(|c| monitoring_ok || !is_low_power_poe(c))
        .cloned()
        .collect();
    let cands: &[Cand] = &policy_cands;

    // D-572（round 246-A）：OLT 自身容量不够时，唯一出路是「配配套网关 + 锁型号」。
    // 这是**准入**，不是预算让位：让位产出的是一档缺点位的方案，那是不合格品，不是便宜货。
    // 判断只看「点数 vs 官网容量」，不看分数，所以三档结论天然一致——不存在某一档锁、某一档不锁。
    let mut demand_owned = demand.clone();
    if let Some(msg) = apply_sdwan_requirement(&mut demand_owned) {
        notices.push(msg);
    }
    // round 459（review 457 P2-457-1）：**品类根本没有这条参数时，别把硬约束压上去**。
    // 实测：`机房 4 个光口，2 台路由器` —— 库里 23 台 gateway 型号、`fiber_ports` 记录 **0 条**，
    // 光口一进硬约束，这句在任何库状态下都必然配不出来（不是缺货，是这品类没这号参数）。
    // 判据：该层的品类里**没有任何一台**登记过这个槽位 → 不作为硬约束，出层 + 明说「这项参数未登记」。
    // 只对点名了品类的层做（`class=None` 时整池都可能登记，别替他决定）。
    for note in relax_slots_no_class_has(&mut demand_owned, cands) {
        notices.push(note);
    }
    // round 255（P1）：**逐层判**。一单两级 OLT 时，每级按自己的点位需求各自定夺；
    // 旧写法只问第一层，第二层「必须配网关」的出路从来没被打开过。
    let decisions = decide_gateways(&demand_owned.lines, cands);
    let decision_for = |i: usize| decisions.iter().find(|(k, _)| *k == i).map(|(_, d)| d);
    // 出口网关只能选一台：多层各要不同的配套网关，是硬冲突，不许静默只用其中一个。
    let locked_models: BTreeSet<String> = decisions
        .iter()
        .filter_map(|(_, d)| match d {
            GatewayNeed::Locked { model, .. } => Some(model.clone()),
            _ => None,
        })
        .collect();
    if locked_models.len() == 1 {
        let model = locked_models.iter().next().cloned().unwrap_or_default();
        if let Some(gw) = demand_owned
            .lines
            .iter_mut()
            .find(|l| matches!(l.class.as_deref(), Some("gateway") | Some("router")))
        {
            gw.models = vec![model.clone()];
        }
        // round 256（P2②）：几层 OLT 都要同一台配套网关时，明细里只有 1 台。
        // 那台是不是「一台服务两级」客户看不出来，不写就等于静默少算。
        let n_locked = decisions
            .iter()
            .filter(|(_, d)| matches!(d, GatewayNeed::Locked { .. }))
            .count();
        if n_locked > 1 {
            notices.push(format!(
                "有 {n_locked} 层 OLT 都靠同一台 {model} 配套扩容，出口网关仍只配 1 台（一台同时给这 {n_locked} 级做配套）；明细里不会按层累加。若现场要求每级各配一台，按 {n_locked} 台另算"
            ));
        }
    } else if locked_models.len() > 1 {
        notices.push(format!(
            "本单有两级 OLT 各要不同的配套网关（{}），而出口网关只能选一台——两者不通用，先确认按哪一级的网关走，别按「已锁定」下单",
            locked_models.iter().cloned().collect::<Vec<_>>().join(" / ")
        ));
    }
    for (i, d) in &decisions {
        let label = demand_owned.lines[*i].label.clone();
        match d {
            GatewayNeed::Locked { model, need, .. } => notices.push(format!(
                "{label}：本层要 {need:.0} 个点位，OLT 自身容量不够，已按官网「配 {model} 可扩到该机型上限」把出口网关锁定为 {model}（不可替换）。配后有效容量写在该机型行内注。**行注有效值 ≥ {need:.0} 只是出价的前提之一**：分光口 / 端口 / 供电任一项不满足同样不出价，原因见该层提示"
            )),
            GatewayNeed::Blocked { need, own_best, model, cap, why } => {
                // round 247 Q2：锁不成必须说清三件事，否则客户拿到的是死局
                let tail = match (model, cap) {
                    (Some(m), Some(c)) => format!("官网写明配 {m} 可到 {c:.0}，但{why}"),
                    _ => why.to_string(),
                };
                notices.push(format!(
                    "{label}：本层要 {need:.0} 个点位，库内 OLT 自身容量最高 {own_best:.0} 个点位，不够；{tail}——整单按「容量不足」不出价，不是货不够，是差这一台"
                ));
            }
            GatewayNeed::NotNeeded => {}
        }
    }
    let demand = &demand_owned;
    let managed_lines: BTreeSet<usize> = demand
        .ctx
        .get("managed_lines")
        .map(|s| {
            s.split(',')
                .filter_map(|x| x.trim().parse::<usize>().ok())
                .collect()
        })
        .unwrap_or_default();
    // D-788：核心 / 汇聚层一律按已验证三层配（不再有「写二层就豁免」开关）；`line_is_layer2`
    // 只按行身份（层名 + 同名序号）匹配，用来输出「客户写的是二层、成本增加多少、需人工确认」的偏离。
    let layer2_keys: std::collections::BTreeSet<String> = demand
        .ctx
        .get("layer2_keys")
        .map(|s| s.split('\n').filter(|x| !x.trim().is_empty()).map(|x| x.trim().to_string()).collect())
        .unwrap_or_default();
    let mut label_seen: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    let line_is_layer2: Vec<bool> = demand
        .lines
        .iter()
        .map(|l| {
            let n = label_seen.entry(l.label.clone()).or_insert(0);
            let key = format!("{}\u{1f}{n}", l.label);
            *n += 1;
            layer2_keys.contains(&key)
        })
        .collect();
    // D-555（round 197 回件 Q4）：能不能按机框剔，不再看 class 名单，看这台**能不能装出来**：
    // 有板可插（以它为 parent 的 fits_chassis 板卡边）+ 有主控方案（engine_for / 免主控 / 兼任）。
    // 硬编码 chassis/switch/olt 等于白名单语义：将来把网桥、无线控制器接进装配，
    // 不改名单就再打一次「剔了却不入池」。按 SKU 判，今天对不对是数据说了算。
    let (no_engine_set, shared_set, shared_carry) = engine_plan_sets(&rig.with_engine_slot);
    let known_gap = load_name_set(KNOWN_GAP_LIST);
    let mut pools: Vec<Vec<Cand>> = demand
        .lines
        .iter()
        .enumerate()
        .map(|(_i, l)| {
            let got = layer_pool(l, cands, subs);
            got.0
                .into_iter()
                // D-554（round 196 审查 Q2）：没有装配路径的品类不许按机框剔。
                // 实测一台带 2 张扩展卡的防火墙被这条判成机框剔出普通池，而装配只认
                // chassis/switch/olt，它两条路都不在——防火墙层可选从 6 台变 5 台，
                // 客户要那个形态就直接缺货。宁可保留整机，也别让它消失。
                // D-556（round 198 审查 Q3）：判据再收紧一层。
                // 「有官网模块插槽（card_slots ≥ 2）」就是真机框——它的口全在卡上，
                // 当整机卖 = 空壳价。原来只剔「能装配的」，于是「有槽、但库里没主控方案」
                // 那几台（6 业务槽全空）反而留在了普通池，两头都能碰到：装配用不上、整机能被卖。
                // 现在：真机框一律不进普通池；能不能装配是另一件事，不能装就点名报缺口。
                .filter(|c| !(is_rigid_chassis(c) || is_chassis_form(c, &rig.edges)))
                .collect()
        })
        .collect();
    // D-346：工业线只在明确要求的那一层配；该层没有工业要求时把工业型号整池剔除。
    // D-344：写完网管 / VLAN / ACL / 云管 / 授权要求的交换机行收紧到网管机型；
    // 收紧后若没有任何机型满足该层硬约束，就退回原池并出声（不静默硬配）。
    for i in 0..pools.len() {
        let doc_industrial = demand
            .ctx
            .get("industrial_lines")
            .map(|v| v.split(',').any(|x| x == i.to_string()))
            .unwrap_or(false);
        let industrial_needed = doc_industrial
            || line_requests_industrial(&demand.lines[i], &demand.title);
        let before_ind = pools[i].clone();
        let after_ind: Vec<Cand> = before_ind
            .into_iter()
            .filter(|c| {
                let switch_like = matches!(
                    c.cls.as_deref(),
                    Some("switch") | Some("chassis") | Some("olt") | Some("fe_switch")
                );
                if !switch_like {
                    return true;
                }
                let is_ind = c.supply.get("__industrial").copied().unwrap_or(0.0) > 0.0;
                is_ind == industrial_needed
            })
            .collect();
        pools[i] = after_ind;
        // D-251：`8+2口` / `24+2口` 除了下联口数，上联口数也是需求（案例9 双上行）。
        let plus_src = if demand.lines.len() == 1 && plus_port_spec(&demand.lines[i].label).is_none() {
            demand.title.as_str()
        } else {
            demand.lines[i].label.as_str()
        };
        if let Some((down, up)) = plus_port_spec(plus_src) {
            let need_total = (down + up) as f64;
            let filtered: Vec<Cand> = pools[i]
                .iter()
                .filter(|c| physical_port_count(c) >= need_total)
                .cloned()
                .collect();
            if !filtered.is_empty() {
                pools[i] = filtered;
            }
        }
        if industrial_needed {
            continue;
        }
        let managed_scope = matches!(
            demand.lines[i].class.as_deref(),
            Some("switch") | Some("olt") | Some("fe_switch") | Some("gateway") | Some("router")
        );
        if !(managed_lines.contains(&i) && managed_scope) {
            continue;
        }
        let original = pools[i].clone();
        let filtered: Vec<Cand> = original
            .iter()
            .filter(|c| c.supply.get("__managed").copied().unwrap_or(0.0) > 0.0)
            .cloned()
            .collect();
        let filtered_ok = triage(&demand.lines[i], &filtered).ok.len();
        let original_ok = triage(&demand.lines[i], &original).ok.len();
        if filtered.is_empty() || (filtered_ok == 0 && original_ok > 0) {
            notices.push(format!(
                "{}：写了网管 / VLAN / ACL / 云管 / 授权要求，但库内收紧后没有满足本层约束的候选，已退回原池并保留缺口提示，请人工确认机型",
                demand.lines[i].label
            ));
        } else {
            pools[i] = filtered;
        }
    }
    // D-788（R-30 §7 B3 选项②）：核心 / 汇聚层按已验证三层能力收紧候选（点名了具体型号的行不夺客户
    // 的选择，交给 D-250）。放在网管 / 工业 / 端口等过滤**之后**，偏离里的成本差才和最终候选池同口径：
    // 二层最低成本与三层最低成本都取「同一批过滤后、且满足本行硬约束」的候选（triage.ok）。
    for i in 0..pools.len() {
        // 框式层由下面的机框装配路径处理（含「核心 / 汇聚框式层…」文案），这里只处理盒式，
        // 否则单行框式会同时命中两处、先生成一条「核心 / 汇聚层…」再被框式路径重复提示。
        if !(matches!(demand.lines[i].class.as_deref(), Some("switch"))
            && requires_layer3_pool(&demand.lines[i])
            && demand.lines[i].models.is_empty())
        {
            continue;
        }
        let l2_all: Vec<Cand> = pools[i]
            .iter()
            .filter(|c| c.supply.get("__layer3").copied().unwrap_or(0.0) <= 0.0)
            .cloned()
            .collect();
        let l3_strong: Vec<Cand> = pools[i]
            .iter()
            .filter(|c| c.supply.get("__layer3_strong").copied().unwrap_or(0.0) > 0.0)
            .cloned()
            .collect();
        // D-799：核心 / 汇聚层优先只收「强三层」（官网逐项能力表净「支持」≥3 项）。
        // 只标了 1 项三层能力（其余「不支持」，如只支持静态路由）的机型不进核心层——
        // 但它仍是三层机型，所以这条不判死整层：库内没有任何强三层时才退回原三层池并出声。
        let l3_all: Vec<Cand> = if l3_strong.is_empty() {
            notices.push(format!(
                "{}：库内没有逐项三层能力「净支持 ≥3 项」的机型，核心 / 汇聚层退回按已验证三层（layer3）可选，档次需人工确认",
                demand.lines[i].label
            ));
            pools[i]
                .iter()
                .filter(|c| c.supply.get("__layer3").copied().unwrap_or(0.0) > 0.0)
                .cloned()
                .collect()
        } else {
            let dropped = pools[i]
                .iter()
                .filter(|c| {
                    c.supply.get("__layer3").copied().unwrap_or(0.0) > 0.0
                        && c.supply.get("__layer3_strong").copied().unwrap_or(0.0) <= 0.0
                })
                .count();
            if dropped > 0 {
                notices.push(format!(
                    "{}：核心 / 汇聚层只收官网逐项三层能力净支持 ≥3 项的机型，剔除 {} 台只支持基础三层（如仅静态路由）的机型",
                    demand.lines[i].label, dropped
                ));
            }
            l3_strong
        };
        if l3_all.is_empty() {
            notices.push(format!(
                "{}：需求写的是核心 / 汇聚层，但库内没有具备已验证三层（layer3）能力的候选——不拿二层接入交换机顶替",
                demand.lines[i].label
            ));
            pools[i] = l3_all;
            continue;
        }
        // 只有解析层明确判成「客户写的是二层设备规格」（layer2_only=true，已按行身份归到本行）
        // 才出偏离；句子里出现「二层」但属于否定 / 能力 / 拓扑描述（layer2_only=false）不出。
        if line_is_layer2[i] {
            let min_ok_cost = |pool: &[Cand]| -> f64 {
                triage(&demand.lines[i], pool)
                    .ok
                    .iter()
                    .map(|c| c.cost)
                    .fold(f64::INFINITY, f64::min)
            };
            let l2_min = min_ok_cost(&l2_all);
            let l3_min = min_ok_cost(&l3_all);
            let delta = if l2_min.is_finite() && l3_min.is_finite() {
                format!("约 {:.0} 元", (l3_min - l2_min).max(0.0))
            } else {
                "按三层机型计".to_string()
            };
            notices.push(format!(
                "[偏离] {}：客户写的是二层，核心 / 汇聚层按已验证三层配（成本增加 {}）【需人工确认】",
                demand.lines[i].label, delta
            ));
        }
        pools[i] = l3_all;
    }
    // D-572：配套容量只对「官网写明的那台网关」生效，且只在 OLT 层回填。
    // 回填 0 台 = 这句话对库里现存机型都不成立，要明说，不许让客户以为已经放行了。
    for (i, d) in &decisions {
        if let GatewayNeed::Locked { model, need, .. } = d {
            // 池内回填（盒式整机走这条）。回填不上不算错——机框走下面装配那条路，
            // 能不能交付由「这一层最后有没有选出机器」说话，这里不预设结论、也不刷假警报。
            // round 255：**只回填这一层自己的池子**。回填是「这台机器配这台网关能到 N 台」，
            // 把某一层的锁定结论灌进别的层，等于替那一层做了准入决定。
            apply_gateway_capacity(&mut pools[*i], model, *need);
        }
    }

    // D-556：真机框但装不出来（没有主控方案）——既不能裸卖也不能装配，必须点名。
    // 已知缺口（名单里）说「待补数据」，新出现的缺口说「这是新问题」。
    // 只在**本单真有框式层**时才提：这份名单是库级台账，跟本单无关时打出来就是假警报
    // （2026-12-18 实测：「24口核心交换机」这种纯盒式需求，提示里也出现「框式层…缺主控」）。
    let wants_chassis = demand
        .lines
        .iter()
        .any(|l| l.class.as_deref() == Some("chassis"));
    for c in cands
        .iter()
        .filter(|c| wants_chassis && is_rigid_chassis(c))
    {
        let k = c.sku.split_whitespace().collect::<String>().to_uppercase();
        if sku_has_assembly_path(c, &rig.edges, &no_engine_set, &shared_set) {
            continue;
        }
        if known_gap.contains(&k) {
            // review 302 P3：`.local/...` 是内部台账路径，客户屏幕上不该出现（列表本身仍在，只是不说路径）
            notices.push(format!(
                "机框 {} 有官网模块插槽，但库里没有主控方案（这是已知缺口，已在缺口台账登记）——不进普通池、也不参与装配；要用它需先补主控件",
                c.sku
            ));
        } else {
            notices.push(format!(
                "机框 {} 有官网模块插槽，却没有主控方案（engine_for 边 / 免主控名单 / 兼任名单都不命中）——已从普通池剔除、不参与装配；**这是新缺口**，请补数据后重新出单",
                c.sku
            ));
        }
    }
    let mut notes_for: Vec<Option<String>> = demand
        .lines
        .iter()
        .map(|l| layer_pool(l, cands, subs).1)
        .collect();
    let mut triages: Vec<Triage> = demand
        .lines
        .iter()
        .zip(pools.iter())
        .map(|(l, p)| triage(l, p))
        .collect();
    // D-557（round 193 Q2，P1）：ONU 不许顶「汇聚 / 核心」这种还要给下游供上联的层。
    // 只在光族候选上动刀，以太网单一个字节都不受影响。
    let onu_blocked = apply_onu_layer_gate(demand, &mut triages, &mut notices);

    // D-563（round 193 Q1，P1 机制）：一层选不出机器时，**原因必须分开说**。
    // 原来所有情况都落成一句「缺 X 层」，客户看到会以为「库里没有这种货」，
    // 于是去改需求（降配置 / 换形态），而真正的原因可能是「有 30 台候选，参数缺证据」。
    // 三种情况分开点名：
    //   ① 有候选但全被硬约束淘汰 → 需求超出现有供货能力，应改需求或确认参数；
    //   ② 有候选但参数缺证据 → 该补参，不该改需求；
    //   ③ 池子里一台同品类都没有 → 才是真的「库里没有这个品类」。
    // D-565（round 204 Q3）：本层选出了机型，但还有一批因「参数缺证据」没进比较——
    // 这批机器是**隐性缺口**：客户看不到它们的存在，也就想不到去补参。
    // 每层各报一句会把输出刷成噪音（实测四个层各一句），所以汇总成一句，只点名层和台数。
    let mut hidden_gaps: Vec<String> = Vec::new();
    // review 283 必修②（P2）：`unsure` 里混了两类东西——**品类对得上但缺参**，和
    // **全库品类都还没定**的候选。后者对每一层都会出现一遍（它不属于任何层），
    // 于是 `terminals=1` 那单出现了「出口网关 38 台缺参」，其中 37 台根本不是网关：
    // 客户照这句去补 37 台「更便宜的出口网关」，补完一台也进不来——方向被带偏。
    // 现在两类分开算：品类未定按全库去重报一句，不再挂到某一层名下。
    let mut unclassified: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    // round 548（T28 P3-545-1）：两层都叫「无线AP」时，缺参那句各出一条一模一样的
    // 「无线AP 1 台（缺 无线制式 1 台）」，客户分不清是哪一层。
    // 同名层按出现顺序标「第 k 层」（只在同名时标，单层不加），两句就分得开了。
    let dup_suffix: Vec<Option<String>> =
        dup_layer_tags(demand.lines.iter().map(|l| l.label.as_str()));
    let tag_of = |i: usize| dup_suffix.get(i).cloned().flatten().unwrap_or_default();
    let typed_unsure = |t: &Triage| -> usize {
        t.unsure.iter().filter(|(c, _)| c.cls.is_some()).count()
    };
    for (i, line) in demand.lines.iter().enumerate() {
        for (c, _) in triages[i].unsure.iter().filter(|(c, _)| c.cls.is_none()) {
            unclassified.insert(c.sku.clone());
        }
        if !triages[i].ok.is_empty() {
            let unsure = typed_unsure(&triages[i]);
            if unsure > 0 {
                let short = line
                    .label
                    .split(['（', '(', '：'])
                    .next()
                    .unwrap_or(&line.label)
                    .trim()
                    .to_string();
                // round 545（T28 对 539 的补充）：只报「1 台缺证据」等于让客户自己去猜缺什么。
                // 把缺的槽位点名（按槽位聚台数），客户才知道该去补哪个参数。
                let mut miss: std::collections::BTreeMap<String, usize> =
                    std::collections::BTreeMap::new();
                for (_, notes) in triages[i].unsure.iter().filter(|(c, _)| c.cls.is_some()) {
                    for n in notes {
                        if let Some((slot, _)) = n.split_once(':') {
                            *miss.entry(slot_human(slot.trim())).or_insert(0) += 1;
                        }
                    }
                }
                let detail: Vec<String> =
                    miss.iter().take(2).map(|(s, n)| format!("{s} {n} 台")).collect();
                let tail = if detail.is_empty() {
                    String::new()
                } else {
                    format!("（缺 {}）", detail.join("、"))
                };
                hidden_gaps.push(format!("{short}{} {unsure} 台{tail}", tag_of(i)));
            }
            continue;
        }
        let unsure = typed_unsure(&triages[i]);
        let blocked = triages[i].blocked;
        let reason = {
            let mut parts: Vec<String> = Vec::new();
            if blocked > 0 {
                parts.push(format!(
                    "{blocked} 台被硬约束淘汰（容量 / 端口 / 形态不够，或参数与需求冲突）"
                ));
            }
            if unsure > 0 {
                parts.push(format!(
                    "{unsure} 台参数缺证据（未验证 / 品类未定），不能进方案——先补参核实：参数确实不支持才需要改需求"
                ));
            }
            if parts.is_empty() {
                "库里没有这个品类的成品".to_string()
            } else {
                parts.join("；")
            }
        };
        notices.push(format!("{}{}：{}", line.label, tag_of(i), reason));
    }
    if !hidden_gaps.is_empty() {
        notices.push(format!(
            "另有候选因参数缺证据没参与比较（{}）——这些机型没进本方案，补参后可能更合适或更便宜",
            hidden_gaps.join(" / ")
        ));
    }
    if !unclassified.is_empty() {
        notices.push(format!(
            "另有 {} 台候选**品类未定**（全库，不分层）——它们不属于任何一层，补参也进不了本单；要先把品类定下来（{}）",
            unclassified.len(),
            unclassified.iter().take(3).cloned().collect::<Vec<_>>().join(" / ")
        ));
    }

    // 机框装配兜底（D-501）：一层的成品候选被硬约束全淘汰（或根本没有成品能满足）时，
    // 试一次「机箱 + 线卡 + 引擎 + 电源」。只在全灭时试——正常单子一个字节都不受影响。
    // D-553（round 195 审查 P1，我自己上一轮引入的回归）：这里原来只收 `cls=="chassis"`，
    // 但易光的三台机框在品类文件里是 `class=olt`。D-551 把**行级**装配门槛放开到了 OLT 层，
    // 这一行却没跟着改；同时 `is_chassis_form` 又把机框从普通池剔掉——**两头都不在**。
    // 后果：盒式 OLT 最多带 12 个分光口，约 385 点位以上的全光单必报「OLT 可选 0、整单不可交付」，
    // 而那正是机框唯一的用武之地（388 点位 13 台分光器、500 点位 16 台，实测都是 0）。
    // 现在按同一套数据判据收：class 写 chassis 的 + 被 `is_chassis_form` 认出是机框的。
    let mut chassis_pool: Vec<Cand> = cands
        .iter()
        .filter(|c| {
            (c.cls.as_deref() == Some("chassis") || is_rigid_chassis(c) || is_chassis_form(c, &rig.edges))
                && sku_has_assembly_path(c, &rig.edges, &no_engine_set, &shared_set)
        })
        .cloned()
        .collect();
    // D-524：框式不是「一定带独立主控的大机箱」——库里的 1U 双槽机箱（6002）和
    // 「1 槽业务兼管理」的 4U 机箱（7003）都没有 engine_for 边，原来被
    // `assemble_line` 的「没有主控就不出价」一律跳过，只剩 9U 那台能装配，
    // 于是 24 口框式需求被报成 5.3 万。白名单里的机箱允许免独立主控装配，
    // 装配说明会写明「免独立主控、下单前确认」。
    mark_no_engine_ok(&mut chassis_pool, &no_engine_set, &shared_set, &shared_carry);
    // D-572：机框也要能按「配配套网关」的容量装配。装配内部会把「整机自身上限」当硬顶
    // （`unit_max = onu_access_max`），不回填的话 500 点位照旧装配返回 None。
    // round 255：回填改成**按层在装配前做一份副本**，不再灌进共享的 chassis_pool——
    // 两级 OLT 各锁不同网关时，灌进共享池会让 B 层按 A 层的网关容量判定。
    if !rig.edges.is_empty() && !chassis_pool.is_empty() {
        for (i, line) in demand.lines.iter().enumerate() {
            if !triages[i].ok.is_empty() {
                continue;
            }
            // D-525（2026-12-09 用户拍板）：形态第一优先级，盒式与框式原则上不互换。
            // 原来这里对任何 class 都试装配，再把这台机框的 class 改成需求 class 混过品类判定
            // ——案例 8 的盒式核心层就是这么被顶成 4 台 4U 机框、价钱翻 1.4 倍的。
            // 现在：框式层照旧装配；盒式层只有「一台盒式机都配不出来」时才给框式参考，
            // 并且必须打上「形态与需求不符」的标记，让结果页置顶提示、由客户明确同意才可交付。
            let is_chassis_line = line.class.as_deref() == Some("chassis");
            let is_box_line = line.class.as_deref() == Some("switch");
            // D-551：全光的 OLT 层也要能装配。机框 OLT 的口全在业务卡上，
            // 不让它走装配，它就只能靠「整机最大分光口数」裸选——那是空壳价。
            let is_olt_line = line.class.as_deref() == Some("olt");
            if !is_chassis_line && !is_box_line && !is_olt_line {
                continue;
            }
            // D-346 / D-344：机框兜底也必须服从本层的工业与网管政策，不能绕回原池拿非工业机框。
            let doc_industrial = demand
                .ctx
                .get("industrial_lines")
                .map(|v| v.split(',').any(|x| x == i.to_string()))
                .unwrap_or(false);
            let industrial_needed = doc_industrial
                || line_requests_industrial(line, &demand.title);
            let line_chassis: Vec<Cand> = chassis_pool
                .iter()
                .filter(|c| {
                    let is_ind = c.supply.get("__industrial").copied().unwrap_or(0.0) > 0.0;
                    is_ind == industrial_needed
                })
                .cloned()
                .collect();
            if line_chassis.is_empty() {
                continue;
            }
            let managed_scope = matches!(
                line.class.as_deref(),
                Some("switch") | Some("olt") | Some("fe_switch") | Some("gateway") | Some("router")
            );
            let line_chassis = if managed_lines.contains(&i) && managed_scope {
                let mf: Vec<Cand> = line_chassis
                    .iter()
                    .filter(|c| c.supply.get("__managed").copied().unwrap_or(0.0) > 0.0)
                    .cloned()
                    .collect();
                if mf.is_empty() { line_chassis } else { mf }
            } else {
                line_chassis
            };
            // 核心 / 汇聚框式：机箱同样要有已验证三层能力（点名型号的行除外）。
            // 放在工业 / 网管过滤之后，成本差与最终候选池同口径；只有 layer2_only=true 才出偏离。
            let line_chassis = if requires_layer3_pool(line)
                && line.models.is_empty()
            {
                let l2_min = line_chassis
                    .iter()
                    .filter(|c| c.supply.get("__layer3").copied().unwrap_or(0.0) <= 0.0)
                    .map(|c| c.cost)
                    .fold(f64::INFINITY, f64::min);
                let l3: Vec<Cand> = line_chassis
                    .iter()
                    .filter(|c| c.supply.get("__layer3").copied().unwrap_or(0.0) > 0.0)
                    .cloned()
                    .collect();
                if l3.is_empty() {
                    notices.push(format!(
                        "{}：需求写的是核心 / 汇聚框式层，但库内没有具备已验证三层（layer3）能力的机框——不拿二层设备顶替",
                        line.label
                    ));
                    continue;
                }
                if line_is_layer2[i] {
                    let l3_min = l3.iter().map(|c| c.cost).fold(f64::INFINITY, f64::min);
                    let delta = if l2_min.is_finite() && l3_min.is_finite() {
                        format!("约 {:.0} 元", (l3_min - l2_min).max(0.0))
                    } else {
                        "按三层机型计".to_string()
                    };
                    notices.push(format!(
                        "[偏离] {}：客户写的是二层，核心 / 汇聚框式层按已验证三层配（成本增加 {}）【需人工确认】",
                        line.label, delta
                    ));
                }
                l3
            } else {
                line_chassis
            };
            let layer_lock = match decision_for(i) {
                Some(GatewayNeed::Locked { model, need, .. }) => Some((model.clone(), *need)),
                _ => None,
            };
            let chassis_view = layer_lock.as_ref().map(|(model, need)| {
                let mut v = line_chassis.clone();
                apply_gateway_capacity(&mut v, model, *need);
                v
            });
            let chassis_src: &[Cand] = chassis_view.as_deref().unwrap_or(&line_chassis);
            // round 342（review 339 P3-339-2，归因拆开）：盒式层走到装配，有两种完全不同的原因，
            // 原来一律写「库里没有能配的盒式机」——第二种情况下这是假话。
            // ①库里真缺：不点名也没盒式机满足；
            // ②点名把池子清空了：库里明明有盒式机满足。
            //
            // round 343（review 342 P3-342-1）：②还要再分一层。池子被点名清空不只「点名机型达不到
            // 硬约束」一条路，**退市/被替代表接走**是最常见的另一条：点名一台 26 口机、硬约束 ≥26，
            // 它明明够，只是已停售、替代表把它换成 24 口那台，24 口过不了 ≥26 —— 原来照样断言
            // 「点名的 X 达不到这一行的硬约束」，等于让客户去放宽一个用不上的条件。
            // 现在逐台判「它为什不在池子里」：退市（替代表）/ 硬约束 / 缺参 / 不在库。
            let mut pin_box_count: Option<usize> = None;
            // (点名的型号们, 逐台原因, 全部退市时的替代目标)
            let mut pin_why: Option<(String, Vec<String>, Option<String>)> = None;
            if is_box_line && !line.models.is_empty() {
                let mut probe = line.clone();
                probe.models.clear();
                let box_pool: Vec<Cand> = cands
                    .iter()
                    .filter(|c| {
                        c.cls.as_deref() == Some("switch")
                            && !is_rigid_chassis(c)
                            && !is_chassis_form(c, &rig.edges)
                    })
                    .cloned()
                    .collect();
                let t_probe = triage(&probe, &box_pool);
                if !t_probe.ok.is_empty() {
                    let mut why: Vec<String> = Vec::new();
                    let mut all_retired = true;
                    let mut retired_to: Option<String> = None;
                    for m in &line.models {
                        let sub = subs
                            .get(&m.to_ascii_uppercase())
                            .and_then(|v| v.iter().find(|s| s.scope == "auto"));
                        if let Some(s) = sub {
                            why.push(format!("{m} 已退市/停售，替代表建议换成 {}", s.to));
                            retired_to = Some(s.to.clone());
                            continue;
                        }
                        all_retired = false;
                        match cands.iter().find(|c| c.sku.eq_ignore_ascii_case(m)) {
                            None => why.push(format!("{m} 不在产品库")),
                            Some(c) => {
                                let t = triage(&probe, std::slice::from_ref(c));
                                if !t.ok.is_empty() {
                                    why.push(format!("{m} 本身过得了这行硬约束，是被这行别的条件挡掉的"));
                                } else if t.blocked > 0 {
                                    why.push(format!("{m} 达不到这行的硬约束"));
                                } else {
                                    why.push(format!("{m} 缺参数、证据不足，核不了"));
                                }
                            }
                        }
                    }
                    pin_box_count = Some(t_probe.ok.len());
                    pin_why = Some((
                        line.models.join(" / "),
                        why,
                        if all_retired { retired_to } else { None },
                    ));
                }
            }
            let mut pin_retired = false;
            if let Some(count) = pin_box_count {
                let (named, why, retired) = pin_why.clone().expect("pin_why 与 pin_box_count 同生");
                match retired {
                    Some(to) => {
                        pin_retired = true;
                        notices.push(pin_retired_note(&line.label, &named, &to, count))
                    }
                    None => notices.push(pin_clash_note(&line.label, &why.join("；"), count)),
                }
            }
            let assembled =
                crate::assemble::assemble_candidates(line, chassis_src, &rig.parts, &rig.edges);
            if assembled.is_empty() {
                continue;
            }
            let label = line.label.clone();
            // D-798：机框层不能只留一台。装配出来第 0 台是「最低成本可装配机框」，
            // 往后按成本递增；`chassis_grade` 记这个位次，三档据此做「性能档升一档」。
            // 只留一台的直接后果是三档拿到同一份清单（机框层只有这一层候选，
            // 三档在同一单候选里排序必然同结果），用户 2026-12-18 复测「三档一样？」即此。
            //
            // D-799（R-30 §5 B2）：**多台只在框式层放行**。盒式兜底装配与 OLT 层仍只注入
            // 第 0 台——那两层本来不是「机框档位」问题，把全部可装机框塞进候选池会让
            // 16 台盒式兜底整体换到更高档机框，整单 +86%，属「为低需求堆高配」。
            let assembled = if line.class.as_deref() == Some("chassis") {
                assembled
            } else {
                assembled.into_iter().take(1).collect()
            };
            let mut t2 = Triage { ok: Vec::new(), unsure: Vec::new(), blocked: 0 };
            let mut any_ok = false;
            let mut first_assembly: Option<String> = None;
            for (grade, mut a) in assembled.into_iter().enumerate() {
                if is_box_line {
                    a.supply.insert("form_ref_only".to_string(), 1.0);
                    // round 342：结果页那句「库里没有能配的盒式机」也要能分开说——
                    // 池子被点名清空和库里真缺，是两回事，不能让结果页把假话说第二遍。
                    if pin_box_count.is_some() {
                        a.supply.insert("pin_clash".to_string(), 1.0);
                    }
                    if pin_retired {
                        a.supply.insert("pin_retired".to_string(), 1.0);
                    }
                }
                // 装配出来的整机标的是 switch，需求写的是 chassis：它就是按这条需求装的，
                // 品类以需求为准，否则刚装好的机框会被「品类不对」二次挡死。
                a.cls = line.class.clone();
                // D-572：装配出来的 OLT 同样受「配配套网关可到 N 台」这条出路约束。
                // 装配件的能力上限来自主机箱，配套网关型号也继承自机箱；这里按锁定型号回填容量，
                // 回填不上就照旧淘汰（→ 整单「容量不足」），不偷偷放过。
                if let Some((model, need)) = &layer_lock {
                    apply_gateway_capacity(std::slice::from_mut(&mut a), model, *need);
                }
                a.supply.insert("chassis_grade".to_string(), grade as f64);
                let mut t_one = triage(line, std::slice::from_ref(&a));
                if t_one.ok.is_empty() {
                    // 装配产物同样过不了时，别把原来那批「证据不足」的候选冲掉。
                    // 案例 8 实测：装配产物是一台机箱，判定卡在「poe 没写」，
                    // 覆盖后用户看到「最接近的是一台机箱」——而真实答案是「8 台同品类里 4 台缺电口数」。
                    t2.unsure.append(&mut t_one.unsure);
                    continue;
                }
                if first_assembly.is_none() {
                    first_assembly = a.assembly.clone();
                }
                any_ok = true;
                t2.ok.append(&mut t_one.ok);
                t2.unsure.append(&mut t_one.unsure);
            }
            if !any_ok {
                // round 342（review 339 顺带）：装配产物自己也没通过校验时，原来照旧说
                // 「下面这台是框式装配」——可这一层最后是「不可交付」，下面根本没有那台。
                // 现在改成如实说：装配也没过，不作为参考方案。
                triages[i].unsure.append(&mut t2.unsure);
                if is_box_line {
                    notices.push(assembly_failed_note(&label));
                }
            } else {
                // D-553：这句只对**盒式层**成立。OLT 层从来不是「盒式需求」——全光这一级本来
                // 就有盒式和机框两种形态，用机框装配是正常方案，打「形态与需求不符」会吓客户
                // 以为方案违规（round 195 实测：装配成功后就是这么打的）。
                if is_box_line {
                    notices.push(form_ref_note(
                        &label,
                        if pin_box_count.is_none() {
                            PinRefCause::Gap
                        } else if pin_retired {
                            PinRefCause::Retired
                        } else {
                            PinRefCause::Clash
                        },
                    ));
                }
                if let Some(note) = first_assembly {
                    notices.push(format!(
                        "{label}：库里没有单机能满足的成品，已按机框装配——{note}"
                    ));
                }
                // 机框层留了多台可装配机框时，公开说清三档怎么取，避免又变成「只有一台」的误读。
                let extra = t2.ok.len().saturating_sub(1);
                if extra > 0 {
                    notices.push(format!(
                        "{label}：机框层有 {} 台可装配机框（按成本递增）；经济 / 均衡档用最低成本那台，性能档升一档机框——不是三档同配置，也不是只有一台可选",
                        t2.ok.len()
                    ));
                }
                // round 249 Q1：装配结果把盒子池的「证据不足」整批冲掉，客户会读到
                // 「淘汰 0 / 证据不足 0 / 可选 1」，看不到「另有一台 3,360 的盒子因为容量
                // 没证据被跳过，补参后可能便宜三万」。这是保守口径的真实代价，必须可见。
                let lost = triages[i].unsure.len();
                triages[i] = t2;
                if lost > 0 {
                    notices.push(format!(
                        "{label}：另有 {lost} 台候选因参数证据不足未参与比较（补参后可能更便宜），本层目前按装配方案出价"
                    ));
                }
            }
        }
    }

    // 族偏好（D-549）：全光单默认全用易光，以太网只作备选。利旧单不强制。
    // 放在机框装配之后，因为装配产物也可能把某层补出来；放打分之前，
    // 因为打分只排不淘汰，让非易光候选进打分就已经输了。
    if demand.optical_ok && !demand.legacy_ethernet {
        let mut fam_notes = apply_optical_preference(&mut triages, &demand.lines, &onu_blocked);
        for (i, line) in demand.lines.iter().enumerate() {
            if let Some(pos) = fam_notes.iter().position(|n| n.contains(&line.label)) {
                let n = fam_notes.remove(pos);
                notices.push(n.clone());
                notes_for[i] = Some(match notes_for[i].take() {
                    Some(prev) => format!("{n}；{prev}"),
                    None => n,
                });
            }
        }
    }

    let scored: Vec<Vec<Scored>> = demand
        .lines
        .iter()
        .zip(triages.iter())
        .map(|(l, t)| score_line(l, &t.ok, cfg))
        .collect();

    // 规则的偏好型号属于哪个品类：用来判断「这条规则是不是给这一层的」。
    // 不做这一步，一条网关规则会在 AP 层报「无法执行」——那是假警报，比不提示更糟。
    let cls_of: BTreeMap<&str, Option<&str>> =
        cands.iter().map(|c| (c.sku.as_str(), c.cls.as_deref())).collect();

    // 整网（多层）案例：**不按层硬套**。案例里记的是一串型号，层与型号的对应顺序
    // 依赖人工清单的书写顺序，拿去对「网关层用哪个」就是瞎猜，猜错比不提示更坏。
    // 所以只把整条案例摆出来供人看，一个字都不参与排序（D-446 的边界仍在：只提示不淘汰）。
    if demand.lines.len() > 1 && !cases.is_empty() {
        if let Some((sim, c)) = best_case(&demand.title, cases, CASE_COVER) {
            notices.push(format!(
                "参考案例 {}（覆盖本需求 {:.0}%）：当时的原始需求「{}」，人工配的是「{}」——整网案例只供对照，不参与淘汰，也不替你改选型",
                c.case_id,
                sim * 100.0,
                c.demand_text,
                c.solution
            ));
        }
    }

        // D-492：全方案受电设备台数（AP / 摄像头），选型期摊 PoE 预算用
    let downstream_units: u32 = demand
        .lines
        .iter()
        .filter(|l| matches!(l.class.as_deref(), Some("ap") | Some("camera")))
        .map(|l| l.qty)
        .sum();

    // round 322：`budget_port_split` 原来对**每一层交换**都拿「全单 AP 台数」当本层下游，
    // 于是汇聚 / 核心也被要求「PoE 预算够带 60 台 AP」：预算为 0 的非 PoE 机型被排到第二组，
    // 带 PoE 的机型排前面——同一份需求只改 AP 台数（30 / 60 台 → 汇聚选带 PoE 的贵机型，
    // 100 台以上 → 又回到便宜的非 PoE 机），价格随 AP 台数跳，逻辑上说不通：
    // AP 只挂在**最靠近终端那层交换**上，只有它才需要按 AP 摊 PoE 预算。
    let poe_layer_idx: Option<usize> = {
        let mut best: Option<(usize, u8)> = None;
        for (i, l) in demand.lines.iter().enumerate() {
            if !matches!(l.class.as_deref(), Some("switch") | Some("chassis")) {
                continue;
            }
            let r = effective_layer(&l.label, l.layer.as_deref())
                .map(layer_rank)
                .unwrap_or(0);
            best = match best {
                // 同层取靠后那行（客户习惯从高到低写，最后一行离终端最近）
                //
                // round 328（自查造单 `t328b_ap40`，P1）：这里原来写的是 `br <= r`，
                // 也就是「新行不比旧的更靠下就保留旧的」→ 一路保留**rank 最大**那行，
                // 最终选中**核心**：40 台 AP 直挂 4 台汇聚时，PoE 预算被摊到核心头上
                // （核心要有 PoE、汇聚反而不要求），端口账于是按 6 口机算、判不可交付。
                // 三园区单（核心/汇聚/接入）同样摊错，只是被 322 的「只摊一层」掩盖了。
                // 现在改成「新行不比旧的更靠上就换掉」，落到 rank 最小的那行；
                // 判不出层位（rank 0）时保持「取最后一行开关层」的旧口径（0 最小，总会换）。
                // round 333（收 review 328 P3-328-1）：已知层位优先于「判不出层位」。
                // 混着写时（先一行「交换机A」不带层词、再一行「接入交换机」），
                // rank 0 最小，上面的 `br >= r` 会让**判不出层位那行**胜出：
                // PoE 预算落到它头上、真正标了接入的那层反而只要求「有 PoE 参数」，
                // 与 `mark_poe_budget_required` 的「该层所有行」口径分叉。
                // rank 0 = 判不出层位，按「最不靠终端」处理：
                //   已知层位（br>0）不被 rank 0 顶掉；
                //   旧的是 rank 0 时继续往后换（保持「取最后一行开关层」的旧口径）；
                //   两层都已知时取 rank 更小（更靠终端）的那行。
                Some((bi, br)) if br > 0 && r == 0 => Some((bi, br)),
                Some((_, 0)) => Some((i, r)),
                Some((_, br)) if r < br => Some((i, r)),
                Some((bi, br)) => Some((bi, br)),
                None => Some((i, r)),
            };
        }
        best.map(|(i, _)| i)
    };
    // round 336（收 review ROUND 329–334 必修 P2-333-1）：原来只有 `poe_layer_idx` **一行**被要求按 AP 摊 PoE，
    // 而 `mark_poe_budget_required` 标的是**该层所有行**。同层写两行接入时（`q2b`）：
    // 第一行选了 349 元非 PoE 机、第二行才带 PoE，事后校验「整层合计够」照过，
    // 同一屏却写着「交换机层已按必须带 PoE 筛」——两处口径分叉。
    // 现在按「该层所有行」摊：每台的 PoE 预留 = 受电总瓦数 ÷ 该层总台数，层内每行口径一致。
    // 与 `mark_poe_budget_required` **逐字同源**：判得出层位 → 只摊「最靠终端那一层」的所有行；
    // 判不出层位（全 rank 0）→ 只摊「最后一个交换行」，不把核心 / 汇聚也拉进 PoE 要求
    // （第一版按 rank 相等处理，把 `t329c_no_layer` 三行全摊上 PoE，经济档 14,271 → 18,897，属过度要求）。
    // 点名了型号的行不参与摊（它带不带 PoE 是客户定的），台数也不进分母：
    // 否则分母偏大、其余行的每台预留被摊薄，到了事后校验反而「不够」。
    let poe_layer_rows: Vec<usize> = poe_layer_rows(demand)
        .into_iter()
        .filter(|&i| demand.lines[i].models.is_empty())
        .collect();
    let poe_layer_units: u32 = poe_layer_rows.iter().map(|&i| demand.lines[i].qty).sum();
let mut sets = Vec::new();
    for tier in Tier::all() {
        let mut rows = Vec::new();
        let mut missing = Vec::new();
        // D-859：独立 AC 按档位阈值决定（经济 ≥200 / 均衡 ≥150 / 性能 ≥100），
        // 未达标档位不出现 AC 行，改由网关内置 AC 管并卡路由模式可管理 AP 数。
        let aps_all: u32 = demand
            .lines
            .iter()
            .filter(|l| matches!(l.class.as_deref(), Some("ap") | Some("optical_ap")))
            .map(|l| l.qty)
            .sum();
        let optical_day = demand.optical_ok
            || demand
                .lines
                .iter()
                .any(|l| matches!(l.class.as_deref(), Some("optical_ap") | Some("olt")));
        let need_ac_pref = demand.ctx.get("need_ac").map(String::as_str);
        let has_auto_ac = demand.lines.iter().any(|l| l.auto_added && l.class.as_deref() == Some("ac"));
        let has_explicit_ac = demand.lines.iter().any(|l| !l.auto_added && l.class.as_deref() == Some("ac"));
        // 用户 2026-12-22 纠正：档位阈值对所有独立 AC 行生效（包括清单里显式写出的 AC 行）；
        // 未达阈值的档位不配独立 AC，改由出口网关内置 AC 管理。
        // 例外：完善需求明确选「要统一管理」；没写 AP 的独立 AC 行保留原意。
        let ac_this_tier = match need_ac_pref {
            Some("true") => true,
            Some("false") => false,
            _ if aps_all == 0 => has_explicit_ac,
            _ if optical_day => aps_all > 200,
            _ => aps_all >= independent_ac_threshold(tier),
        };
        let has_independent_ac = (has_auto_ac || has_explicit_ac) && ac_this_tier;
        let (panel_aps, normal_aps) = demand.lines.iter().filter(|l| l.class.as_deref() == Some("ap")).fold(
            (0_u32, 0_u32),
            |(p, n), l| {
                if is_panel_ap_line(l) {
                    (p + l.qty, n)
                } else {
                    (p, n + l.qty)
                }
            },
        );
        // 只有存在需要网关内置 AC 管理的以太网 AP、且本档没有独立 AC 时才卡网关管理数；
        // 光 AP 单的纳管路径另算，不套用这条。
        let enforce_gw_ac = !has_independent_ac && !optical_day && panel_aps + normal_aps > 0;
        // round 335：本档「受电设备总瓦数」= 各路 AP / 摄像头按**本档最可能选中的那台**的真实功率加总。
        // 取不到功率的机型按每台 25.5 W 兜底（结果页会说明这个数是怎么来的）。
        let poe_w_total: f64 = demand
            .lines
            .iter()
            .enumerate()
            .filter(|(_, l)| matches!(l.class.as_deref(), Some("ap") | Some("camera")))
            .map(|(i, l)| {
                let mut v: Vec<&Scored> = scored[i].iter().collect();
                v.sort_by(|a, b| {
                    let pa = Pick::new(&a.cand.sku, a.score, a.cand.price, a.cand.cost, a.headroom);
                    let pb = Pick::new(&b.cand.sku, b.score, b.cand.price, b.cand.cost, b.headroom);
                    compare(tier, &pa, &pb)
                });
                if tier == Tier::Economy {
                    let tol_here = economy_cost_tolerance(cfg);
                    sort_economy(&mut v, tol_here);
                }
                let w = v.first().and_then(|s| pd_watts(&s.cand.supply)).unwrap_or(POE_RESERVE_W);
                w * f64::from(l.qty)
            })
            .sum();
        for (i, line) in demand.lines.iter().enumerate() {
            // D-859（2026-12-22 收紧）：独立 AC 只在本档达到阈值时出现，
        // 自动补的行和清单显式写的 AC 行都一视同仁；未达标的档位跳过这行，
        // 由出口网关内置 AC 接管（并在下面卡网关路由模式可管理 AP 数）。
        if line.class.as_deref() == Some("ac") && !ac_this_tier {
            if !line.auto_added {
                let why = if need_ac_pref == Some("false") {
                    "按你在完善需求里选的「不用统一管理」".to_string()
                } else {
                    format!(
                        "本档 {} 台 AP 未达独立 AC 阈值（经济档≥200 / 均衡档≥150 / 性能档≥100 台）",
                        aps_all
                    )
                };
                notices.push(format!(
                    "{}档 · {}：{}，不配独立 AC，改由出口网关内置 AC 管理（所选网关须满足路由模式可管理 AP 数）",
                    tier.label(),
                    line.label,
                    why
                ));
            }
            continue;
        }
            if scored[i].is_empty() {
                missing.push(line.label.clone());
                continue;
            }
            // 先按档位排序键排好，再让规则在合规集合内换位
            // 只有最靠终端那层按 AP 摊 PoE 预算，其余交换层按 0（= 不要求）
            let in_poe_layer = poe_layer_rows.contains(&i);
            let units_here = if in_poe_layer { downstream_units } else { 0 };
            let poe_w_here = if in_poe_layer && poe_layer_units > 0 {
                poe_w_total * f64::from(line.qty) / f64::from(poe_layer_units)
            } else {
                0.0
            };
            let mut ordered: Vec<&Scored> = scored[i].iter().collect();
            // 性能档不接收任何数值硬指标容差候选；经济 / 均衡档按 5% / 成本价差 >50% 放宽到 10%。
            if tier == Tier::Performance {
                ordered.retain(|s| tier_accepts_candidate(tier, line, &s.cand));
            }
            // D-798（用户 2026-12-18 拍板「性能档升一档即可，不用升到最高档」）；D-799 收紧边界：
            // ① 只管**框式层**——盒式兜底装配与 OLT 层不参与升档（R-30 §5 B2：16 台盒式兜底
            //    被抬一档，整单 +86%，属「为低需求堆高配」）；
            // ② 升降必须**能力单调**（R-30 §5 B1）：按成本位次升档会出现「更贵却更弱」，
            //    必须槽位 / 整机容量 / 带机量都不低于第 0 台且至少一项更大，否则退回第 0 台。
            let is_chassis_line = line.class.as_deref() == Some("chassis");
            let grade_of = |s: &Scored| s.cand.supply.get("chassis_grade").copied();
            let has_grades = is_chassis_line && ordered.iter().any(|s| grade_of(s).is_some());
            let mut chassis_note: Option<String> = None;
            if has_grades {
                let g0 = ordered.iter().copied().find(|s| grade_of(s) == Some(0.0));
                let mut keep: Vec<&Scored> = Vec::new();
                if tier == Tier::Performance {
                    if let (Some(base), Some(up)) = (
                        g0,
                        ordered.iter().copied().find(|s| grade_of(s) == Some(1.0)),
                    ) {
                        if chassis_upgrade_is_monotonic(&up.cand, &base.cand) {
                            keep.push(up);
                        } else {
                            let txt = "库里第二台可装配机框在槽位 / 容量 / 带机量上并不更强（更贵但更弱），性能档仍按最低成本机框出——没有可升的一档"
                                .to_string();
                            notices.push(format!("{}档 · {}", tier.label(), txt));
                            chassis_note = Some(txt);
                        }
                    }
                }
                if keep.is_empty() {
                    keep = ordered.iter().copied().filter(|s| grade_of(s) == Some(0.0)).collect();
                }
                if !keep.is_empty() {
                    ordered = keep;
                }
            }
            // D-843（用户 2026-12-19 截图投诉「经济 349 / 均衡 380 只差 31 元，均衡不在中间」）：
            // 三档除排序键外还要有**档位成本 / 能力区分**，否则综合分榜样一挑，均衡档会落到
            // 另一台便宜的非网管机上，与「均衡默认网管机型」口径（D-357 / D-363）冲突。
            // 只对普通交换层（盒式、非核心 / 汇聚阶梯、未点名型号）生效：
            //   · 均衡档：默认只选已验证网管机型（客户明说非网管 / 性价比 / 监控供电时例外）；
            //   · 性能档：不配没要求的 PoE 机型，优先「2.5G / 万兆上联」的网管机型（全千兆 + 万兆上联）。
            if demand.lines.len() == 1
                && line.class.as_deref() == Some("switch")
                && line.models.is_empty()
                && !requires_layer3_pool(line)
                && !line_is_layer2[i]
            {
                let managed_of = |s: &Scored| -> bool {
                    s.cand.supply.get("__managed").copied().unwrap_or(0.0) > 0.0
                };
                if tier == Tier::Balanced && !demand_allows_non_managed(demand) {
                    let managed: Vec<&Scored> =
                        ordered.iter().copied().filter(|s| managed_of(s)).collect();
                    if !managed.is_empty() && managed.len() < ordered.len() {
                        notices.push(format!(
                            "均衡档 · {}：按口径默认只选网管机型（{} 台非网管不参与均衡档；客户明说非网管 / 性价比 / 监控供电时除外）",
                            line.label,
                            ordered.len() - managed.len()
                        ));
                        ordered = managed;
                    } else if managed.is_empty() && !ordered.is_empty() {
                        notices.push(format!(
                            "均衡档 · {}：库内这层没有网管机型可选，均衡档退回原候选池按综合分选【需人工确认】",
                            line.label
                        ));
                    }
                }
                if tier == Tier::Performance {
                    let mut pool = ordered;
                    if !line_requests_poe(line, &demand.title) {
                        let no_poe: Vec<&Scored> = pool
                            .iter()
                            .copied()
                            .filter(|s| !has_poe_supply(&s.cand))
                            .collect();
                        if !no_poe.is_empty() && no_poe.len() < pool.len() {
                            notices.push(format!(
                                "性能档 · {}：本层没要求 PoE，按口径不选带 PoE 的机型",
                                line.label
                            ));
                            pool = no_poe;
                        }
                        let fast: Vec<&Scored> = pool
                            .iter()
                            .copied()
                            .filter(|s| cand_has_fast_port(&s.cand))
                            .collect();
                        if !fast.is_empty() && fast.len() < pool.len() {
                            notices.push(format!(
                                "性能档 · {}：按口径优先 2.5G / 万兆上联机型（库内无 24 口 2.5G 时取全千兆 + 万兆上联）",
                                line.label
                            ));
                            pool = fast;
                        }
                    }
                    let managed: Vec<&Scored> =
                        pool.iter().copied().filter(|s| managed_of(s)).collect();
                    if !managed.is_empty() && managed.len() < pool.len() {
                        pool = managed;
                    }
                    ordered = pool;
                }
            }
            // D-856：网关这一层没要求 PoE、且下游有交换层（AP 由交换机供电，不靠网关 PoE）时，
            // 优先非 PoE 网关——否则 10 口 PoE 网关会因为比 10 口非 PoE 便宜而被成本排序选中，
            // 出现「不需要 PoE 却配了 PoE 网关」的过配。端口硬约束仍先过筛，再在合规池里挑。
            if matches!(line.class.as_deref(), Some("gateway") | Some("router"))
                && line.models.is_empty()
                && !line_requests_poe(line, &demand.title)
                && demand
                    .lines
                    .iter()
                    .any(|l| matches!(l.class.as_deref(), Some("switch") | Some("chassis")))
            {
                let no_poe: Vec<&Scored> = ordered
                    .iter()
                    .copied()
                    .filter(|s| !has_poe_supply(&s.cand))
                    .collect();
                if !no_poe.is_empty() && no_poe.len() < ordered.len() {
                    notices.push(format!(
                        "{}档 · {}：本层没要求 PoE，按口径优先非 PoE 网关（剔除 {} 台带 PoE 机型）",
                        tier.label(),
                        line.label,
                        ordered.len() - no_poe.len()
                    ));
                    ordered = no_poe;
                } else if no_poe.is_empty() {
                    notices.push(format!(
                        "{}档 · {}：满足端口门槛的网关都带 PoE，按现有候选池选【需人工确认】",
                        tier.label(),
                        line.label
                    ));
                }
            }
            // D-859：本档不配独立 AC 时，网关内置 AC 必须在路由模式下管得下这些 AP。
            if enforce_gw_ac && matches!(line.class.as_deref(), Some("gateway") | Some("router")) {
                let before = ordered.len();
                let ok: Vec<&Scored> = ordered
                    .iter()
                    .copied()
                    .filter(|s| gateway_ap_manage_ok(&s.cand, panel_aps, normal_aps))
                    .collect();
                if ok.is_empty() {
                    notices.push(format!(
                        "{}档 · {}：本档 AP 数未达独立 AC 阈值，要求出口网关内置 AC 在路由模式下管理 {} 台面板 AP + {} 台普通 AP（NBR 口径：面板 AP 数×0.5 + 普通 AP 数 ≤ 普通 AP 上限），但候选里没有一台达到该管理数——本档出口网关配不出来，需改配独立 AC 或换网关",
                        tier.label(),
                        line.label,
                        panel_aps,
                        normal_aps
                    ));
                    missing.push(format!(
                        "{}（未配独立 AC，无网关满足路由模式可管理 AP 数）",
                        line.label
                    ));
                    continue;
                }
                if ok.len() < before {
                    notices.push(format!(
                        "{}档 · {}：本档不配独立 AC，出口网关须在路由模式下管理 {} 台面板 AP + {} 台普通 AP（NBR 口径：面板 AP 数×0.5 + 普通 AP 数 ≤ 普通 AP 上限），按官网可管理 AP 数剔除 {} 台不足 / 未登记的网关",
                        tier.label(),
                        line.label,
                        panel_aps,
                        normal_aps,
                        before - ok.len()
                    ));
                    ordered = ok;
                }
            }
            // D-875：网关这一层没要求无线（也未点名无线路由 / 无线网关）时，优先非无线网关——
            // 否则带 Wi-Fi 的路由器会因为「带机量高一档」在均衡 / 性能档被选中，出现
            // 「只做有线出口 / SD-WAN，却配了无线路由器」的过配。
            if matches!(line.class.as_deref(), Some("gateway") | Some("router"))
                && line.models.is_empty()
                && !line_requests_wireless_gateway(line, &demand.title)
            {
                let wired: Vec<&Scored> = ordered
                    .iter()
                    .copied()
                    .filter(|s| !has_wifi_supply(&s.cand))
                    .collect();
                if !wired.is_empty() && wired.len() < ordered.len() {
                    notices.push(format!(
                        "{}档 · {}：本层没要求无线，按口径优先非无线路由网关（剔除 {} 台带 Wi-Fi 机型）",
                        tier.label(),
                        line.label,
                        ordered.len() - wired.len()
                    ));
                    ordered = wired;
                } else if wired.is_empty() && !ordered.is_empty() {
                    notices.push(format!(
                        "{}档 · {}：满足条件的网关都带无线功能，按现有候选池选【需人工确认】",
                        tier.label(),
                        line.label
                    ));
                }
            }
            // D-857 / D-858：网关层按带机量拉开三档，不再三档共用同一台：
            //  - 面板 AP 场景（apply_terminal_capacity 写入 panel_ap_units / panel_gateway_base）：
            //    经济 2 台终端/AP、均衡 3～4、性能 5～8，取带机量落在估算区间或离区间最近的机型；
            //  - 其余（吸顶 AP / 显式终端数）：经济＝最低档、均衡＝高一档、性能＝最低档 1～2 倍内最高档。
            // 同一容量有多台机型时由档位排序在组内挑；档位差写入提示；上限仍受硬约束卡。
            if matches!(line.class.as_deref(), Some("gateway") | Some("router"))
                && line.models.is_empty()
                && ordered.len() > 1
            {
                let cap_of = |s: &Scored| -> f64 {
                    s.cand.supply.get("client_capacity").copied().unwrap_or(0.0)
                };
                let panel_units = demand
                    .ctx
                    .get("panel_ap_units")
                    .and_then(|v| v.trim().parse::<f64>().ok())
                    .filter(|v| *v > 0.0)
                    .unwrap_or(0.0);
                if panel_units > 0.0 {
                    let base = demand
                        .ctx
                        .get("panel_gateway_base")
                        .and_then(|v| v.trim().parse::<f64>().ok())
                        .unwrap_or(0.0);
                    let (lo, hi, rate) = match tier {
                        Tier::Economy => {
                            let t = base + (panel_units * 2.0).ceil();
                            (t, t, "2")
                        }
                        Tier::Balanced => (
                            base + (panel_units * 3.0).ceil(),
                            base + (panel_units * 4.0).ceil(),
                            "3～4",
                        ),
                        Tier::Performance => (
                            base + (panel_units * 5.0).ceil(),
                            base + (panel_units * 8.0).ceil(),
                            "5～8",
                        ),
                    };
                    let dist = |cap: f64| -> f64 {
                        if cap < lo - 1e-9 {
                            lo - cap
                        } else if cap > hi + 1e-9 {
                            cap - hi
                        } else {
                            0.0
                        }
                    };
                    // 先取落在估算区间内的；区间内没有时优先取“向上覆盖下界”的最小容量，
                    // 避免为了绝对距离更近而选一台低于下界、带不动的网关；全在下方才取最高那档。
                    let in_range: Vec<&Scored> = ordered
                        .iter()
                        .copied()
                        .filter(|s| dist(cap_of(s)) <= 1e-9)
                        .collect();
                    let picked: Vec<&Scored> = if !in_range.is_empty() {
                        in_range
                    } else {
                        let above = ordered
                            .iter()
                            .copied()
                            .filter(|s| cap_of(s) > hi + 1e-9)
                            .min_by(|a, b| cap_of(a).partial_cmp(&cap_of(b)).unwrap_or(std::cmp::Ordering::Equal));
                        if let Some(a) = above {
                            ordered
                                .iter()
                                .copied()
                                .filter(|s| (cap_of(s) - cap_of(a)).abs() <= 1e-9)
                                .collect()
                        } else {
                            let below = ordered
                                .iter()
                                .copied()
                                .filter(|s| cap_of(s) < lo - 1e-9)
                                .max_by(|a, b| cap_of(a).partial_cmp(&cap_of(b)).unwrap_or(std::cmp::Ordering::Equal));
                            below
                                .map(|b| {
                                    ordered
                                        .iter()
                                        .copied()
                                        .filter(|s| (cap_of(s) - cap_of(b)).abs() <= 1e-9)
                                        .collect()
                                })
                                .unwrap_or_default()
                        }
                    };
                    if !picked.is_empty() && picked.len() < ordered.len() {
                        let band = if (hi - lo).abs() < 1e-9 {
                            format!("{lo:.0}")
                        } else {
                            format!("{lo:.0}～{hi:.0}")
                        };
                        notices.push(format!(
                            "{}档 · {}：面板 AP {:.0} 台按每台 {} 个终端估带机量 {band} 个，选用带机量接近该区间的机型（优先落在区间内，区间无货时取向上覆盖下界的最小容量；本层合规候选最低 {:.0} 个）",
                            tier.label(),
                            line.label,
                            panel_units,
                            rate,
                            ordered.iter().map(|s| cap_of(s)).fold(f64::INFINITY, f64::min)
                        ));
                        ordered = picked;
                    }
                } else {
                    let min_cap = ordered.iter().map(|s| cap_of(s)).fold(f64::INFINITY, f64::min);
                    let mut caps: Vec<f64> = ordered
                        .iter()
                        .map(|s| cap_of(s))
                        .filter(|c| c.is_finite() && *c > 0.0)
                        .collect();
                    caps.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                    caps.dedup_by(|a, b| (*a - *b).abs() <= 1e-9);
                    let target = match tier {
                        Tier::Economy => None,
                        Tier::Balanced => caps.iter().copied().find(|c| *c > min_cap + 1e-9),
                        Tier::Performance => {
                            let upper = min_cap * 2.0 + 1e-9;
                            caps.iter()
                                .copied()
                                .filter(|c| *c > min_cap + 1e-9 && *c <= upper)
                                .fold(None, |acc: Option<f64>, c| Some(acc.map_or(c, |a| a.max(c))))
                        }
                    };
                    if let Some(target) = target.filter(|t| *t > min_cap + 1e-9) {
                        let picked: Vec<&Scored> = ordered
                            .iter()
                            .copied()
                            .filter(|s| (cap_of(s) - target).abs() <= 1e-9)
                            .collect();
                        if !picked.is_empty() && picked.len() < ordered.len() {
                            notices.push(format!(
                                "{}档 · {}：按档位选用带机量 {:.0} 个终端的机型（本层合规候选最低档 {:.0} 个；经济档用最低档）",
                                tier.label(),
                                line.label,
                                target,
                                min_cap
                            ));
                            ordered = picked;
                        }
                    }
                }
            }
            // D-357（三档定义）：无线 AP 层也要按档位拉开代际，不能三档都拿最便宜的老 AP：
            // 经济档 Wi-Fi 5 起、均衡档 Wi-Fi 6、性能档 Wi-Fi 7（2.5G 上联）；
            // 只在库内确有该代际候选时收紧，没有就退回原池并出声，不淘汰唯一可用方案。
            if line.class.as_deref() == Some("ap") && line.models.is_empty() {
                let want_wifi = match tier {
                    Tier::Economy => 5.0,
                    Tier::Balanced => 6.0,
                    Tier::Performance => 7.0,
                };
                let wifi_of = |s: &Scored| s.cand.supply.get("wifi_standard").copied();
                if ordered.iter().any(|s| wifi_of(s).is_some()) {
                    let picked: Vec<&Scored> = ordered
                        .iter()
                        .copied()
                        .filter(|s| wifi_of(s).is_some_and(|v| v >= want_wifi))
                        .collect();
                    if !picked.is_empty() && picked.len() < ordered.len() {
                        notices.push(format!(
                            "{}档 · {}：按档位口径优先 Wi-Fi {} 及以上机型（剔除 {} 台更低代际）",
                            tier.label(),
                            line.label,
                            want_wifi as u8,
                            ordered.len() - picked.len()
                        ));
                        ordered = picked;
                    } else if picked.is_empty() {
                        notices.push(format!(
                            "{}档 · {}：库内没有 Wi-Fi {} 及以上机型，本档退回原候选池按综合分选【需人工确认】",
                            tier.label(),
                            line.label,
                            want_wifi as u8
                        ));
                    }
                }
            }
            ordered.sort_by(|a, b| {
                let pa = Pick::new(&a.cand.sku, a.score, a.cand.price, a.cand.cost, a.headroom);
                let pb = Pick::new(&b.cand.sku, b.score, b.cand.price, b.cand.cost, b.headroom);
                compare(tier, &pa, &pb)
            });
            // D-540（用户 2026-12-09 拍板「恢复容差本意」，取代 D-534 的「容差内也只按成本」）：
            // 成本容差带内按**综合分**挑更贴合的机型，分数相同按成本升序；带外按成本升序垫后。
            // 报价不参与任何比较（R-32 / D-257 / D-343 原样成立）。
            if tier == Tier::Economy {
                let tol_here = economy_cost_tolerance(cfg);
                sort_economy(&mut ordered, tol_here);
            }
            // D-492：接入层的 PoE 预算要够带下游。这是**选型期**的判据，事后校验用的是
            // 型号真值（见 plan_network）。这里只把"预算够的"排到前面，不淘汰——
            // 因为一台差 20W 的机型仍然可能通得过事后校验（真值比预留低），
            // 直接淘汰会把本来能用的方案筛掉。
            // 预留口径：按每台受电设备 25.5 W（巴掌大的吸顶 AP 的常见值）摊到本层每台交换机。
            // 这是**假设**，结果页会说清楚「接入层按每台 X W 预留」。
            // D-521（round 180 判否的返工）：预算够不够是**不可跨越的线**。
            // 原实现把「口数贴合」的分区放在预算分区之后、覆盖整张有序表，
            // 结果 8 口机（便宜不到哪去、PoE 只有 240W）被顶到 24 口机（370W）前面，
            // 带 12 个 AP 时整单直接不可交付——能带的机器就在候选里躺着。
            // 现在先按「预算够 / 预算不够」切成两组，口数贴合只在**每组内部**排，不跨线。
            // D-526：容量满足的优先，都不满足时缺口小的优先（降档降到最接近的档位）
            let perf_groups = perf_split(ordered, line);
            let apply_fit = line.class.as_deref() != Some("chassis");
            let ordered: Vec<&Scored> = perf_groups
                .into_iter()
                .flat_map(|pg| {
                    budget_port_split(&pg, line, units_here, poe_w_here)
                        .into_iter()
                        .flat_map(|g| {
                            if !apply_fit {
                                return g;
                            }
                            // D-585（2026-12-12 用户拍板）：超配线从 2.0 倍收到 1.5 倍。
                            // 26 口需求配 48 口机是 1.85 倍，原来夹在缝里不降档、成本多 68%。
                            order_by_port_fit(g, line)
                        })
                        .collect::<Vec<_>>()
                })
                .collect();
            let mut names: Vec<String> = ordered.iter().map(|s| s.cand.sku.clone()).collect();
            // D-799（用户 2026-12-18 投诉「经济档型号比均衡 / 性能还高」「均衡和性能是同一个型号」）：
            // 核心 / 汇聚层的三档不能都在同一张综合分榜上取第一名——分数相同就三档同机，
            // 而「综合分最高」并不等于「档位更高」。这里改按**成本阶梯**取档：
            // 合规池内按成本升序（同价按型号名兜底，保证确定性）排成第 1 / 2 / 3 台，
            // 经济取第 1 台、均衡第 2 台、性能第 3 台；池内不足 3 台时停在最后一台并出声。
            if requires_layer3_pool(line) && line.class.as_deref() == Some("switch") && line.models.is_empty() {
                // 阶梯只在「期望项同样满足」的机型之间爬（D-526 优先于本档位规则）：
                // 容量 / 带机量这类软期望能达标的机型，不许因为便宜就被排到后面；
                // 先取缺失项最少的一组，再在这一组里按成本升序排档。
                let miss_count = |c: &Cand| -> usize {
                    line.expect
                        .iter()
                        .filter(|e| {
                            if e.demand <= 0.0 {
                                return false;
                            }
                            match c.supply.get(&e.slot) {
                                Some(v) => *v < e.demand,
                                None => true,
                            }
                        })
                        .count()
                };
                let min_miss = ordered.iter().map(|s| miss_count(&s.cand)).min().unwrap_or(0);
                if min_miss > 0 {
                    // 一台满足期望项的都没有：这时「档位」不该再拉开——库内本来就没有更强的
                    // 那一档，硬按成本爬只会把客户推到更差的机型上（D-526 兜底取缺口最小的）。
                    notices.push(format!(
                        "{}档 · 核心 / 汇聚层库内没有满足全部期望项的机型，档次无法按成本阶梯拉开，按最接近的机型出【需人工确认】",
                        tier.label()
                    ));
                }
                let mut by_cost: Vec<&Scored> = ordered
                    .iter()
                    .copied()
                    .filter(|s| min_miss == 0 && miss_count(&s.cand) == min_miss)
                    .collect();
                by_cost.sort_by(|a, b| {
                    a.cand
                        .cost
                        .partial_cmp(&b.cand.cost)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| a.cand.sku.cmp(&b.cand.sku))
                });
                let mut ladder: Vec<&Scored> = Vec::new();
                for s in by_cost {
                    if !ladder.iter().any(|x| x.cand.sku == s.cand.sku) {
                        ladder.push(s);
                    }
                }
                // 成本阶梯不能脱离「接得下」：本层以下还有多少台设备要接，机型端口总数就得
                // 覆盖得住（下联台数 + 1 个上联）。案例1 的核心层不写端口要求，只按成本升序
                // 会把 6 电口机型排成第 1 台，整档直接接不上（UPLINK_NONE 不可交付）。
                let my_rank = effective_layer(&line.label, line.layer.as_deref())
                    .map(layer_rank)
                    .unwrap_or(layer_rank("core"));
                // 只算**紧邻下一层**的台数：三层网络里核心接的是汇聚，不是几十台接入。
                // 把下面所有层加总会把「核心要接 45 台接入」当成事实，把 24 口机全筛掉。
                let rank_of = |l: &LineSpec| -> u8 {
                    effective_layer(&l.label, l.layer.as_deref())
                        .map(layer_rank)
                        .unwrap_or(0)
                };
                let below_rank = demand
                    .lines
                    .iter()
                    .map(&rank_of)
                    .filter(|&r| r < my_rank)
                    .max();
                let below: u32 = match below_rank {
                    Some(r) => demand
                        .lines
                        .iter()
                        .filter(|l| rank_of(l) == r)
                        .map(|l| l.qty)
                        .sum(),
                    None => 0,
                };
                // R-30 §7 B5：端口总数不能把 `copper_ports` 与 `copper_gige_ports` 相加——
                // 本仓既有口径是「同一台机的电口数取最大」（一台 24 口机两个槽位都写 24，
                // 相加会算成 48）；光口也必须用库里真有的槽位 `fiber_ports` / `fiber_10g_ports`
                // （`sfp_*` 在库内 0 行，拿它求和等于光口全部按 0 计）。
                let ports = |c: &Cand| -> f64 {
                    let copper = [
                        "copper_ports",
                        "copper_gige_ports",
                        "copper_2_5g_ports",
                        "copper_10g_ports",
                    ]
                    .iter()
                    .filter_map(|k| c.supply.get(*k).copied())
                    .fold(0.0_f64, f64::max);
                    let fiber: f64 = ["fiber_ports", "fiber_10g_ports"]
                        .iter()
                        .filter_map(|k| c.supply.get(*k).copied())
                        .sum();
                    copper + fiber
                };
                // 本层自己的端口硬约束（写了「24 口」）也算需求侧的下限，二者取大。
                let own_need = line
                    .hard
                    .iter()
                    .filter_map(|r| match r.kind {
                        Kind::AtLeast(v)
                            if r.slot == "copper_ports" || r.slot == "copper_gige_ports" =>
                        {
                            Some(v)
                        }
                        _ => None,
                    })
                    .fold(0.0_f64, f64::max);
                let need_ports = (f64::from(below) + 1.0).max(own_need);
                if below > 0 {
                    let fit: Vec<&Scored> =
                        ladder.iter().copied().filter(|x| ports(&x.cand) >= need_ports).collect();
                    if !fit.is_empty() && fit.len() < ladder.len() {
                        notices.push(format!(
                            "{}档 · 核心 / 汇聚层按成本阶梯排档前先按「接得下」过滤：本层以下 {} 台设备，端口总数需 ≥ {:.0}，剔除端口不够的机型",
                            tier.label(),
                            below,
                            need_ports
                        ));
                        ladder = fit;
                    }
                }
                // 三档取档（R-30 §7 B7）：经济＝成本第 1 台；均衡＝第 2 台；性能＝**能力最强的一档**，
                // 但不超过「接得下」所需的 1.5 倍端口（D-585 超配线；核心层也别买一台 48 口机顶 24 口需求），
                // 也不低于均衡档。原来固定取第 3 台，会把性能档锁在「成本前三」，案例9 的性能档
                // 因此从 2.5G + 6 万兆降到千兆 + 4 万兆，属档位能力下降。
                let idx = match tier {
                    Tier::Economy => 0,
                    Tier::Balanced => 1.min(ladder.len().saturating_sub(1)),
                    Tier::Performance => {
                        let cap = if need_ports > 0.0 { need_ports * 1.5 } else { f64::INFINITY };
                        let mut best = ladder.len().saturating_sub(1);
                        for (i, s) in ladder.iter().enumerate() {
                            if ports(&s.cand) <= cap {
                                best = i;
                            }
                        }
                        best.max(1.min(ladder.len().saturating_sub(1)))
                    }
                };
                if let Some(pick) = ladder.get(idx).or_else(|| ladder.last()).copied() {
                    let first = ladder.first().map(|x| x.cand.cost).unwrap_or(0.0);
                    notices.push(format!(
                        "{}档 · 核心 / 汇聚层按成本阶梯取档（D-799）：合规池 {} 台，本档取成本第 {} 台（成本 {:.0} 元{}）",
                        tier.label(),
                        ladder.len(),
                        ladder.len().min(idx + 1),
                        pick.cand.cost,
                        if pick.cand.cost - first > 0.5 {
                            format!("，比最低成本机型高 {:.0} 元", pick.cand.cost - first)
                        } else {
                            String::new()
                        }
                    ));
                    if ladder.len() <= idx {
                        notices.push(format!(
                            "{}档 · 核心 / 汇聚层合规机型只有 {} 台，三档已到顶，本档与低档同机——库内没有更强的一档【需人工确认】",
                            tier.label(),
                            ladder.len()
                        ));
                    }
                    // 用户 2026-12-18 第三个疑点「配的根本不是核心交换机」：库里能过核心 / 汇聚准入的
                    // 机型全在同一个产品族时，必须把「这一族是什么、要真核心得另买」说出来，
                    // 而不是让客户自己从型号名去猜（R-03：只说族名，不写品牌）。
                    if tier == Tier::Economy {
                        let fams: Vec<String> =
                            ladder.iter().filter_map(|x| x.cand.series.clone()).collect();
                        if let Some(first) = fams.first() {
                            if fams.iter().all(|f| f == first) && fams.len() >= 3 {
                                notices.push(format!(
                                    "核心 / 汇聚层：库内能过准入的 {} 台机型全部属于「{}」族（同族内按成本阶梯排档），库内没有企业级核心（双主控 / 双电源）机型；本方案出的是库内最强可用的三层交换机，真要企业级核心需另行采购并单独核价【需人工确认】",
                                    fams.len(),
                                    first
                                ));
                            }
                        }
                    }
                    names = vec![pick.cand.sku.clone()];
                }
            }
            // 案例参考：只在单层需求里用。整网案例里记的是一个型号，
            // 拿来对「网关层」还是「AP 层」都是瞎猜，猜错比不提示更坏。
            if demand.lines.len() == 1 && !cases.is_empty() {
                let text = format!("{} {}", demand.title, line.label);
                if let Some((sim, c)) = best_case(&text, cases, CASE_COVER) {
                    let model = c.solution.trim();
                    if let Some(pos) = names.iter().position(|m| m == model) {
                        if pos > 0 {
                            let m = names.remove(pos);
                            names.insert(0, m);
                            notices.push(format!(
                                "{}档 · 参考案例 {}（这条老案例覆盖了本需求 {:.0}%）：{} → 人工配的是 {}",
                                tier.label(),
                                c.case_id,
                                sim * 100.0,
                                if c.scene.is_empty() { c.demand_text.as_str() } else { c.scene.as_str() },
                                model
                            ));
                        }
                    }
                }
            }
            // 只把「管这一层」的规则交给本层：型号品类与层级品类不同的规则直接跳过
            let layer_prefs: Vec<ictwb_match::prefer::Preference> = prefs
                .iter()
                .filter(|p| {
                    if p.is_attr() {
                        return true; // D-854：参数偏好可能命中任意品类，由候选事实自行判断
                    }
                    match (line.class.as_deref(), cls_of.get(p.prefer.as_str()).copied().flatten()) {
                        (Some(want), Some(have)) => want == have,
                        _ => true, // 任一侧判不出就不排除，交给 rank 如实报告
                    }
                })
                .cloned()
                .collect();
            let matches_attr = |sku: &str, spec: &ictwb_match::prefer::AttrSpec| {
                cands
                    .iter()
                    .find(|c| c.sku == sku)
                    .is_some_and(|c| spec.any_of.iter().any(|cond| cand_matches_attr(c, cond)))
            };
            // D-418：经济档规则首选比本层合规最低成本贵 20% 及以上时退回引擎排序，
            // 并标「为控预算偏离规则 R-xxx」；均衡 / 性能档不受这条预算让位。
            let economy_budget_floor = if tier == Tier::Economy {
                names
                    .iter()
                    .filter_map(|sku| cands.iter().find(|c| c.sku == *sku).map(|c| c.cost))
                    .filter(|c| c.is_finite() && *c > 0.0)
                    .fold(f64::INFINITY, f64::min)
            } else {
                f64::INFINITY
            };
            let over_budget = |sku: &str| -> bool {
                if tier != Tier::Economy || !economy_budget_floor.is_finite() {
                    return false;
                }
                let Some(target) = cands.iter().find(|c| c.sku == sku) else {
                    return false;
                };
                target.cost >= economy_budget_floor * 1.2 - 1e-9
            };
            let (after, log) = ictwb_match::prefer::rank_with_facts(
                &names,
                &layer_prefs,
                &demand.ctx,
                over_budget,
                matches_attr,
            );
            for d in &log {
                if let Some(msg) = d.why.notice(&d.rule_id) {
                    notices.push(format!("{}档 · {}", tier.label(), msg));
                }
            }
            let head = after.first().cloned().unwrap_or_default();
            // 规则换掉了榜首就明说：换了谁、贵多少。用户要知道自己那条规则的代价，
            // 而不是打开方案发现价格变了却不知道为什么（D-418 的预算取舍也靠这条看得见）。
            if let Some(engine_first) = names.first() {
                if &head != engine_first {
                    let price = |m: &str| {
                        cands.iter().find(|c| c.sku == m).map(|c| c.price).unwrap_or(0.0)
                    };
                    let delta = price(&head) - price(engine_first);
                    let rid = log
                        .iter()
                        .find(|d| d.why == ictwb_match::prefer::Why::Hit)
                        .map(|d| d.rule_id.clone())
                        .unwrap_or_else(|| "（未知）".into());
                    notices.push(format!(
                        "{}档 · 规则 {} 把 {} 换为 {}（单价 {:+.2} 元/台）",
                        tier.label(),
                        rid,
                        engine_first,
                        head,
                        delta
                    ));
                }
            }
            let s = scored[i]
                .iter()
                .find(|x| x.cand.sku == head)
                .or_else(|| ordered.first().map(|x| &**x))
                .expect("至少一个候选");
            // D-798：升档要能算清代价。取第 1 台的档写下与第 0 台的成本差，
            // 页脚与行内各写一次——不然客户只看到「性能档贵了」，不知道贵在哪。
            // D-799（R-30 §5 B3）：差价必须按「每台 + 本层合计」写，不能只写每台差额——
            // 16 台的层每台 +7408，整单其实是 +118528，只写每台会被读成整单。
            if let Some(g) = grade_of(s) {
                if g >= 1.0 {
                    if let Some(base) = scored[i].iter().find(|x| grade_of(x) == Some(0.0)) {
                        let delta_unit = s.cand.cost - base.cand.cost;
                        let total = delta_unit * f64::from(line.qty);
                        let txt = format!(
                            "性能档按口径机框升一档（D-798）：比最低成本机框（{}）每台成本 +{:.0} 元、本层 {} 台合计 +{:.0} 元；差价换的是槽位 / 容量 / 带机量三项都不低于低档、至少一项更大，留给扩容【需人工确认】",
                            base.cand.sku, delta_unit, line.qty, total
                        );
                        notices.push(format!("{}档 · {}", tier.label(), txt));
                        chassis_note = Some(txt);
                    }
                }
            }
            let sub_to = substitution_event(line, subs).map(|(_, to)| to);
            rows.push(PlanRow {
                label: line.label.clone(),
                layer: line.layer.clone(),
                qty: line.qty,
                cand: s.cand.clone(),
                score: s.score,
                headroom: s.headroom,
                sub_to,
                auto_added: line.auto_added,
                note: {
                    let base = with_evidence(notes_for[i].clone(), line, &s.cand);
                    let base = match (base, soft_feature_deviation_note(line, &s.cand)) {
                        (Some(b), Some(dev)) => Some(format!("{b}；{dev}")),
                        (None, Some(dev)) => Some(dev),
                        (b, None) => b,
                    };
                    let min_strict_here = min_strict_compliant_cost(line, scored[i].iter().map(|x| &x.cand));
                    let base = match (base, hard_tolerance_deviation_note(line, &s.cand, min_strict_here)) {
                        (Some(b), Some(dev)) => Some(format!("{b}；{dev}")),
                        (None, Some(dev)) => Some(dev),
                        (b, None) => b,
                    };
                    // D-572 ⑤：容量靠配套网关达成的行，必须在**行内**写清「靠谁、官网怎么写的」，
                    // 不许只写页脚——客户是逐行比价的，页脚读不到这一行的容量从哪来。
                    let gateway_note = match &s.cand.gateway_lock {
                        None => base,
                        Some(model) => {
                            let cap = s
                                .cand
                                .supply
                                .get("onu_access_max_with_gateway")
                                .copied()
                                .unwrap_or(0.0);
                            // 「本单要多少」必须取**点数需求**，不能取行台数（OLT 只有 1 台）
                            let need = line
                                .hard
                                .iter()
                                .find(|r| r.slot == "onu_access_max")
                                .and_then(|r| match r.kind {
                                    Kind::AtLeast(v) => Some(v),
                                    _ => None,
                                })
                                .unwrap_or(0.0);
                            let txt = format!(
                                "本档容量由 {model} 配套达成（官网口径：配该网关可到 {cap:.0} 台，本单要 {need:.0} 台），网关型号锁定、不可替换"
                            );
                            Some(match base {
                                Some(b) => format!("{b}；{txt}"),
                                None => txt,
                            })
                        }
                    };
                    // D-798：机框升一档这件事必须写在行内——客户逐行比价，只在页脚说等于没说。
                    match (&gateway_note, &chassis_note) {
                        (Some(b), Some(c)) => Some(format!("{b}；{c}")),
                        (None, Some(c)) => Some(c.clone()),
                        _ => gateway_note,
                    }
                },
            });
        }
        // D-561（round 200 Q3，P2）：接入层落成 ONU 之后，汇聚层其实没有下游可聚。
        // ONU 挂在分光器上，一级以太网交换机既接不到 OLT（ONU 不给下游供上联），
        // 下面也没有交换机——它是一台两头不接的孤立设备，231 元的「便宜汇聚」纯属多余。
        // 现在把这种矛盾直接说出来，让客户决定删这一行还是把接入改成以太网交换机。
        // D-569（round 210 审查）：这里原来只看名字，层位改了名字没改就漏掉；
        // 现在和 ONU 闸共用 `effective_layer`。
        let kind_of = |r: &PlanRow| effective_layer(&r.label, r.layer.as_deref());
        if rows
            .iter()
            .any(|r| matches!(kind_of(r), Some("aggregation") | Some("core")))
        {
            let access: Vec<&PlanRow> = rows
                .iter()
                .filter(|r| matches!(kind_of(r), Some("access")))
                .collect();
            if !access.is_empty() && access.iter().all(|r| r.cand.cls.as_deref() == Some("onu")) {
                notices.push(format!(
                    "{}档 · 需求矛盾：接入层已经落成 ONU（挂分光器上），汇聚层没有可汇聚的下游设备——\
                     要么删掉汇聚这一行，要么把接入改成以太网交换机；现在配的这台汇聚是孤立设备",
                    tier.label()
                ));
            }
        }
        let orphans = orphan_guard(&rows, rig);
        sets.push(PlanSet { tier, rows, missing, orphans });
    }
    (triages, sets, notices)
}


// ── 案例库参考（D-446，原型「规则与案例」页的案例部分） ────────────────────

/// 相似度下限：**客户这句话里有多少内容，在这条老案例里出现过**。
///
/// 这里换过一次度量（N-173-3）。原先用 Jaccard（交集/并集），被审查打回：
/// Jaccard 有集合大小上界 `J ≤ |Q|/|C|`，查询侧是「标题+层名」只有十来个二元组、
/// 案例侧中位四十个，于是 **63/200 在数学上就够不着 0.2**，短句实测最高只有 0.06。
/// 阈值调多低都救不回来——是度量对长短不对称，不是阈值的事。
///
/// 改成查询侧包含度 `|Q∩C| / |Q|`：问的不是「两条有多像」，而是
/// **「这条老案例覆盖了我这句话的多少」**。短查询不再吃亏，语义也对得上用途。
/// 0.5 的来历：一半以上的字面片段能在案例里找到，才算同一类活；低于这个值
/// 通常是只撞了「办公室」「无线」这类高频词。
pub const CASE_COVER: f64 = 0.5;

/// `case_lib` 的一行（只取能用于参考的字段）。
#[derive(Clone, Debug)]
pub struct CaseRef {
    pub case_id: String,
    pub scene: String,
    pub demand_text: String,
    pub solution: String,
    pub sim: f64,
}

/// 取可作参考的案例：verified + level ≥ 1。weak / audit 不进这里——
/// 它们在库里有留存价值，但没到能拿来影响排序的程度。
pub fn load_cases(db: &ictwb_db::Db) -> Vec<CaseRef> {
    load_cases_excluding(db, "")
}

/// 同 `load_cases`，但排除 `source` 里含指定字样的案例。
///
/// 存在的理由很实在：**当前案例库唯一的来源就是 golden 评测集**。
/// 拿来做「参考」等于把考题答案贴在考场上——引擎选中它不代表它会配，
/// 只代表它读过答案。所以默认调用要传 `"golden案例集"` 把它排掉，
/// 只有明确想复现某条历史裁定时才放行（见 `--use-golden-cases`）。
pub fn load_cases_excluding(db: &ictwb_db::Db, exclude_source: &str) -> Vec<CaseRef> {
    let conn = db.connection();
    let mut stmt = match conn.prepare(
        "SELECT case_id, scene, demand_text, solution
           FROM case_lib
          -- verified（逐单核过）与 audit（抽检核过）都能当参考；weak 只是记了一笔，不作参考。
          -- 真实成交案例绝大多数只能做到 audit，只认 verified 等于把真实案例全挡在门外
          -- （案例10 实测：导进去了 1 条，配单时仍报「可用 0 条」）。
          WHERE channel IN ('verified', 'audit') AND level >= 1
            AND solution IS NOT NULL AND solution <> ''
            AND (?1 = '' OR source IS NULL OR instr(source, ?1) = 0)",
    ) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let it = stmt.query_map([exclude_source], |r| {
        Ok(CaseRef {
            case_id: r.get::<_, String>(0)?,
            scene: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
            demand_text: r.get::<_, String>(2)?,
            solution: r.get::<_, String>(3)?,
            sim: 0.0,
        })
    });
    match it {
        Ok(rows) => rows.filter_map(Result::ok).collect(),
        Err(_) => Vec::new(),
    }
}

/// 字符二元组。中文没空格可分，"酒店130间客房" 与 "酒店130间" 的二元组重合度
/// 天然比字符级 Jaccard 稳定，也比整串相等宽松——不需要分词器。
fn bigrams(s: &str) -> std::collections::BTreeSet<String> {
    let cs: Vec<char> = s.chars().filter(|c| !c.is_whitespace()).collect();
    if cs.len() < 2 {
        return cs.iter().map(|c| c.to_string()).collect();
    }
    cs.windows(2).map(|w| w.iter().collect()).collect()
}

/// 找最相似的一条案例。比的是「场景 + 需求原文」的并集，
/// 因为有人把场景写在场景列、有人写进需求正文，只比一列会漏。
/// 返回 `(相似度, 案例)`：相似度要能显示给用户，不能默默用掉。
fn inter_of(text: &str, c: &CaseRef) -> usize {
    let t = bigrams(text);
    let cg = bigrams(&format!("{} {}", c.scene, c.demand_text));
    t.intersection(&cg).count()
}

pub fn best_case<'a>(text: &str, cases: &'a [CaseRef], floor: f64) -> Option<(f64, &'a CaseRef)> {
    let t = bigrams(text);
    if t.is_empty() {
        return None;
    }
    let mut best: Option<(f64, &CaseRef)> = None;
    for c in cases {
        let cg = bigrams(&format!("{} {}", c.scene, c.demand_text));
        if cg.is_empty() {
            continue;
        }
        let inter = t.intersection(&cg).count() as f64;
        // 分母是查询侧自身大小：问「这条案例覆盖了我多少」，不是「两条多像」
        let cover = inter / t.len() as f64;
        if cover < floor {
            continue;
        }
        // 覆盖率对短查询会饱和（问题只有 3 个二元组时，命中 2 个就是 67%，
        // 命中 3 个就是 100%，一堆案例并排第一）。并排时按「命中的绝对条数」再排一次，
        // 命中多的更贴题；再并排按案例 id 固定顺序，保证结果可复现。
        let better = match &best {
            None => true,
            Some((bc, r)) => {
                let bi = inter_of(text, r) as f64;
                cover > *bc + 1e-12 || ((cover - *bc).abs() <= 1e-12 && inter > bi)
            }
        };
        if better {
            best = Some((cover, c));
        }
    }
    best
}

// ── 整网补层（D-449） ─────────────────────────────────────────────────────

/// 这个需求算不算「整网」：有交换层或 AP 层、且至少两层。
///
/// 单层需求（比如客户只要 20 台 AP）**不是整网**，硬补一个出口网关属于加戏；
/// 但只要有交换层 + 无线层，客户拿到的就是一套要落地组网的东西，
/// 这时候缺出口网关就是方案不完整——3.10 的「整网完整性」本来就要拦这一条。
pub fn looks_like_whole_network(demand: &Demand) -> bool {
    if demand.lines.len() < 2 {
        return false;
    }
    // D-546：全光单把 AP 层换成 optical_ap、并补出 OLT / 分光器，
    // 这时它也已经是整网了，必须补出口路由器——否则全光链最上游那级是空的。
    demand.lines.iter().any(|l| {
        matches!(
            l.class.as_deref(),
            Some("switch") | Some("ap") | Some("chassis") | Some("optical_ap") | Some("onu") | Some("olt")
        )
    })
}

/// 补出口网关层：只在整网且需求里没提网关时补，且**必须标明是补的**。
///
/// 不标就是偷偷改客户的单——客户没要网关，方案里多一台，报价里多一笔，
/// 现场还得解释。所以这一层的 label 自带「按整网常规补的」，用户可以整层删掉。
/// D-490：有要靠网线供电的下游（AP / 摄像头），交换机层就必须带 PoE。
///
/// 为什么是**硬约束**而不是软偏好：这些设备有没有电是产品事实，不是客户的偏好。
/// 实测过一份单子：20 台要 25.5W 的 AP 配上不带 PoE 的交换机，三档里两档事后被
/// POE_BUDGET_SHORT / POWER_UNKNOWN 拦死，客户看到的是"配不出来"，
/// 而不是"这里必须买带 PoE 的交换机"。软偏好也压不住价格权重（实测照样选最便宜的非 PoE 机）。
///
/// 出口：客户明说「非POE / 不走网线供电」时（`ctx.poe == "false"`）不加这条硬约束，
/// 由用户声明负责；没有声明就按事实加，宁可加钱也不能交出上不了电的方案。
/// 只有「无线覆盖 N 台 AP」、没写任何交换层时，按每台接入交换机最多带 24 个 AP 补一层
/// 无线 PoE 接入交换机。
///
/// 不补就会出现 126 台 AP 直接挂在 10 口网关上（连不上、也没 PoE 供电），结果页只能靠一句
/// 「请人工确认」兜底；这属于整网缺件（R-07）。补出来的层 `auto_added=true`，层名带
/// 「按无线覆盖常规补的，不需要可删」，结果页可按自动层删掉重算。
pub fn ensure_wireless_access_switch(demand: &mut Demand) -> Option<String> {
    let aps: u32 = demand
        .lines
        .iter()
        .filter(|l| l.class.as_deref() == Some("ap"))
        .map(|l| l.qty)
        .sum();
    if aps == 0 {
        return None;
    }
    if demand.lines.iter().any(|l| {
        matches!(
            l.class.as_deref(),
            Some("switch") | Some("chassis") | Some("olt") | Some("optical_ap") | Some("onu")
        )
    }) {
        return None;
    }
    let qty = aps.div_ceil(24).max(1);
    let per = aps.div_ceil(qty);
    demand.lines.push(LineSpec {
        label: "无线 PoE 接入交换机（按无线覆盖常规补的，不需要可删）".into(),
        class: Some("switch".into()),
        qty,
        hard: vec![
            Requirement { slot: "copper_ports".into(), kind: Kind::AtLeast(per as f64) },
            Requirement { slot: "poe".into(), kind: Kind::AtLeast(per as f64) },
        ],
        expect: Vec::new(),
        models: Vec::new(),
        need_poe_budget: false,
        auto_added: true,
        layer: None,
    });
    Some(format!(
        "· 这单只写了无线覆盖 {aps} 台 AP，没写接入交换机：按每台交换机最多带 24 个 AP 补 {qty} 台无线 PoE 接入交换机（每台至少 {per} 个 PoE 口）；这层是按整网常规补的，不需要可整层删掉"
    ))
}

pub fn ensure_poe_need(demand: &mut Demand) -> Option<String> {
    if demand
        .ctx
        .get("poe")
        .map(|v| v == "false")
        .unwrap_or(false)
    {
        return None;
    }
    let powered: u32 = demand
        .lines
        .iter()
        .filter(|l| matches!(l.class.as_deref(), Some("ap") | Some("camera")))
        .map(|l| l.qty)
        .sum();
    if powered == 0 {
        return None;
    }
    let has_sw = demand
        .lines
        .iter()
        .any(|l| matches!(l.class.as_deref(), Some("switch") | Some("chassis")));
    if !has_sw {
        return None;
    }
    if demand
        .lines
        .iter()
        .any(|l| l.hard.iter().any(|r| r.slot == "poe"))
    {
        return None; // 客户已经明说要 PoE，硬约束在那儿，不用再补
    }
    // D-715（round 559）：补 PoE 的目标层必须与「PoE 预算层」用**同一个**判据。
    // 原来这里按「台数最多的接入层」挑，而 `poe_layer_rows` 按「最下面那一层」挑，
    // 两条判据在同一张单上会分叉：案例5 有两个交换机层（「交换机」3 台，特征是
    // `24口(非POE)`；「24口POE交换机」2 台），这里挑了台数多的那层 3 台、
    // 把三台非 PoE 接入机配成了带 PoE 的型号（每台多 329 元，共 987），
    // 而真正要供电的 2 台 POE 交换机没拿到「必须带 PoE」这条硬约束——
    // 它只是碰巧被选中的型号带 PoE，换个便宜的非 PoE 机，13 台 AP 就没电了。
    // 现在统一走 `poe_layer_rows`（最底层交换 = 最靠近终端的那层），
    // D-495 的意图（只补接入层、不补核心汇聚）由它原样保留。
    let targets = poe_layer_rows(demand);
    let mut touched = 0;
    let mut labels: Vec<String> = Vec::new();
    let mut pinned = 0usize;
    for i in targets.iter().copied() {
        // 和 `mark_poe_budget_required` 同一条豁免（round 337）：客户点名了型号就是「照这台买」，
        // 它带不带 PoE 是客户自己的选择。给它补「必须有 PoE」，点名的那台（往往是非 PoE 机）
        // 立刻 self-inconsistent，整单变「配不出来」——等于点名一写就死。
        if !demand.lines[i].models.is_empty() {
            pinned += 1;
            continue;
        }
        labels.push(demand.lines[i].label.clone());
        let l = &mut demand.lines[i];
        if !l.hard.iter().any(|r| r.slot == "poe") {
            l.hard.push(Requirement {
                slot: "poe".into(),
                kind: Kind::Present,
            });
            touched += 1;
        }
    }
    if touched == 0 && pinned > 0 {
        // 这一层点名了型号：不替客户改，但也不能一声不吭——13 台 AP 挂上去有没有电是现场的事
        return Some(format!(
            "这单有 {powered} 台无线/摄像头要靠网线供电，但「{}」这层点名了型号、没自动补「必须带 PoE」             ——请核对点名的机型带不带 PoE、带得动多少台",
            demand.lines[targets[0]].label
        ));
    }
    if targets.is_empty() {
        // 全是上联/核心层：不硬加，但要说清楚，别让客户以为 PoE 已经算过了
        return Some(format!(
            "这单有 {powered} 台无线/摄像头要靠网线供电，但交换机层里没有接入层（都是万兆上联/光口≥24 的核心汇聚层），\
             所以没自动补「必须有 PoE」——PoE 供电请人工确认"
        ));
    }
    (touched > 0).then(|| {
        // 说清是哪一层补的：两个交换机层时，客户不知道「已按必须带 PoE 筛」指的是哪一层
        format!(
            "这单有 {powered} 台无线/摄像头要靠网线供电，给「{}」这层按「必须带 PoE」筛（这些设备不走网线供电的话，说一句「非POE」即可）",
            labels.join("」「")
        )
    })
}

/// D-546（2026-12-09 用户当场定）：全光方案当一条产品线支持。
///
/// 用户口径原文：「易光产品正确的配置是路由器-OLT-分光器-ONU（含光AP），
/// 除了路由器以外全部是易光产品。全光方案要搭配使用，当成一条产品线支持」。
///
/// 所以全光单**不是**把 AP 层的品类换成光 AP 就完事，而是要补出中间两级：
/// OLT（局端）与分光器。缺任一级，方案在物理上接不起来——分光口没法直连 32 台 ONU。
///
/// 数量关系（第一性原理，不猜）：
/// - 分光器台数 = ceil(点位 / 单台分光器最大下联口)。单台最大下联口从**库里候选的实测值**取，
///   不写死型号也不写死 32；取不到就不展开，让需求自己写层（宁可不做，不瞎配）。
/// - OLT 要的分光口数 ≥ 分光器台数（一台分光器占用 OLT 一个分光口）。
/// - 每台分光器挂的点位 ≤ 它的下联口数，按 ceil(点位 / 台数) 反向卡。
///
/// 返回一句人话说明补了什么，供结果页展示；没展开就返回 None。
/// 全光单的「点位」与「按层分摊」——**唯一一处**算这个的地方。
///
/// 为什么单列成函数：交付闸要按层核「客户写的分光器台数够不够」，
/// 如果闸自己再算一遍点位，就会长成第二套判断（round 252 已经栽过一次）。
pub struct OpticalLayers {
    /// 整单接入点位（光 AP / ONU + 能落成 ONU 的接入交换机）
    pub points: u32,
    /// 单台分光器最大下联口（库里最宽，仅用于文案「最多」）
    pub max_downlink: f64,
    /// 本单按每台几个下联口算账（客户点名了型号就用点名型号的口数，round 314）
    pub unit_downlink: f64,
    /// 客户点名型号的分光器下联口（0 = 没点名或查不到）
    pub named_downlink: f64,
    /// 分光器总台数 = 各层台数之和
    pub splitter_n: u32,
    /// 每台分光器最少要挂几个口
    pub per_splitter: f64,
    /// 各层：层名 / 申报容量 / 分到的点位 / 本层台数
    pub layers: Vec<(String, f64, f64, u32)>,
}

pub fn optical_layers(demand: &Demand, cands: &[Cand]) -> Option<OpticalLayers> {
    let has_olt = demand.lines.iter().any(|l| l.class.as_deref() == Some("olt"));
let terminal_points: u32 = demand
    .lines
    .iter()
    .filter(|l| matches!(l.class.as_deref(), Some("ap") | Some("optical_ap") | Some("onu")))
    .map(|l| l.qty)
    .sum();
// D-549：全光单里「接入交换机」这一层默认由 ONU 承担（ONU 就是全光网的接入设备），
// 一台 ONU 占一个分光口，所以这层台数要计入下联口需求，否则会少配分光器，
// 交付闸当场判「下联口不够」。利旧单（客户沿用现有以太网交换机）不计。
// D-564（round 193 Q3）：只有「这层真的能落成 ONU」时才把它算进分光口需求。
// 原来一律把接入层台数加进去，于是「光 AP 32 + 1 台 48 口交换机」按 33 个点位配了 2 台分光器
// （32+1 超了单台 32 口），可那台 48 口交换机在易光里没有对应机型，最后落成以太网交换机、
// 根本不占分光口——多买一台 565 元的分光器，交付页也不提。
// 判据只看「库里有 ONU 能顶这层」：电口数够、且这层没要求独立光口台数。
// round 211 复审：这里原来是**第四处**独立判据（只看电口够不够、有没有独立光口要求），
// 跟 ONU 闸口径不一致——单层「汇聚/核心」全光单照样配了 OLT + 分光器（多花一台的钱、零提示）。
// 现在先过层位闸，闸说不行就一定不算分光口需求。
let onu_can_serve = |_idx: usize, line: &LineSpec| -> bool {
    // 结构条件（OLT/分光器）在这里还没成立——那正是本函数要补的东西，只能判层位。
    if onu_layer_block_reason(line).is_some() {
        return false;
    }
    // 多层单里没写明是接入层的，也不该按「会落 ONU」算分光口需求
    //（否则汇聚层那台也会被算成一个点位，分光器多买一台）。
    let switch_rows = demand
        .lines
        .iter()
        .filter(|l| matches!(l.class.as_deref(), Some("switch") | Some("chassis")))
        .count();
    if switch_rows > 1
        && !matches!(
            effective_layer(&line.label, line.layer.as_deref()),
            Some("access")
        )
    {
        return false;
    }
    let need_copper = line
        .hard
        .iter()
        .filter(|r| r.slot == "copper_ports")
        .filter_map(|r| match r.kind {
            Kind::AtLeast(v) => Some(v),
            _ => None,
        })
        .fold(0.0f64, f64::max);
    let wants_fiber = line.hard.iter().any(|r| {
        matches!(r.kind, Kind::AtLeast(_))
            && matches!(r.slot.as_str(), "fiber_ports" | "fiber_10g_ports")
    });
    if wants_fiber {
        return false;
    }
    cands.iter().any(|c| {
        c.cls.as_deref() == Some("onu")
            && c.supply.get("copper_ports").copied().unwrap_or(0.0) + 1e-9 >= need_copper
    })
};
let access_units: u32 = if demand.legacy_ethernet {
    0
} else {
    demand
        .lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.class.as_deref() == Some("switch"))
        .filter(|(i, l)| onu_can_serve(*i, l))
        .map(|(_, l)| l.qty)
        .sum()
};
let points = terminal_points + access_units;
if points == 0 {
    return None;
}
// 单台分光器最大下联口：只看库里真有这个参数的候选
let max_downlink = cands
    .iter()
    .filter(|c| c.cls.as_deref() == Some("splitter"))
    .filter_map(|c| c.supply.get("splitter_downlink_ports").copied())
    .fold(0.0f64, f64::max);
if max_downlink <= 0.0 {
    return None;
}
// round 314：客户点名了分光器型号，就按点名型号自己的下联口算整单，不拿「库里最宽 32 口」算。
// 实测 `r261_pinsplit`：700 点位、客户点名 16 口分光器 22 台，按 32 口算只需 22 台（刚好对上），
// 于是 OLT 只要求 22 个分光口、分光器层还被倒算出「每台 ≥32 口」——客户自己点的 16 口机
// 因此被判「差 16 口」整层 0 台可选。按 16 口算：要 44 台、OLT 要 44 个分光口，才是现场真账。
let named_downlink = demand
    .lines
    .iter()
    .filter(|l| l.class.as_deref() == Some("splitter"))
    .flat_map(|l| l.models.iter())
    .filter_map(|sku| cands.iter().find(|c| &c.sku == sku))
    .filter_map(|c| c.supply.get("splitter_downlink_ports").copied())
    .fold(0.0f64, f64::max);
let unit_downlink = if named_downlink > 0.0 { named_downlink } else { max_downlink };
// 分光器台数的口径（三轮演进，别再改回去）：
//   round 256：台数 ceil(整单点位/32)，而各层分光口按「本层申报容量」写足 → 两头不同源、且是少买；
//   round 257：temporarily 改成「各层按申报容量各自取整再相加」，三层 100/450/700 买 41 台，
//              但整单只有 700 台设备，多出来的 19 台没有对应点位（多花 10,735）；
//   round 258（用户 2026-12-10 拍板「按整单实际点位买」）：才是现在这套——
//              整单 points 按各层申报容量比重分摊到每层，各层按「分到的点位 ÷ 下联口」取整，
//              台数相加即为总台数（三层 → 56/252/392 → 2+8+13 = 23 台）。
//              分光器不跨层复用，所以每层必须各自够用；取整的零头会在提示里写明。
// round 258（用户拍板 2026-12-10：分光器**按整单实际点位买**，不按各层容量合计买）。
// 口径：先把整单点位 `points` 按各层申报容量（onu_access_max）的比重分摊到每层，
// 再按「本层分摊点位 ÷ 单台下联口」向上取整得到本层台数；台数之和就是总台数。
// 为什么不是简单的 ceil(points / 32)：分光器不跨层复用，每层至少要能挂下自己那份点位，
// 所以每层各自向上取整——这会让总数比整单口径多出几台（三层 700 点位：22 → 23），
// 多出来的那几台是「每层分别取整」的代价，会在提示里写清。
let layer_points: Vec<f64> = if has_olt {
    demand
        .lines
        .iter()
        .filter(|l| l.class.as_deref() == Some("olt"))
        .map(|l| {
            // round 315：一行写 N 台时，这一行的**合计**容量是 N × 单台容量；
            // 分摊权重与「申报 ≥N 台」的核对都必须按合计看，不按单台看。
            let units = l.qty.max(1) as f64;
            l.hard
                .iter()
                .find(|r| r.slot == "onu_access_max")
                .and_then(|r| match r.kind {
                    Kind::AtLeast(v) => Some(v),
                    _ => None,
                })
                .map(|v| v * units)
                .unwrap_or(points as f64)
        })
        .collect()
} else {
    vec![points as f64]
};
// 按申报容量比重分摊整单点位；余数按小数部分从大到小补给各层（最大余数法）。
let layer_alloc: Vec<f64> = if layer_points.len() >= 2 {
    let sum: f64 = layer_points.iter().sum();
    let weights: Vec<f64> = if sum > 0.0 {
        layer_points.clone()
    } else {
        vec![1.0; layer_points.len()]
    };
    let total_weight: f64 = weights.iter().sum();
    let raw: Vec<f64> = weights
        .iter()
        .map(|w| points as f64 * w / total_weight)
        .collect();
    let mut alloc: Vec<u32> = raw.iter().map(|x| x.floor() as u32).collect();
    let mut rem = points - alloc.iter().sum::<u32>();
    let mut order: Vec<usize> = (0..raw.len()).collect();
    order.sort_by(|&a, &b| {
        (raw[b] - raw[b].floor())
            .partial_cmp(&(raw[a] - raw[a].floor()))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for &k in order.iter() {
        if rem == 0 {
            break;
        }
        alloc[k] += 1;
        rem -= 1;
    }
    alloc.iter().map(|x| *x as f64).collect()
} else {
    vec![points as f64]
};
// review 258 必修：分到 0 点位的层，台数必须是 0。
// 原来 `.max(1)` 把 0 抬成 1（「至少得有 1 台」的直觉），于是三层 700/700/微型 1 的单
// 分摊出 350/350/0，台数算成 11+11+**1**=23，把客户写的 22 台判成「不可交付」，
// 还把缺口指到并不缺分光器的 OLT 大1 上——不是少买，是拿没点位的那层去凑数。
// round 316（review 314 P2）：客户按层各写了一行分光器、且行数与层数一致时，
// 每层用它自己那一行的点名口数算台数——两层各点 16/32 口时，拿整单最大值 32 算
// 会把 16 口那层算成「13 台够」，跟客户写的 25 台、跟真实端口账都对不上。
let splitter_row_ports: Vec<f64> = demand
    .lines
    .iter()
    .filter(|l| l.class.as_deref() == Some("splitter"))
    .map(|l| {
        l.models
            .iter()
            .filter_map(|sku| cands.iter().find(|c| &c.sku == sku))
            .filter_map(|c| c.supply.get("splitter_downlink_ports").copied())
            .fold(0.0f64, f64::max)
    })
    .collect();
let layer_splitters: Vec<(f64, u32)> = layer_alloc
    .iter()
    .enumerate()
    .map(|(i, a)| {
        if *a <= 0.0 {
            (0.0, 0)
        } else {
            // round 324（review 316 P2 的第二处）：没点名的那一行，这台引擎可以随便挑，
            // 能挑到最宽的就按最宽的算，不该套「别层点名型号的口数」。
            // 实测：A 层 400 点位点名 16 口 × 25、B 层 300 点位 10 台没点名，
            // 套 16 口会把 B 层算成 19 台、整单 44 台，把客户写的 35 台判成「差 9 台」；
            // 按 32 口算是 10 台、合计 35，与客户的写法、与物理口数（25×16+10×32=720）都对得上。
            let unit = if splitter_row_ports.len() == layer_alloc.len() {
                if splitter_row_ports[i] > 0.0 {
                    splitter_row_ports[i]
                } else {
                    max_downlink
                }
            } else {
                unit_downlink
            };
            (*a, ((*a / unit).ceil() as u32).max(1))
        }
    })
    .collect();
let splitter_n: u32 = layer_splitters.iter().map(|(_, n)| *n).sum::<u32>().max(1);
// 每台至少要挂几个口：各层 ceil(本层分摊点位 / 本层台数) 的最大值。
// 0 台那层不参与（否则除零得 inf）。
let per_splitter = layer_splitters
    .iter()
    .filter(|(_, n)| *n > 0)
    .map(|(p, n)| (p / *n as f64).ceil())
    .fold(0.0f64, f64::max);

    Some(OpticalLayers {
        points,
        max_downlink,
        unit_downlink,
        named_downlink,
        splitter_n,
        per_splitter,
        layers: demand
            .lines
            .iter()
            .filter(|l| l.class.as_deref() == Some("olt"))
            .enumerate()
            .map(|(i, l)| {
                let (alloc, n) = layer_splitters.get(i).copied().unwrap_or((points as f64, splitter_n));
                let declared = layer_points.get(i).copied().unwrap_or(points as f64);
                (l.label.clone(), declared, alloc, n)
            })
            .collect(),
    })
}

/// 按层拆行时，分光器那一行的名字。**唯一来源**：生成（这里）与连接账配对（`link.rs`）都调它。
///
/// review 263 建议①：这个字面原来在 `plan.rs` 与 `link.rs` 各写一遍，
/// 改一处忘另一处，配对就静默退化成「整批一条边」——不报假账，但逐层这件事无声消失。
pub fn splitter_row_label(layer: &str) -> String {
    format!("分光器（{layer} 这一层）")
}

/// 盒式层走到机框装配时的三种说法（round 342，review 339 P3-339-2 归因拆开）。
///
/// 原来两种情况共用一句「库里没有能配的盒式机」：一种是库里真缺，另一种是
/// **点名机型与硬约束打架**把候选池清空——后者库里明明有盒式机满足硬约束，
/// 说成「库里没有」会让客户照这句话去查一个不存在的缺口。两种必须分开说。
pub fn pin_clash_note(label: &str, why: &str, box_count: usize) -> String {
    format!(
        "【点名与硬约束冲突】{label}：{why}——这不是库里缺盒式机，另有 {box_count} 台盒式机满足这条硬约束，\
只是都不是你点名的型号。两条出路：①撤掉点名，按硬约束在这几台盒式机里选；\
②把这行卡住点名机的条件改到它做得到的数，保留点名"
    )
}

/// 点名机型已退市、替代表接走的换型（round 343，review 342 P3-342-1）。
///
/// 这类单不能套「点名与硬约束冲突」：点名那台可能口数完全够，只是已停售；
/// 说成「达不到硬约束」会让客户去放宽一个根本不卡它的条件，方向全错。
pub fn pin_retired_note(label: &str, named: &str, replacement: &str, box_count: usize) -> String {
    format!(
        "【点名型号已退市】{label}：点名的 {named} 已停售，替代表建议换成 {replacement}——\
替代表指向的那台过不了这一行的硬约束，库里另有 {box_count} 台盒式机满足。两条出路：\
①按 {replacement} 重写这行，并把硬约束改到它做得到的数；②撤掉点名，按硬约束选盒式机"
    )
}

/// 框式参考那句的原因。三种：库里真缺 / 点名与硬约束冲突 / 点名型号已停售。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PinRefCause {
    Gap,
    Clash,
    Retired,
}

/// 框式参考那句。只有 `Gap` 才许说「库里没有」——另外两种都是点名把池子清空了。
pub fn form_ref_note(label: &str, cause: PinRefCause) -> String {
    let why = match cause {
        PinRefCause::Gap => "库里没有能配的盒式机",
        PinRefCause::Clash => "按你点名的机型配不出盒式整机（点名与硬约束冲突，见上一条）",
        PinRefCause::Retired => "按你点名的机型配不出盒式整机（点名的型号已停售，见上一条）",
    };
    format!("【形态与需求不符】{label}：{why}，下面这台是框式装配，只能当参考——需客户明确同意才可交付")
}

/// 装配产物自己也没过校验时的话。原来这里照旧说「下面这台是框式装配」，
/// 可这一层最后是「不可交付」，下面根本没有那台（round 342 实测）。
pub fn assembly_failed_note(label: &str) -> String {
    format!("{label}：框式装配也过不了这一层的校验，不作为参考方案（原因见下面各档说明）")
}

/// 「一行写 N 台 OLT」时的台均假设与主备代价（round 340，用户 2026-12-12 拍板）。
///
/// 台均配容量的前提是这 N 台**分担**点位。现场若是主备（一台备用、正常只由一台扛），
/// 台均配的容量一台都扛不住全量。需求里没有「主备 / 分担」字段，引擎判不出来，
/// 所以只写假设、代价和重核方式，不替客户拍板。没有多台 OLT 的行就返回空串。
pub fn multi_unit_olt_note(items: &[String]) -> String {
    if items.is_empty() {
        return String::new();
    }
    format!(
        "另一件要说清的：{}——容量与分光口都是**按台均摊**的（每台只扛自己那份点位）。\
若这几台是主备（一台备用、正常只由一台扛），这个数一台都扛不住：得按单台扛整层全量重核，再按重核后的容量下单。\
引擎从需求里看不出是分担还是主备，这一步要你确认。",
        items.join("；")
    )
}

pub fn expand_optical(demand: &mut Demand, cands: &[Cand]) -> Option<String> {
    if !demand.optical_ok {
        return None;
    }
    let has_olt = demand.lines.iter().any(|l| l.class.as_deref() == Some("olt"));
    let has_splitter = demand.lines.iter().any(|l| l.class.as_deref() == Some("splitter"));
    // round 255（P1）：「客户自己写了 OLT / 分光器就整段不动」这条早退，一次踩了三个坑，
    // 而且三个都只在这条路径上出现（只写 ap、让引擎补层的那条路完全正常）——
    //   ① AP 层没改判光族：还是以太网品类，上游网关层于是按「直连 N 台以太网 AP」判电口，
    //      450 点位单要求网关 ≥24 个电口 → 246 台被淘汰、0 台可选，整单「不可交付」；
    //   ② 不分光器：OLT 下联没有落点，全光四级链断在中间；
    //   ③ 显式 OLT 行往往只写容量：`assemble_line` 的前提是「这层有端口需求」，
    //      没有端口需求就不装配，机框 OLT 连试都不试 → 可选 0、且配网关那条出路也没机会生效。
    // 现在改成「缺哪层补哪层」：客户写了就顺着客户的，只补缺的条件并明确打印补了什么。
    let optical = optical_layers(&*demand, cands)?;
    let points = optical.points;
    let max_downlink = optical.max_downlink;
    let unit_downlink = optical.unit_downlink;
    let splitter_n = optical.splitter_n;
    let per_splitter = optical.per_splitter;
    let layer_splitters: Vec<(f64, u32)> = optical
        .layers
        .iter()
        .map(|(_, _, alloc, n)| (*alloc, *n))
        .collect();
    let layer_points: Vec<f64> = optical.layers.iter().map(|(_, d, _, _)| *d).collect();

    // 光 AP / ONU 层的品类统一成 optical_ap：光口上联那一支必须按光族选，
    // 不能继续用「ap」这个以太网品类（否则会被 PoE 交换机那一套判据误判，D-543）。
    for l in demand.lines.iter_mut() {
        if matches!(l.class.as_deref(), Some("ap") | Some("onu")) {
            l.class = Some("optical_ap".into());
        }
    }
    // 插在无线层之前：路由器（若还没补）→ OLT → 分光器 → 光 AP
    let mut added: Vec<String> = Vec::new();
    // round 340（用户 2026-12-12 拍板「先按台均、但必须说清主备风险」）：
    // 「一行 N 台」按台均配容量，前提是这 N 台**分担**点位。若现场是主备（一台闲、一台扛全量），
    // 台均配的容量一台都扛不住——这不是能靠参数判的事，只能把假设和代价写到屏幕上。
    let mut multi_unit_txt: Vec<String> = Vec::new();
    if has_olt {
        // 客户自己写了 OLT：**不另加一台**，只补它没写的必要条件。
        // 补的条件和引擎自己补的那条路完全一致（带机 ≥ 本单点位、分光口 ≥ 分光器台数），
        // 区别只在于必须打印「补了什么」——客户写了容量却没写分光口，是常见写法，
        // 静默加约束会让客户看不懂为什么某台机器被淘汰。
        let mut lacks: Vec<&'static str> = Vec::new();
        let mut li = 0usize;
        let mut layer_split_txt: Vec<String> = Vec::new();
        let mut layer_short_txt: Vec<String> = Vec::new();
        for l in demand
            .lines
            .iter_mut()
            .filter(|l| l.class.as_deref() == Some("olt"))
        {
            // round 256/258：**按本层分到的点位算**，不按整单、也不按本层申报容量。
            // 客户申报的容量是门槛（≤100/450/700），真实点位按整单数量分摊到各层，
            // 所以本层要几个分光口，取决于「这层实际分到几台」而不是「这层能带几台」——
            // 否则三层单会把门槛加起来买成 41 台，而整单只有 700 台设备。
            let (alloc, n_sp) = layer_splitters
                .get(li)
                .copied()
                .unwrap_or((points as f64, splitter_n));
            li += 1;
            let layer_splitters_need = n_sp as f64;
            // round 315：一行写 N 台时，容量 / 分光口按**台均**摊：整层 700 点位写 2 台，
            // 每台只要 350，不是每台都要 700（原来按整层要求逐台判，两台都得 800 台机型，
            // 285,817 的成本里有近一半是白买的容量）。
            let units = l.qty.max(1) as f64;
            let per_unit_points = (alloc / units).ceil();
            let per_unit_split = (layer_splitters_need / units).ceil();
            // round 341（收 review 340 P3-340-1）：这句的前半段要**成立**才能说。
            // 台均容量 = ceil(点位/台数)，只有 点位 ≥ 2 时才必然小于全量；
            // 1 个点位分 2 台时每台仍是 1，一台本来就扛得住全量，再说「一台都扛不住」就是假话。
            if units > 1.0 && per_unit_points < alloc {
                multi_unit_txt.push(format!(
                    "「{}」一行写了 {units:.0} 台，本层分到 {alloc:.0} 个点位",
                    l.label
                ));
            }
            if layer_splitters.len() >= 2 {
                layer_split_txt.push(format!("{} {n_sp} 台", l.label));
                // review 257 必修②：分摊用「申报容量」当权重，而整单点位少于各层申报容量之和，
                // 数学上必然有层分到的点位少于它申报的容量。不说清楚，客户按申报量落地就装不下
                //（三层单：OLT A 申报 ≥100，只分到 56 台、2 台分光器共 64 口）。
                let declared_unit = l
                    .hard
                    .iter()
                    .find(|r| r.slot == "onu_access_max")
                    .and_then(|r| match r.kind {
                        Kind::AtLeast(v) => Some(v),
                        _ => None,
                    })
                    .unwrap_or(points as f64);
                // round 316（review 315 P3①）：这是**单台**申报，跟本层分摊点位比要乘台数；
                // 原来拿单台比整层，两层单里 A 行写 2 台 × 400 台明明够用，却说「还得再补 1 台」。
                let declared = declared_unit * l.qty.max(1) as f64;
                if declared > alloc + 0.5 {
                    if n_sp == 0 {
                        // review 258：分到 0 点位的层不需要分光器（原来 max(1) 会配 1 台）。
                        // 它申报了容量却没分到点位，是「这层没参与本单」的信号，不是缺货。
                        layer_short_txt.push(format!(
                            "{} 申报 ≥{declared:.0} 台，但本单没有点位分到这层——不配分光器；若它真要带设备，请把这些点位算进本单",
                            l.label
                        ));
                    } else {
                        // round 332（收 review 326 P3-326-1）：`need_if_full = 申报 ÷ 单台口数` 是
                        // 「这层独吞整笔申报」的算法，而引擎自己的分摊规则会把点位按各层容量比摊开：
                        // 实测把差的 427 台真加进本单（AP 1127），这层只分到 601 台、要 19 台，
                        // 不是这条文案写的 25 台——照它买会多买 6 台。这句不再承诺具体台数。
                        let need_if_full = (declared / unit_downlink).ceil() as u32;
                        if need_if_full > n_sp {
                            // round 326（review 316 P3①）：这层的差额不是「少买了分光器」，是
                            // **整单点位压根没这么多设备**。原来写成「若这层真要按 800 台落地，
                            // 还得再补 13 台」——客户没写过 800（他写的是 ≥400 台/台 × 2 台），
                            // 本层也只有一个 373 的分摊值，照这句话会去多买 13 台分光器。
                            // 两个数拆开写：单台申报 / 合计、分到的、以及「真要落地时先补什么」。
                            layer_short_txt.push(format!(
                                "{} 申报 ≥{declared_unit:.0} 台/台 × {qty} 台 = 合计 {declared:.0} 台，本单只分到 {alloc:.0} 台（整单 {points} 个点位不够让每层都挂满）；{n_sp} 台分光器共 {:.0} 口，按分到的 {alloc:.0} 台配够了。若这层真要按 {declared:.0} 台落地，得先把差的那 {:.0} 台设备算进本单点位——点位一变，整单会按各层申报容量的比重**重新分摊**，分光器要跟着重算，不是按今天的 {n_sp} 台往上加几台",
                                l.label,
                                n_sp as f64 * unit_downlink,
                                declared - alloc,
                                qty = l.qty.max(1)
                            ));
                        }
                    }
                }
            }
            let _ = alloc;
            // review 272 必修（P2）：点名被放开的检查**不受层数限制**。原来整段包在
            // `if layer_splitters.len() < 2` 里，多层单直接跳过——客户点了两台不同型号、
            // 两台都被换成机框装配时，只有撞上分光口检查的那台被说，另一台 20 倍价差零提示。
            // 门槛：单层用整单点位（全落这层），多层用本层分摊值。单层叙述文案保持原样。
            let pin_target = if layer_splitters.len() < 2 { points as f64 } else { alloc };
            if !l.models.is_empty() && pin_target > 0.0 {
                // review 259 / 260：点名可能不止一台（「A 或 B 都行」是常见写法），
                // 按**全部点名型号**求最大上限：只要有一台够，就不许说「装不下」。
                let caps: Vec<(String, f64, f64)> = l
                    .models
                    .iter()
                    .filter_map(|sku| {
                        cands
                            .iter()
                            .find(|c| &c.sku == sku)
                            .and_then(|c| {
                                c.supply
                                    .get("onu_access_max")
                                    .copied()
                                    .filter(|x| *x > 0.0)
                                    .map(|own| {
                                        let gw = c
                                            .supply
                                            .get("onu_access_max_with_gateway")
                                            .copied()
                                            .unwrap_or(0.0);
                                        (sku.clone(), own, gw)
                                    })
                            })
                    })
                    .collect();
                let best_pin = caps
                    .iter()
                    .map(|(_, own, gw)| own.max(*gw))
                    .fold(0.0f64, f64::max);
                // round 315：点名的是单台型号，本层有 N 台，比较用 N × 单台上限。
                if best_pin > 0.0 && best_pin * units + 0.5 < pin_target {
                    let detail = caps
                        .iter()
                        .map(|(sku, own, gw)| {
                            if *gw > *own {
                                format!("{sku} 最多 {:.0} 台（自身 {own:.0}、配网关 {gw:.0}）", own.max(*gw))
                            } else {
                                format!("{sku} 最多 {own:.0} 台")
                            }
                        })
                        .collect::<Vec<_>>()
                        .join("；");
                    let scope = if layer_splitters.len() < 2 {
                        format!("你点的型号都带不动本单 {points} 个点位")
                    } else {
                        format!("你点的型号都带不动本层 {pin_target:.0} 个点位")
                    };
                    let tail = if layer_splitters.len() < 2 {
                        "请拆成多层或减点位"
                    } else {
                        "请把本层点位调小，或换一台带得动的型号"
                    };
                    added.push(format!(
                        "{scope}：{detail}{}——下面按容量配的机器不是你点的那台；要按你点的型号走，{tail}（已放开这一层的型号点名）【点名被放开：{}|{}】",
                        if units > 1.0 { format!("（本层 {units:.0} 台，合计 {:.0} 台仍不够）", best_pin * units) } else { String::new() },
                        l.label,
                        l.models.join(",")
                    ));
                    l.models.clear();
                }
            }
            // review 258 建议①：单层时整单点位全落在这层，客户写的申报容量只是**门槛**。
            // 申报 100、本单 700 台 AP 的单子原来会按 100 选型（6002M 有效 320），
            // 判「不可交付」却把原因归到「差 1 个分光口」，还打印「有效 320 台 ≥ 本单 100 台」——
            // 同一个现场只把申报改成 700 就能 234,050 交付。现在按点位配、并把申报写小的事说出来。
            if layer_splitters.len() < 2 {
                let declared_single = l
                    .hard
                    .iter()
                    .find(|r| r.slot == "onu_access_max")
                    .and_then(|r| match r.kind {
                        Kind::AtLeast(v) => Some(v),
                        _ => None,
                    });
                if let Some(v) = declared_single {
                    // 申报是**单台**容量，跟整层点位比要先乘台数（round 315）。
                    if v > 0.0 && v * units + 0.5 < points as f64 {
                        if let Some(r) =
                            l.hard.iter_mut().find(|r| r.slot == "onu_access_max")
                        {
                            if let Kind::AtLeast(x) = &mut r.kind {
                                if *x < per_unit_points {
                                    *x = per_unit_points;
                                }
                            }
                        }
                        added.push(format!(
                            "客户写的 OLT 申报 ≥{v:.0} 台，本单 {points} 个点位全落在这层{}——{}（申报写小了）；若这层确实只带 {:.0} 台，其余点位要再写一层 OLT 承接",
                            if units > 1.0 { format!("、这层写 {units:.0} 台，合计只有 {:.0} 台", v * units) } else { String::new() },
                            if units > 1.0 { format!("已按每台 ≥{per_unit_points:.0} 台配") } else { format!("已按 {} 台配", points) },
                            v * units
                        ));
                    }
                }
            }

            if !l.hard.iter().any(|r| r.slot == "onu_access_max") {
                l.hard.push(Requirement {
                    slot: "onu_access_max".into(),
                    kind: Kind::AtLeast(per_unit_points),
                });
                if !lacks.contains(&"带机量") {
                    lacks.push("带机量");
                }
                if units > 1.0 {
                    added.push(format!(
                        "这层写了 {units:.0} 台 OLT，带机量按台均算：整层 {:.0} 个点位 ÷ {units:.0} 台 → 每台 ≥{per_unit_points:.0} 台（不是每台都要 {:.0} 台）",
                        alloc, alloc
                    ));
                }
            }
            if !l.hard.iter().any(|r| r.slot == "pon_split_ports") {
                l.hard.push(Requirement {
                    slot: "pon_split_ports".into(),
                    kind: Kind::AtLeast(per_unit_split),
                });
                if !lacks.contains(&"分光口") {
                    lacks.push("分光口");
                }
                if units > 1.0 {
                    added.push(format!(
                        "分光口也按台均：整层要接 {layer_splitters_need:.0} 台分光器 ÷ {units:.0} 台 → 每台 ≥{per_unit_split:.0} 个分光口"
                    ));
                }
            }
            // review 261 必修②：点名机型卡在**分光口**上时，原来一声不响——
            // 客户点 5200M-4FS（4 个分光口）、本层要 22 个，装配兜底会换成 7006M 出价，
            // 三类提示 0 次。带机量够不代表能带：这里和带机量那条一样，明说 + 放开点名。
            if !l.models.is_empty() {
                let need_split = l
                    .hard
                    .iter()
                    .find(|r| r.slot == "pon_split_ports")
                    .and_then(|r| match r.kind {
                        Kind::AtLeast(v) => Some(v),
                        _ => None,
                    })
                    .unwrap_or(layer_splitters_need);
                let cap: Vec<(String, f64)> = l
                    .models
                    .iter()
                    .filter_map(|sku| {
                        cands.iter().find(|c| &c.sku == sku).and_then(|c| {
                            c.supply
                                .get("pon_split_ports")
                                .copied()
                                .filter(|x| *x > 0.0)
                                .map(|v| (sku.clone(), v))
                        })
                    })
                    .collect();
                let best = cap.iter().map(|(_, v)| *v).fold(0.0f64, f64::max);
                // round 315：同上，本层 N 台时比较用 N × 单台分光口。
                if best > 0.0 && best * units + 1e-9 < need_split {
                    let detail = cap
                        .iter()
                        .map(|(sku, v)| format!("{sku} 只有 {v:.0} 个分光口"))
                        .collect::<Vec<_>>()
                        .join("；");
                    added.push(format!(
                        "你点的型号带不动本层的分光口需求：本层要接 {layer_splitters_need:.0} 台分光器（{need_split:.0} 个分光口）{}，{detail}——下面这行会出别的机型（已放开这一层的型号点名）【点名被放开：{}|{}】",
                        if units > 1.0 { format!("，本层 {units:.0} 台、单台 {:.0} 口、合计 {:.0} 口", best, best * units) } else { String::new() },
                        l.label,
                        l.models.join(",")
                    ));
                    l.models.clear();
                }
            }
        }
        if !lacks.is_empty() {
            added.push(format!(
                "OLT 行是客户自己写的，补了它没写的必要条件：{}（分光口按**本层分到的点位**折算：整单点位按各层申报容量的比重分摊到每层，再除以单台下联口向上取整）",
                lacks.join(" + ")
            ));
        }
        // round 257（review 256 附带发现）：多层时各层容量要求加起来会远大于本单点位
        //（三层 100/450/700 合计 1,250 台 vs 本单 700 个点位），客户看到三个大数字容易以为算重了。
        // 事实是每层各自带自己的片区、容量不叠加；但「是不是同一片区只该配一台」这种判断
        // 引擎替客户做不了，只能把话说明白，让他自己核。
        if layer_points.len() >= 2 {
            let per: Vec<String> = layer_points.iter().map(|p| format!("{p:.0}")).collect();
            let sum: f64 = layer_points.iter().sum();
            added.push(format!(
                "这单有 {} 层 OLT，各层按客户申报的容量选型（{}），合计 {sum:.0} 台——**每层容量不叠加、也不互相顶替**，跟本单 {points} 个点位不是一回事；若这几层其实是同一片区、由一台局端带全部，只写一层 OLT 就行，能省下另外几台的机框与电源",
                layer_points.len(),
                per.join(" / ")
            ));
            // P3（review 256 尾部）：台数按各层之和买之后，会比「按整单点位」多买一些。
            // 多买是对的（少买现场装不出来），但客户只看「分光器 41 台」看不出里面有 19 台
            // 是各层扩容余量、并没有对应点位，所以把差额直接写出来。
            let whole = (points as f64 / unit_downlink).ceil().max(1.0) as u32;
            if !layer_split_txt.is_empty() {
                let extra = if splitter_n > whole {
                    format!(
                        "；比按整单 {points} 个点位一把算的 {whole} 台多 {} 台，多出来的是各层分别向上取整的零头（没有对应点位）",
                        splitter_n - whole
                    )
                } else {
                    String::new()
                };
                added.push(format!(
                    "分光器**按层买**（不跨层复用，每层各买自己那份）：{}，合计 {splitter_n} 台{extra}",
                    layer_split_txt.join(" + ")
                ));
                if !layer_short_txt.is_empty() {
                    added.push(format!(
                        "注意：各层申报容量加起来（{} 台）大于本单 {} 个点位，所以有层分到的点位少于它申报的容量：{}。按分摊量配的分光器只够覆盖分到的点位，申报容量是这道门槛、不等于现场真会挂满",
                        layer_points.iter().map(|p| format!("{p:.0}")).collect::<Vec<_>>().join(" + "),
                        points,
                        layer_short_txt.join("；")
                    ));
                }
            }
        }
    } else {
        let at = demand
            .lines
            .iter()
            .position(|l| l.class.as_deref() == Some("optical_ap"))
            .unwrap_or(demand.lines.len());
        demand.lines.insert(
            at,
            LineSpec {
               auto_added: false,
                label: "OLT 局端（全光拓扑：路由器 → OLT → 分光器）".into(),
                class: Some("olt".into()),
                qty: 1,
                // D-554（round 196 审查 Q1）：口够 ≠ 带得动。原来只判「分光口 ≥ 分光器台数」，
                // 500 点位单就这么交付了一台整机上限 400 的局端，一个字提示都没有。
                // 整机 ONU 上限放进硬约束：选型阶段就淘汰带不动的机器（含机框）。
                // 单卡上限在装配里判（要等选定插几块卡），单端口上限在收口校验里判（要等下联分配）。
                hard: vec![
                    Requirement { slot: "pon_split_ports".into(), kind: Kind::AtLeast(splitter_n as f64) },
                    Requirement { slot: "onu_access_max".into(), kind: Kind::AtLeast(points as f64) },
                ],
                expect: Vec::new(),
                models: Vec::new(),
                need_poe_budget: false,
                layer: None,
            },
        );
        added.push(format!("OLT 1 台（带机 ≥ {points} 台、分光口 ≥ {splitter_n} 个）"));
    }
    if has_splitter {
        // 客户写了几台就按几台走，不替他改数量；只把「按本单算应该是几台」说清楚。
        let declared: u32 = demand
            .lines
            .iter()
            .filter(|l| l.class.as_deref() == Some("splitter"))
            .map(|l| l.qty)
            .sum();
        // review 260 必修② + 建议①：台数不够时只说一句硬话，别再来一句「按客户写的走、
        // 够不够由校验判」——同一屏两句口气相反。而且「至少要几台」必须按**层**算：
        // 多层 100/450/700 写 21 台，按整单 ceil(700/32)=22，按层要 2+8+13=23，
        // 客户照 22 买回来仍会差 1 台，形成往返。
        let too_few_per = (points as f64 / declared as f64).ceil();
        if declared < splitter_n && too_few_per <= unit_downlink + 1e-9 {
            added.push(format!(
                "分光器客户写了 {declared} 台，本单 {points} 个点位按单台 {unit_downlink:.0} 个下联口算要 {splitter_n} 台——按客户写的走，够不够由拓扑校验判"
            ));
        }
        // round 257（review 256 的 P2①）：客户只写了「分光器 N 台」、没写口数时，
        // 这层原来没有任何口数要求，会挑中 16 口机型：15 台 × 16 = 240 < 450 点位，
        // 上一行刚说「15 台够」，下一行就「全光拓扑不成立」。台数按客户的走，
        // 但每台要挂几个口必须按客户给的台数倒算出来，并写明是补的。
        let splitter_row_count = demand
            .lines
            .iter()
            .filter(|x| x.class.as_deref() == Some("splitter"))
            .count();
        // round 324（review 316 P2）：倒算口数的分母要**逐行取本层分摊点位**，不能取整单。
        // 原来没点名的分光器行一律 `points / q`：两层单 A 层 400 点位（点名 16 口 × 25 台）、
        // B 层 300 点位（10 台没点名），B 行被要求「每台 ≥ 70 口」（700 ÷ 10），
        // 库里最宽 32 口 → B 层 0 台可选、整单判「不可交付」；而同一份单子物理上
        // 25 × 16 + 10 × 32 = 720 ≥ 700，够装。行数与层数一致时按书写顺序对应，
        // 与 `splitter_row_ports` 是同一套约定（顺序写反的后果在下面单独提示）。
        let row_layer: Option<Vec<f64>> = if splitter_row_count == optical.layers.len() {
            Some(optical.layers.iter().map(|(_, _, alloc, _)| *alloc).collect())
        } else {
            None
        };
        if splitter_row_count > 1 {
            match row_layer.as_ref() {
                Some(_) => added.push(format!(
                    "分光器写了 {splitter_row_count} 行、OLT 也是 {splitter_row_count} 层：**按书写顺序逐行对应**（第 1 行配第 1 层），每行的口数按它自己那一层分到的点位算；顺序写反了请把行挪一下"
                )),
                None => added.push(format!(
                    "分光器写了 {splitter_row_count} 行、OLT 只有 {} 层，行数对不上：分不清哪行归哪层，每台要几个口按**整单 {points} 个点位**倒算；想按层各配各的，请一层 OLT 配一行分光器",
                    optical.layers.len()
                )),
            }
        }
        let mut declared_capacity = 0.0f64;
        for (ri, l) in demand
            .lines
            .iter_mut()
            .filter(|l| l.class.as_deref() == Some("splitter"))
            .enumerate()
        {
            if l.hard.iter().any(|r| r.slot == "splitter_downlink_ports") {
                continue;
            }
            let q = l.qty.max(1) as f64;
            // round 314：点名了型号就按点名型号自己的下联口写要求，不倒算成「每台 ≥32」——
            // 倒算出来的口数比客户点的机型还大，等于用一句补出来的要求把客户点名的机器淘汰掉。
            // round 316（review 314 P2）：要**逐行**看自己点的那台。原来用整单一个「点名最大口数」，
            // 两层各点 16 口 / 32 口时，16 口那行被 32 口的门槛打回「整层 0 台可选」，
            // 提示还说「你点的型号不在库里」——那台机就在库里。
            let line_named = l
                .models
                .iter()
                .filter_map(|sku| cands.iter().find(|c| &c.sku == sku))
                .filter_map(|c| c.supply.get("splitter_downlink_ports").copied())
                .fold(0.0f64, f64::max);
            // round 324：本行归哪一层，分母就用那层分到的点位；行数对不上才退回整单。
            let alloc_here = row_layer.as_ref().and_then(|v| v.get(ri).copied());
            let denom_points = match alloc_here {
                Some(a) => a.max(1.0),
                None => points as f64,
            };
            // round 331（收 review 324 P3-324-1）：这层分摊到 0 个点位（容量占比太小、取整后为 0）时，
            // 原来 `.max(1.0)` 把分母抬成 1、倒算出「每台 ≥ 1 口」，于是 BOM 里多一台分光器挂在 0 个 PON 口上
            // （台数账 23 台 / BOM 24 台，两本账对不上）。台数按客户写的走、不改 BOM，
            // 但必须把这件事说出来——不然客户数 BOM 时以为引擎多买了。
            if let Some(a) = alloc_here {
                if a < 1.0 {
                    added.push(format!(
                        "{}：这层按容量占比只分到 {a:.0} 个点位（取整后是 0），这台分光器不承担任何点位——台数账里不数它，BOM 里还留着（这是客户写的行），可以直接删",
                        l.label
                    ));
                }
            }
            let mut clamped_from = 0.0f64;
            let need = if line_named > 0.0 {
                line_named
            } else {
                let raw = (denom_points / q).ceil();
                // round 331（收 review 324 P2-324-1）：行数≠层数时 `denom_points` 退回**整单点位**，
                // 于是「2 层 OLT / 400+300，分光器按楼栋写 3 行（20/6/6 台）、都没点名」这种单
                // 被要求「每台 ≥ 35 / ≥ 117 / ≥ 117 口」——库里最宽 32 口 → 三行全灭、整单判死；
                // 而同一份硬件只把三行都点名成 32 口机就能出价 239,148。
                // 行归错层的后果比「要求偏高」轻：夹到库里最宽口数，够不够交给拓扑账判
                // （`declared_capacity` 会拿各行口数之和跟整单点位比，真不够照样出声）。
                if row_layer.is_none() && max_downlink > 0.0 && raw > max_downlink {
                    // round 336（收 review 必修）：夹取后必须说清这是「封顶值」。
                    // 原来同一句里写「按 1 台倒算补上每台 ≥32 口（本单 700 个点位）」，
                    // 32 与 700 同屏、不解释，客户会算「700 ÷ 1 怎么是 32」。
                    clamped_from = raw;
                    max_downlink
                } else {
                    raw
                }
            };
            // round 324：「台数够不够」要逐行加起来算，不能拿整单点位除总台数。
            declared_capacity += q * need.max(1.0);
            l.hard.push(Requirement {
                slot: "splitter_downlink_ports".into(),
                kind: Kind::AtLeast(need),
            });
            if line_named > 0.0 {
                added.push(format!(
                    "{}客户写的分光器没写每台几个下联口，按点名型号官网口数补上「每台 ≥ {need:.0} 口」（本单 {points} 个点位）",
                    if splitter_row_count > 1 {
                        format!("{}：", l.label)
                    } else {
                        String::new()
                    }
                ));
            } else {
                // round 324：多行时把分母说清是哪一层的点位，别让客户以为整单 700 都要这行扛。
                let scope = if clamped_from > 0.0 {
                    format!(
                        "本行那一层分到 {:.0} 个点位，倒算每台要 {clamped_from:.0} 口、超过库里最宽的 {:.0} 口，已按最宽封顶——整单够不够另按各行口数合计判",
                        alloc_here.unwrap_or(denom_points),
                        max_downlink
                    )
                } else if splitter_row_count > 1 && row_layer.is_some() {
                    format!(
                        "本行那一层分到 {:.0} 个点位",
                        alloc_here.unwrap_or(denom_points)
                    )
                } else {
                    format!("本单 {points} 个点位")
                };
                added.push(format!(
                    "{}客户写的分光器没写每台几个下联口，按客户给的 {:.0} 台倒算补上「每台 ≥ {need:.0} 口」（{scope}）",
                    if splitter_row_count > 1 {
                        format!("{}：", l.label)
                    } else {
                        String::new()
                    },
                    q
                ));
            }
        }
        // review 259 建议③：台数写得太少时，倒算出来「每台 ≥34 口」，库里最大 32 口，
        // 选型阶段会落到「这层没选出机型」，客户得自己回上文找原因。直接在这里说清。
        // 注意别拿 `per_splitter` 判：那是「按分摊台数算每台要几个口」，客户写少台数时
        // 分摊算出来的每台口数可能正好 32，判不出来。要按客户写的台数倒算。
        //
        // round 324（review 316 P2 的第二处）：改看「这几行各自的口数加起来够不够」。
        // 原来拿 `整单点位 ÷ 总台数` 跟口径比：两层单 A 行 25×16 + B 行 10×32 = 720 ≥ 700，
        // 除出来「每台要 20 口」，于是同一段话既说「35 台不够」又说「至少要 35 台」，自相矛盾。
        if declared_capacity + 1e-9 < points as f64 {
            added.push(format!(
                "分光器客户写的 {declared} 台不够：各行口数加起来只有 {declared_capacity:.0} 个下联口（{}），本单 {points} 个点位至少要 {splitter_n} 台{}",
                if optical.named_downlink > 0.0 {
                    format!("点名型号每台 {} 个下联口", optical.named_downlink)
                } else {
                    format!("单台最多 {max_downlink:.0} 个下联口")
                },
                if splitter_n > (points as f64 / unit_downlink).ceil() as u32 {
                    "（按层算；整单一把算会少 1 台）"
                } else {
                    ""
                }
            ));
        }
    } else {
        // 紧跟在 OLT 后面：OLT → 分光器 这一级在结果页是上下相邻的两行，读起来就是链路。
        let pos = match demand
            .lines
            .iter()
            .position(|l| l.class.as_deref() == Some("olt"))
        {
            Some(i) => i + 1,
            None => demand
                .lines
                .iter()
                .position(|l| l.class.as_deref() == Some("optical_ap"))
                .unwrap_or(demand.lines.len()),
        };
        demand.lines.insert(
            pos,
            LineSpec {
               auto_added: false,
                label: "分光器（全光拓扑：OLT → 分光器 → ONU/光AP）".into(),
                class: Some("splitter".into()),
                qty: splitter_n,
                hard: vec![Requirement { slot: "splitter_downlink_ports".into(), kind: Kind::AtLeast(per_splitter) }],
                expect: Vec::new(),
                models: Vec::new(),
                need_poe_budget: false,
                layer: None,
            },
        );
        added.push(format!("分光器 {splitter_n} 台"));
    }
    // review 260 其余①（P2）：分光器明细原来只有一行「分光器 23 台」，
    // 采购照一行发就是一个站领 23 台，而「按层买、不跨层复用」的全部价值就在分层上——
    // 口径写在提示里、却不在单据上，等于没落地。这里把**那一行**按层拆成多行，
    // 台数取各层分摊值，硬条件/点名/层位原样继承，所以选型与金额都不变。
    // 只在「唯一一行、>=2 层、每层都分到台数、客户写的台数正好等于按层合计」时拆：
    // 客户写多/写少时分配方式本身就是猜的，宁可保留一行并在提示里点名，也不替客户改数量。
    {
        let mut idxs: Vec<usize> = demand
            .lines
            .iter()
            .enumerate()
            .filter(|(_, l)| l.class.as_deref() == Some("splitter"))
            .map(|(i, _)| i)
            .collect();
        // review 262 建议①：每行只按**本层**算口数（`ceil(本层分摊点位 / 本层台数)`），
        // 不再继承各层最大值。继承最大值会把小层一起抬到 32 口机型：
        // 两层 16 / 760 的微层只有 16 个点位、1 台，本该用 16 口（315），
        // 却因为大层要 32 口而买了 32 口（565），一台多花 250。
        // 拆行之后每行本来就能各自算，这是拆行带来的正确副作用；金额会变（更低）。
        let per_layer: Vec<(String, u32, f64)> = optical
            .layers
            .iter()
            .filter(|(_, _, _, n)| *n > 0)
            .map(|(label, _, alloc, n)| {
                (label.clone(), *n, (*alloc / *n as f64).ceil().max(1.0))
            })
            .collect();
        if idxs.len() == 1 && per_layer.len() >= 2 {
            let i = idxs.pop().unwrap();
            let same_qty = (demand.lines[i].qty as i64 - splitter_n as i64).abs() <= 0;
            if same_qty {
                let base = demand.lines.remove(i);
                let mut txt: Vec<String> = Vec::new();
                for (k, (label, n, need)) in per_layer.iter().enumerate() {
                    let mut row = base.clone();
                    row.label = splitter_row_label(label);
                    // round 445（P3-443-3）：拆行这件事**挂在 layer 字段上**，不再只靠名字。
                    // 下游要问「这行是不是引擎按层拆出来的」，看 `layer` 是否有值，
                    // 比对时仍调 `splitter_row_label()`——模板改了，生成与比对一起改，不会一边静默失效。
                    row.layer = Some(label.clone());
                    row.qty = *n;
                    // 硬条件也换成本层的：这一行的每台只要挂满本层分到的点位。
                    for r in row.hard.iter_mut() {
                        if r.slot == "splitter_downlink_ports" {
                            r.kind = Kind::AtLeast(*need);
                        }
                    }
                    txt.push(format!("{label} {n} 台"));
                    demand.lines.insert(i + k, row);
                }
                added.push(format!("分光器明细按层拆成 {} 行（{}）", per_layer.len(), txt.join(" + ")));
            } else {
                added.push(format!(
                    "分光器明细没有按层拆行：客户写了 {} 台、按层合计 {splitter_n} 台，两边不等，拆开会替客户改数量；请按上文「按层买」的台数分行发采购",
                    demand.lines[i].qty
                ));
            }
        }
    }
    let what = if added.is_empty() {
        "这单 OLT 与分光器都是客户自己写全的，没有再补层".to_string()
    } else {
        format!("这单按全光拓扑补齐了：{}", added.join("；"))
    };
    let splitter_rows_total = demand
        .lines
        .iter()
        .filter(|l| l.class.as_deref() == Some("splitter"))
        .count();
    let basis = if splitter_rows_total > 1 {
        format!("点位 {points} 个；分光器口数逐行算，行数与层数一致时按书写顺序对应")
    } else {
        format!("点位 {points} 个，本单按每台分光器 {unit_downlink:.0} 个下联口算账；库里最宽 {max_downlink:.0} 口")
    };
    // round 340（用户 2026-12-12 拍板）：台均是「这 N 台分担点位」的假设，必须写在屏幕上。
    // 主备单按台均配，一台都扛不住全量；这种事引擎判不出来（需求里没有主备字段），
    // 所以只写假设 + 代价 + 该怎么重核，不替客户拍板。
    let multi_unit = multi_unit_olt_note(&multi_unit_txt);
    Some(format!(
        "{what}（{basis}）。\
AP / ONU 层按光族处理（光口上联），不再按以太网 AP 判电口与 PoE。\
全光网可以带以太网设备，三个位置都行：① OLT 自带的以太网电口（含 2.5G 电口）；\
② OLT 的 SFP/PON 复用口——插普通 SFP 光模块就是以太网口，但要该机型官网写明「PON/以太网自适应」，没写就当分光口用、不许插以太网模块；\
③ ONU 电口下挂。\
注意：OLT 的万兆 SFP+ 是**上联口**（官网「上联口 = N x 10G SFP+ 全光口」），上联没富余时不要拿来接下挂。OLT 与分光器这两级必须是易光产品。{multi_unit}"
    ))
}

/// 把内部标记（`【点名被放开：层|型号】`）从给客户看的话里剥掉。
///
/// 标记只用于 CLI 与库之间传递「哪一层的点名被放开了」，不是给人读的。
/// review 261 必修①：原来它原样打在客户屏幕上，客户看到一行方括号加竖线，
/// 既看不懂又像内部信息泄漏。库内返回的 `Option<String>` 保持带标记（结构化传递），
/// 打印前统一走这个函数。
pub fn strip_internal_marks(msg: &str) -> String {
    let mut out = String::with_capacity(msg.len());
    let mut rest = msg;
    while let Some(i) = rest.find("【点名被放开：") {
        out.push_str(&rest[..i]);
        match rest[i..].find('】') {
            Some(j) => rest = &rest[i + j + '】'.len_utf8()..],
            None => {
                // 没闭合就整段丢掉，别把半个标记漏出去
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// 这一档选中的 OLT，上联到底还剩几个口能接下挂（D-552）。纯提示，不拦截。
///
/// 为什么单列一条：`positions.conditional` 写了「上联有富余才允许接下挂」，但富余
/// 得看具体选中的是哪台机器才知道。文案里写死「上联没富余时不要接」等于让客户自己算，
/// 而客户手里没有「这台机器几个上联口」的数据。这里替客户算出来：
/// 上联口数 − 本单预留（没声明按 2）＝ 还能接下挂几个。
pub fn optical_uplink_note(set: &PlanSet, reserved: f64) -> Option<String> {
    let olt = set.rows.iter().find(|r| r.cand.cls.as_deref() == Some("olt"))?;
    let total = olt.cand.supply.get("uplink_sfp_ports").copied();
    let role = pon_sfp_role(&olt.cand);
    let role_txt = match role {
        PonSfpRole::Adaptive => "SFP/PON 复用口可插普通模块当以太网口用",
        PonSfpRole::EthernetOnly => "它的 SFP 口本来就是以太网口，直接可接下挂",
        PonSfpRole::None => "没有可接以太网设备的 SFP 口",
    };
    Some(match (total, uplink_spare(&olt.cand, reserved)) {
        (Some(t), Some(s)) if s >= 1.0 => format!(
            "上联预留：这台 OLT 上联光口 {t:.0} 个，本单留 {reserved:.0} 个做上行，还剩 {s:.0} 个可接下挂以太网设备；{role_txt}"
        ),
        (Some(t), Some(_)) => format!(
            "上联已占满：这台 OLT 上联光口 {t:.0} 个，本单留 {reserved:.0} 个做上行，已无富余——不要再拿上联口接下挂，否则占用上行与冗余；{role_txt}"
        ),
        _ => format!(
            "上联富余算不出来：这台 OLT 官网写「上联口按实际业务卡类型和数量确定」，没有具体口数。接下挂前请人工确认上联够不够（本单预留 {reserved:.0} 个）；{role_txt}"
        ),
    })
}

/// D-546 拓扑自洽校验：全光方案的四级链必须接得上。
///
/// 逐条可证伪（任一命中即该档不能当成品交付）：
/// 1. 有光 AP/ONU 却没有 OLT → 没有局端，分光口无从谈起；
/// 2. 有光 AP/ONU 却没有分光器 → ONU 无法直连 OLT 分光口（一拖 32 是分光器的事）；
/// 3. OLT 分光口总数 < 分光器台数 → 有分光器没处插；
/// 4. 分光器下联口总数 < 光 AP/ONU 台数 → 挂不下。
///
/// 只在这些角色都出现时才判；普通以太网单返回空。
/// 交付闸（review 257 必修①）：客户写死分光器台数、又是多层 OLT 时，
/// 光「整单下联口 ≥ 点位」是**不够**的——分光器不跨层复用，要看**每一层**够不够。
///
/// 反例（可复现）：三层 100/450/700 + 客户写 22 台 + AP 700。
/// 22×32=704 ≥ 700，整单口径通过；可按层分是 2+8+12，C 层 392 个点位只有 384 口，
/// **8 台设备没口，零提示**。按层买（23 台）才对，客户写的 22 台必须判不可交付并点名缺口。
pub fn check_splitter_layer_need(
    demand: &Demand,
    cands: &[Cand],
    set: &PlanSet,
) -> Vec<String> {
    let Some(layers) = optical_layers(demand, cands) else {
        return Vec::new();
    };
    // 单层单用整单口径就够（那正是 check_optical_topo 干的事），这里只补多层的洞。
    if layers.layers.len() < 2 {
        return Vec::new();
    }
    let units: u32 = set
        .rows
        .iter()
        .filter(|r| r.cand.cls.as_deref() == Some("splitter"))
        .map(|r| r.qty)
        .sum();
    if units == 0 {
        // 一台分光器都没有，是「缺层」，由别的判据说，不在这里重复。
        return Vec::new();
    }
    let need: u32 = layers.layers.iter().map(|(_, _, _, n)| *n).sum();
    if units >= need {
        return Vec::new();
    }
    // 指名道姓：哪层差几台、差几个口。按层从多到少排，先看缺口最大的那层。
    let mut detail: Vec<String> = Vec::new();
    let mut short = need - units;
    let mut sorted: Vec<&(String, f64, f64, u32)> = layers.layers.iter().collect();
    sorted.sort_by(|a, b| b.3.cmp(&a.3));
    for (label, declared, alloc, n) in sorted {
        if short == 0 {
            break;
        }
        let take = (*n).min(short);
        // 少 1 台的层，缺的是 32 个口里对应它分到点位的那部分；这里只报「缺几台/几口」，
        // 不假装知道现场会怎么分——台数缺口是硬的，口数缺口按单台下联口算。
        let ports = take as f64 * layers.unit_downlink;
        detail.push(format!(
            "{label} 要 {n} 台（分到 {alloc:.0} 个点位、申报 ≥{declared:.0}），缺口里算它 {take} 台 ≈ {ports:.0} 个口"
        ));
        short -= take;
    }
    vec![format!(
        "分光器按层买要 {need} 台，本单只买了 {units} 台（这 {units} 台是整单合计，不是每层各 {units} 台）——差 {short_total} 台。整单下联口够（{units}×{:.0}）不代表每层够：分光器不跨层复用，某一层分不到就是那层的设备没口。{}（缺口落在哪层由现场分配决定，这里按台数从多到少排）",
        layers.unit_downlink,
        detail.join("；"),
        short_total = need - units
    )]
}

/// 一档「能不能当成品交付」的**唯一判断入口**（review 258 建议②）。
///
/// 现在含两项，将来加新闸也加在这里，不许在 CLI 或别的出口各写一套：
/// 1. 全光四级链接得上（`check_optical_topo`）；
/// 2. 多层时「按层买」的分光器台数够（`check_splitter_layer_need`）。
///
/// 结构性缺货 / 孤儿件仍在 `PlanSet::missing`、`PlanSet::orphans` 里，
/// `PlanSet::is_deliverable` 会把两边一起算。
pub fn deliverability_blockers(set: &PlanSet, demand: &Demand, cands: &[Cand]) -> Vec<String> {
    let mut out = check_optical_topo(set);
    out.extend(check_splitter_layer_need(demand, cands, set));
    out
}

pub fn check_optical_topo(set: &PlanSet) -> Vec<String> {
    let sum = |cls: &str, slot: &str| -> (f64, u32) {
        let mut units = 0u32;
        let mut cap = 0.0;
        for r in set.rows.iter().filter(|r| r.cand.cls.as_deref() == Some(cls)) {
            units += r.qty;
            cap += r.cand.supply.get(slot).copied().unwrap_or(0.0) * r.qty as f64;
        }
        (cap, units)
    };
    let (olt_split_ports, olt_units) = sum("olt", "pon_split_ports");
    let (splitter_ports, splitter_units) = sum("splitter", "splitter_downlink_ports");
    let (_, term_units) = sum("optical_ap", "copper_ports");
    let (_, onu_units) = sum("onu", "copper_ports");
    let terminals = term_units + onu_units;
    if terminals == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    if olt_units == 0 {
        out.push(format!("全光链断了：有 {terminals} 台 ONU/光 AP，但方案里没有 OLT 局端"));
    }
    if splitter_units == 0 {
        out.push(format!("全光链断了：有 {terminals} 台 ONU/光 AP，但方案里没有分光器（OLT 分光口不能直连这么多台）"));
    }
    if olt_units > 0 && splitter_units > 0 && olt_split_ports + 1e-9 < splitter_units as f64 {
        out.push(format!(
            "OLT 分光口不够：方案里 {splitter_units} 台分光器，OLT 只有 {olt_split_ports:.0} 个分光口"
        ));
    }
    if splitter_units > 0 && splitter_ports + 1e-9 < terminals as f64 {
        out.push(format!(
            "分光器下联口不够：{terminals} 台 ONU/光 AP，分光器合计只有 {splitter_ports:.0} 个下联口"
        ));
    }
    // D-554（round 196 审查 Q1）：容量三档的收口。整机上限在需求侧是硬约束、单卡上限在装配里判，
    // 单端口上限只能到这里判——它要等「几台分光器」定下来才知道每个口分到几台。
    // 三档都是「装得下、带不动」的典型：口数够，ONU 上不去。
    if olt_units > 0 && splitter_units > 0 && terminals > 0 {
        let per_port = (terminals as f64 / splitter_units as f64).ceil();
        let cap_port = set
            .rows
            .iter()
            .filter(|r| r.cand.cls.as_deref() == Some("olt"))
            .filter_map(|r| r.cand.supply.get("onu_port_max").copied())
            .filter(|v| *v > 0.0)
            .fold(f64::INFINITY, f64::min);
        if cap_port.is_finite() && per_port > cap_port + 1e-9 {
            out.push(format!(
                "分光口带不动：{terminals} 台 ONU/光 AP 分到 {splitter_units} 台分光器，每个口 {per_port:.0} 台，超过单口上限 {cap_port:.0}——加一台分光器把点位摊开"
            ));
        }
    }
    if olt_units > 0 && terminals > 0 {
        let (cap_total, known) = set
            .rows
            .iter()
            .filter(|r| r.cand.cls.as_deref() == Some("olt"))
            .fold((0.0, false), |(acc, known), r| match r.cand.supply.get("onu_access_max").copied() {
                Some(v) if v > 0.0 => (acc + v * f64::from(r.qty), true),
                _ => (acc, known),
            });
        if known && cap_total + 1e-9 < terminals as f64 {
            out.push(format!(
                "OLT 带不动：整机 ONU 接入上限 {cap_total:.0} 台，本单 {terminals} 台——需要第二台局端或更高档机型"
            ));
        }
    }
    out
}

/// review 281 挂账（277 P2）：只有 AP、没写接入交换机的单，连接账整体是空的——
/// `build_links` 只给交换机 / OLT 行建边，AP 层压根不进账，于是「1 个口的路由挂 6 台 AP」
/// 这种单方案照出、判可交付、一个字不提。**不动拓扑口径**（AP 直挂网关还是必过交换机
/// 没定），只把「这单的无线怎么上联没算」说出来。
pub fn note_wireless_uplink_unmodelled(demand: &Demand) -> Option<String> {
    let aps: u32 = demand
        .lines
        .iter()
        .filter(|l| matches!(l.class.as_deref(), Some("ap") | Some("optical_ap")))
        .map(|l| l.qty)
        .sum();
    if aps < 2 {
        return None;
    }
    let has_wired = demand.lines.iter().any(|l| {
        matches!(
            l.class.as_deref(),
            Some("switch") | Some("chassis") | Some("olt")
        )
    });
    if has_wired {
        return None;
    }
    Some(format!(
        "· 这单没写接入交换机，{aps} 台 AP 怎么上联没算（网关电口够不够、要不要加 PoE 交换机，请人工确认）；连接账里也不会出现「网关 → AP」这条边"
    ))
}

/// 同名层要能分得开：两层都叫「无线AP」时，给出「（第 1 层）」「（第 2 层）」。
///
/// round 548（T28 P3-545-1）：缺参那句话原来两层各出一条一模一样的
/// 「无线AP 1 台（缺 无线制式 1 台）」，客户没法判断是哪一层要补数据。
/// 只在**同名**时加序号——单层不加，免得每句话后面都拖个「（第 1 层）」。
fn dup_layer_tags<'a>(labels: impl Iterator<Item = &'a str>) -> Vec<Option<String>> {
    let shorts: Vec<&str> = labels
        .map(|l| l.split(['（', '(', '：']).next().unwrap_or(l).trim())
        .collect();
    let mut counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for x in &shorts {
        *counts.entry(x).or_insert(0) += 1;
    }
    let mut seen: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    shorts
        .iter()
        .map(|x| {
            if counts.get(x).copied().unwrap_or(1) < 2 {
                return None;
            }
            let k = seen.entry(x).or_insert(0);
            *k += 1;
            Some(format!("（第 {} 层）", *k))
        })
        .collect()
}

/// round 525（D-661）：AP 这层一条无线指标都没写时，选型只能在价上比——
/// 照样出方案，但必须说清「按成本最低配、不校验制式」，否则客户会以为配到的是 Wi-Fi 6。
/// 判据只看槽位，不猜文案：hard / expect 里一个 `wifi*` 槽或带机量都没有，才算「没写无线指标」。
pub fn note_ap_without_wireless_spec(demand: &Demand) -> Option<String> {
    let ap_lines: Vec<&LineSpec> = demand
        .lines
        .iter()
        .filter(|l| matches!(l.class.as_deref(), Some("ap") | Some("optical_ap")))
        .collect();
    if ap_lines.is_empty() {
        return None;
    }
    let wireless_slot = |slot: &str| slot.starts_with("wifi") || slot == "mesh_managed_devices";
    let has_spec = ap_lines.iter().any(|l| {
        l.hard.iter().any(|r| wireless_slot(&r.slot))
            || l.expect.iter().any(|e| wireless_slot(&e.slot))
    });
    if has_spec {
        return None;
    }
    let aps: u32 = ap_lines.iter().map(|l| l.qty).sum();
    Some(format!(
        "· {aps} 台 AP 这层没写无线制式或速率（比如「Wi-Fi 6」「1200Mbps」），现在只按成本最低选、**不校验制式**——可能配到老一代（不一定是 Wi-Fi 6）；要 Wi-Fi 6 / 802.11ax 或按终端数配，请补一句"
    ))
}

/// round 526（D-663）：有线层一条要求都没写时，同样是「按最便宜选」，必须说出来。
///
/// 实测 `弱电交换机 1 台`（名称/台数齐全、特征栏空白）会配成 **42 元的 5 口小机**，
/// 方案页一个字不提；叫「办公网核心交换机」也一样——一台 5 口机被叫核心。
/// 端口、容量、带机量一个都没约束，就没法说「这层配得对」，只能说「这层是照价配的」。
/// 网关（`require_ports_for_explicit_gateway` 会按下游补）与 AP（D-662 单管）不在这里重复念。
pub fn note_wired_layer_without_requirement(demand: &Demand) -> Option<String> {
    let naked: Vec<String> = demand
        .lines
        .iter()
        .filter(|l| {
            matches!(
                l.class.as_deref(),
                Some("switch") | Some("chassis") | Some("olt") | Some("router") | Some("firewall")
            ) && l.hard.is_empty()
                && l.expect.is_empty()
                // 引擎自己补出来的层（网关 / AC / OLT）不算「客户没写」
                && !l.auto_added
        })
        .map(|l| format!("{}（{} 台）", l.label, l.qty))
        .collect();
    if naked.is_empty() {
        return None;
    }
    Some(format!(
        "· 这几层没写端口数也没写规格：{}。现在只按成本最低选、**不校验口数**——可能配到口数最少的那款；请按现场补一句「N 个电口 / N 个光口」，或直接点名型号",
        naked.join("、")
    ))
}

/// D-358（现行）+ D-276②（现行）：无线控制器（AC）的补层与披露。
///
/// **为什么必须做**：400 台 AP 的单里，出口是一台小型商用网关，它自带的那点 AC 能力
/// （库内这类机型官网连「可管理 AP 数」都没登记）管不了 400 台；不配 AC、也不说一声，
/// 等于默认「AP 收到就能用」。D-358 口径：AP ≥ 100 台单独配 AC，不足 100 台由出口网关
/// 自带 AC 承担并说明；D-276② ：**不配时也要披露管理方式**，不写就是默认能管。
///
/// 容量口径取 `mesh_managed_devices`（官网「最大可管理设备数量」，AP 与交换机合计）——
/// 按本方案 AP 台数 + 交换机台数比，**先按容量筛、再取成本最低**，不许只取最便宜的那台。
pub fn ensure_wireless_controller(demand: &mut Demand, cands: &[Cand]) -> Option<String> {
    let ac_idxs: Vec<usize> = demand
        .lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.class.as_deref() == Some("ac"))
        .map(|(i, _)| i)
        .collect();
    let aps: u32 = demand
        .lines
        .iter()
        .filter(|l| matches!(l.class.as_deref(), Some("ap") | Some("optical_ap")))
        .map(|l| l.qty)
        .sum();
    if aps == 0 {
        return None;
    }
    let switches: u32 = demand
        .lines
        .iter()
        .filter(|l| matches!(l.class.as_deref(), Some("switch") | Some("chassis")))
        .map(|l| l.qty)
        .sum();
    let need = aps + switches;

    // round 323（三园区 `t322_ap250`）：客户自己写了「无线控制器 1 台」时，这个函数直接返回，
    // 于是那一行**一条容量要求都没有**——引擎按成本挑了库里最便宜的那台（成本 1,220，
    // 官网连「最大可管理设备数量」都没登记），250 台 AP 带不带得动，输出一个字不提。
    // 用户拍过的口径是「AC 按容量先筛、再取最低」（D-358 的 auto 路径就是这么做的），
    // 客户自己写的那行不能绕过去：没有容量要求就补一条，点名了型号的就核对并出声。
    if !ac_idxs.is_empty() {
        // round 329（自查造单 `t329e_two_ac_rows`）：原来多行 AC 时**直接 return**，
        // 于是两行都绕过了容量口径，第二行被按成本挑了台「容量没登记」的 1,220 元机型，
        // 输出对它的容量一个字不提；文案写着「请合成一行后再出」，
        // 方案却照样给两行各配一台、判可交付——客户拿到的是双份 AC 报价 + 一句自相矛盾的话。
        // 现在每行都走同一套容量口径（点名→核对出声；没点名→补容量要求），
        // 「说不清、建议合成一行」这句话保留，但不再拿它当「这行不用核」的借口。
        let ac_total = cands
            .iter()
            .filter(|c| c.cls.as_deref() == Some("ac"))
            .count();
        let mut notes: Vec<String> = Vec::new();
        if ac_idxs.len() != 1 {
            notes.push(format!(
                "· 本单写了 {} 行无线控制器：容量按哪一行算说不清，请合成一行后再出。下面每行都按「单独管得起整网 {need} 台」核过，多配的部分请按现场实际情况删",
                ac_idxs.len()
            ));
        }
        for &i in &ac_idxs {
            let (label, pinned, has_cap) = {
                let line = &demand.lines[i];
                (
                    line.label.clone(),
                    !line.models.is_empty(),
                    line.hard.iter().any(|r| r.slot == "mesh_managed_devices"),
                )
            };
            if !has_cap && !pinned {
                demand.lines[i].hard.push(Requirement {
                    slot: "mesh_managed_devices".into(),
                    kind: Kind::AtLeast(f64::from(need)),
                });
                notes.push(format!(
                    "· 「{label}」这行无线控制器原来没写「能管多少台」：已按本方案 {aps} 台 AP + {switches} 台交换机 = {need} 台补了容量要求（先按容量筛、再取成本最低）"
                ));
                continue;
            }
            let line = &demand.lines[i];
            let matched: Vec<&Cand> = cands
                .iter()
                .filter(|c| c.cls.as_deref() == Some("ac"))
                .filter(|c| !pinned || line.models.iter().any(|m| m.eq_ignore_ascii_case(&c.sku)))
                .collect();
            // round 329：点名了「库里不是无线控制器」的型号时，原来会走到下面的 cap.is_nan()，
            // 归因成「这台官网没登记容量」——真正的理由是**这行按点名根本选不出来**，
            // 两句混着说会让客户去查官网参数，而该查的是型号写错没写错。
            if pinned && matched.is_empty() {
                notes.push(format!(
                    "· 「{}」这行点名的型号不在无线控制器库里（库里 {ac_total} 台无线控制器没有这台）：这行按点名选不出来，请核对型号，或删掉点名让引擎按容量挑",
                    line.label
                ));
                continue;
            }
            let cap = matched
                .iter()
                .filter_map(|c| c.supply.get("mesh_managed_devices").copied())
                .fold(f64::NAN, f64::max);
            if cap.is_nan() {
                notes.push(format!(
                    "· 「{}」这行无线控制器{}：本方案 {aps} 台 AP + {switches} 台交换机 = {need} 台，带不带得动**核不了**，请按设备版本现场确认",
                    line.label,
                    if pinned { "点名的机型官网没登记「最大可管理设备数量」" } else { "写的容量口径取不到值" }
                ));
            } else if cap < f64::from(need) {
                notes.push(format!(
                    "· 「{}」这行无线控制器能管 {cap:.0} 台，本方案要 {need} 台（{aps} 台 AP + {switches} 台交换机）——差 {:.0} 台，需多台堆叠 / 改云管理 / 换更大容量的型号",
                    line.label,
                    f64::from(need) - cap
                ));
            }
        }
        return if notes.is_empty() { None } else { Some(notes.join("\n")) };
    }

    // D-825：壳层补问「这些无线要不要统一管理」的答案落地。
    // - 答「不用，各管各的」：即使 ≥100 台也不自动配本地 AC（客户明确选择）；
    // - 答「要统一管」：不足 100 台也按需补 1 台能管得下整网的 AC。
    let need_ac_pref = demand.ctx.get("need_ac").map(String::as_str);
    if need_ac_pref == Some("false") {
        return Some(format!(
            "· 本方案 {aps} 台 AP：按你在完善需求里选的「不用统一管理」，不自动配本地无线控制器；若现场要集中纳管，可改选「要统一管」或另配 AC"
        ));
    }

    // D-576（用户 2026-12-11 当场定性）：光 AP 能被独立控制器纳管，不是只能靠云。
    //
    // **证据必须分两层说，混说就是造假**（review 285 的打回点）：
    //  ① 库内 dump 原值（可机检）：六槽 OLT 的「整机 ONU 接入数」= `400（产品自身能力）`
    //     / `800（配套 <该网关型号> 使用）`——这 800 指向的是**出口网关**，不是 AC；
    //     三槽机框页「必须搭配对应规格的独立 AC 使用」并没有进 dump，属页面口证。
    //  ② 控制器侧 dump 只有「最大可管理设备数量 1200」，**没有 ONU / 光 AP 字样**；
    //     官网页话术是「可管理 AP、交换、网关全部设备」。
    // 所以「光 AP 由独立 AC 纳管」是**用户定性**（事实层），不是我这条链路上证出来的推论。
    // 处理办法：光 AP 单能配控制器（按 `mesh_managed_devices` 筛容量），
    // 但提示里不许断言「统一管理 AP」，只写「已配控制器 + 纳管路径现场确认」。
    //
    // **门槛按族分开**（用户 2026-12-11 当场拍板「超过 200 台才配」）：
    //  以太网 AP 单 ≥100 台配（D-358 原口径，不变）；
    //  光 AP 单 **>200 台** 才配——依据是网关侧官网登记「最大可管理 AP 数(路由模式) = 200」，
    //  100~200 台网关自己管得下，多配一台就是多花 4,550。用户明确选了这个口径。
    let optical_day: bool = demand.optical_ok
        || demand
            .lines
            .iter()
            .any(|l| matches!(l.class.as_deref(), Some("optical_ap") | Some("olt")));
    const GATEWAY_MAX_APS: u32 = 200;
    // AP 台数是否只是占位（客户只写了「AP 要几个口」没写台数）：
    // 判据取层标签里的占位标记，不猜台数——占位时 AC 结论必须降成条件句。
    let placeholder_ap_qty = demand.lines.iter().any(|l| {
        matches!(l.class.as_deref(), Some("ap") | Some("optical_ap"))
            && (l.label.contains("按端口写的") || l.label.contains("按 1 台占位"))
    });
    // D-859：以太网 AP 按档位阈值配独立 AC（经济 200 / 均衡 150 / 性能 100），
    // 所以全局补 AC 行只在达到最低档阈值（性能 100）时先建出来；
    // 没达标的档位在 plan_all_tiers_full 里跳过这行，改由网关内置 AC 管并卡路由模式管理数。
    // 光 AP 仍沿用 D-576 的 >200 全局口径（用户未改）。
    let floor = if need_ac_pref == Some("true") {
        0
    } else if optical_day {
        GATEWAY_MAX_APS + 1
    } else {
        independent_ac_threshold(Tier::Performance)
    };
    if aps < floor {
        // D-358：不足 100 台不单独配，由出口网关自带 AC 承担——但必须把「谁在管」说出来（D-276②）。
        // review 282 ⑤：原来写「由出口网关自带 AC 或云平台统一管理」——网关侧 0 台登记了
        // 「可管理 AP 数」，这句是在断言没证据的事。改成把「未登记」说出来。
        let cheapest_ac = cands
            .iter()
            .filter(|c| c.cls.as_deref() == Some("ac"))
            .map(|c| c.cost)
            .fold(f64::INFINITY, f64::min);
        let price_hint = if cheapest_ac.is_finite() {
            format!("另配 AC 约 {cheapest_ac:.0} 元/台")
        } else {
            "另配 AC（库里暂无 AC 型号，需另行采购）".to_string()
        };
        // review 288 P1：原来这里写「官网登记『最大可管理 AP 数(路由模式) 200』，网关自己管得下」——
        // 那个 200 是库里最贵那台网关（<该网关型号>）的登记值，而本单实际交付的常是几口百元机
        // （官网登记 32 台），同一函数上一段注释还写着「网关侧 0 台登记了可管理 AP 数」，
        // 同一屏两个口径。门槛是**用户拍的整网口径**，不是本机型号能力：照实这么写。
        let why = if optical_day {
            format!(
                "按用户口径（光 AP 单不超过 {GATEWAY_MAX_APS} 台）不单独配控制器——**这是整网口径、不是本机型号口径**：光 AP 是否走同一口径官网也没写，请按设备版本现场确认"
            )
        } else {
            // D-859：三档阈值（经济 200 / 均衡 150 / 性能 100）；占位台数时降成条件句。
            let rule = "经济档 ≥200 台、均衡档 ≥150 台、性能档 ≥100 台才单独配独立 AC；未达阈值的档位由出口网关内置 AC 管理（所选网关须满足路由模式下可管理 AP 数）";
            if placeholder_ap_qty {
                format!(
                    "AP 台数现在是**按 1 台占位**算的，所以「不单独配无线控制器」只是占位口径下的结论——{rule}；实际台数以现场为准"
                )
            } else {
                format!(
                    "本单 {aps} 台 AP 未达独立 AC 阈值（{rule}）；选云平台管理则无需本地 AC"
                )
            }
        };
        return Some(format!(
            "· 本方案 {aps} 台 AP，{why}。若客户要求本地集中管理、或现场设备版本需要独立控制器，{price_hint}并重新核价"
        ));
    }

    let best = cands
        .iter()
        .filter(|c| c.cls.as_deref() == Some("ac"))
        .filter_map(|c| {
            let cap = *c.supply.get("mesh_managed_devices")?;
            (cap >= f64::from(need)).then_some((c.cost, c))
        })
        .min_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

    let Some((_, pick)) = best else {
        let top = cands
            .iter()
            .filter(|c| c.cls.as_deref() == Some("ac"))
            .filter_map(|c| c.supply.get("mesh_managed_devices").copied())
            .fold(0.0_f64, f64::max);
        return Some(format!(
            "· [负偏离] 本方案 {aps} 台 AP（连交换机共 {need} 台）需要无线控制器，但库里能管得下的 AC 没有（登记最大 {top:.0} 台）——需多台堆叠 / 改云管理 / 另补 AC 型号后重出"
        ));
    };

    demand.lines.push(LineSpec {
        label: "无线控制器（按整网常规补的）".into(),
        class: Some("ac".into()),
        qty: 1,
        hard: vec![Requirement {
            slot: "mesh_managed_devices".into(),
            kind: Kind::AtLeast(f64::from(need)),
        }],
        expect: vec![],
        models: vec![pick.sku.clone()],
        need_poe_budget: false,
        auto_added: true,
        layer: None,
    });
    // review 287 必修②（挂三轮）：行名里原来带「统一管理 AP」——注释上面 40 行写着不许这么断，
    // 报价单第一列却照写。行名只是提示文案，纳管路径交给 `tail` 那句「现场确认」。
    // review 285 建议①：**别断言纳管路径**。官网只写「可管理 AP、交换、网关全部设备」，
    // 光 AP 怎么进来没有一句原文，只能说「配了控制器」，现场确认。
    let optical = demand.optical_ok
        || demand
            .lines
            .iter()
            .any(|l| matches!(l.class.as_deref(), Some("optical_ap") | Some("olt")));
    let tail = if optical {
        "（光 AP 的纳管路径：官网页只写「可管理 AP/交换/网关」，没点名光 AP，现场按设备版本确认；也可走云平台。若不需要本地控制器，整层删掉，省一台）"
    } else {
        "若现场走云平台管理、不需要本地 AC，可整层删掉"
    };
    let tier_note = if optical_day {
        format!("按光 AP 口径（超过 {GATEWAY_MAX_APS} 台）补")
    } else if need_ac_pref == Some("true") {
        "按你在完善需求里选的「要统一管理」补".to_string()
    } else {
        format!(
            "按档位阈值（经济≥{} / 均衡≥{} / 性能≥{} 台 AP）在需要独立 AC 的档位补",
            independent_ac_threshold(Tier::Economy),
            independent_ac_threshold(Tier::Balanced),
            independent_ac_threshold(Tier::Performance)
        )
    };
    Some(format!(
        "· 本方案 {aps} 台 AP（连交换机共 {need} 台），{tier_note} 1 台无线控制器：在能管得下 {need} 台的机型里取成本最低的那台；未达阈值的档位不配独立 AC，由出口网关内置 AC 管理并校验路由模式可管理 AP 数；{tail}"
    ))
}

/// 该品类一台都没登记过的槽位，不作为硬约束。
///
/// round 459（review 457 P2-457-1）：review 拍的点是对的——`机房 4 个光口，2 台路由器`
/// 在 457 变成「无金额」，而 gateway 23 个型号里 `fiber_ports` 记录是 **0 条**。
/// 那不是「这台没有」，是「这个品类没有这条参数」：把没有的槽位当硬约束，等于把句子判死，
/// 而且补参也补不出来（补参只能补个别型号，改不了品类字段）。
///
/// 只降「整层品类一台都没有」的槽位；有任何一台登记过就不动（缺值进人工，那是另一回事）。
fn relax_slots_no_class_has(demand: &mut Demand, cands: &[Cand]) -> Vec<String> {
    let mut notes = Vec::new();
    for line in demand.lines.iter_mut() {
        let Some(cls) = line.class.clone() else { continue };
        let pool: Vec<&Cand> = cands.iter().filter(|c| c.cls.as_deref() == Some(cls.as_str())).collect();
        if pool.is_empty() {
            continue;
        }
        let mut kept = Vec::new();
        for req in std::mem::take(&mut line.hard) {
            // **只在「端口类槽位」上放行**，而且是「整类一台都没有」那种。
            // 459 实测两个反例把边界钉住了：
            //   ① `poe_budget` 全库 0 行（这是按机型算出来的派生量，不是漏抓）——放松它等于
            //      把「整网要 700W PoE」这条悄悄丢掉（t284 从配不出来变成有价，就是这么来的）；
            //   ② `chassis` 的端口来自线卡，整机层本来就没有 `fiber_10g_ports` 行——放松它
            //      反而把框式机的万兆要求抹了（t363 从 39880 变成无价）。
            // 所以：非 `*_ports` 槽位一律不动；机框（端口在线卡上）一律不动。
            let is_port_slot = req.slot.ends_with("ports");
            if !is_port_slot || cls == "chassis" {
                kept.push(req);
                continue;
            }
            let any_data = pool.iter().any(|c| c.facts.iter().any(|f| f.slot == req.slot));
            if any_data {
                kept.push(req);
            } else {
                let human = match req.slot.as_str() {
                    "fiber_ports" => "光口",
                    "copper_ports" => "电口",
                    "ten_g_ports" => "万兆口",
                    other => other,
                };
                // round 461（review 459 P3-459-2）：量词和数字别再拼两次——上一版第二处
                // `{}个{human}` 会把「4 个光口」渲染成「4个光口」，`AtMost` 分支同样贴死。
                let spec = match &req.kind {
                    Kind::AtLeast(n) => format!("{n:.0} 个{human}"),
                    Kind::AtMost(n) => format!("不超过 {n:.0} 个{human}"),
                    _ => human.to_string(),
                };
                notes.push(format!(
                    "「{}」写了 {spec}：这一品类的型号库里**都没有登记{human}这项参数**（不是缺货，是官网/参数表里没有这一项）——本层按台数先出，{spec}的落点请装机前人工核，别默认已满足",
                    line.label
                ));
            }
        }
        line.hard = kept;
    }
    notes
}

/// 这一行在库里**有没有一台能过硬约束**（证据不足也算——补参后可能就过了）。
///
/// 与 `triage` 判「可选」用的是同一个 `judge_all`，不是自己近似一遍；`cands` 为空时
/// （`ensure_gateway` 那条路还没有候选）一律当「有」，保持它原有的行为不变。
fn line_has_any_candidate(line: &LineSpec, cands: &[Cand]) -> bool {
    if cands.is_empty() {
        return true;
    }
    let cls = line.class.as_deref();
    cands
        .iter()
        .filter(|c| match (cls, c.cls.as_deref()) {
            (Some(want), Some(got)) => want == got,
            _ => true,
        })
        // **必须 `is_clean()`**：`blocked.is_empty()` 把「缺这项参数」也算过
        // （缺值进 `needs_review`，不是 blocked）。用错就会把「核心要 400 电口、库里都没这号参数」
        // 当成「核心可选」——正是 P3-308-1 造单里的形状。
        .any(|c| judge_all(&line.hard, &c.facts).is_clean())
}

/// 这一层会不会被 ONU 顶掉（全光单的 D-549 等价品类）。
///
/// 只在两件事同时成立时返回真：① 层位/拓扑允许 ONU 顶（`onu_may_fill_switch`，与装配同一条闸）；
/// ② 候选池里真有一台 ONU 过得了这层的硬约束。缺一不可——只看层位，
/// 客户写「万兆上联」时会把真交换机误判成「挂在分光器后面」，网关下联又少算（round 312 造单实测）。
fn onu_fills_layer(line: &LineSpec, idx: usize, lines: &[LineSpec], cands: &[Cand]) -> bool {
    if !onu_may_fill_switch(line, idx, lines) {
        return false;
    }
    cands
        .iter()
        .filter(|c| c.is_optical() && c.cls.as_deref() == Some("onu"))
        .any(|c| judge_all(&line.hard, &c.facts).is_clean())
}

/// 网关**直接下联**的台数，以及「有没有交换层」。
///
/// 抽出来是因为两处要用同一本账：① 整网方案里自动补的网关（`ensure_gateway`）；
/// ② 客户自己写了网关行、却没写端口要求（`require_ports_for_explicit_gateway`，round 306 加）。
///
/// **round 308 重写（review 306 P2）**：原来判「有没有核心/汇聚层」靠**端口形状**
/// （光口 ≥24 且电口 ≤4），而 `link.rs::build_links` 建边用的是 **D-569 层位**
/// `effective_layer()`。客户写「汇聚交换机 24 电口」这种最自然的写法，形状判据一个都认不出，
/// 于是把接入层全当网关直连：`r275_chain10` 同一屏打出「按下游 30 台 + 1 个上行估」和
/// 「要接 10 台」（差 1 个口），三倍差；更糟的是「核心 24 电口 + 10 接入」单里
/// 网关实际只上联核心 1 个口，却被判「要 12 口、库里最宽的 10 口够不上」，
/// 经济档从 4,160 涨到 4,383，还附一句「要走交换机串联」——【连接】里根本没有缺口。
///
/// 现在与 `build_links` **同一条规则**：交换机按层位排序（层位高的在上、判不出的垫底），
/// 每行挂到它前面最近一个层位更高的行，挂不上就挂网关 —— 也就是
/// **层位最高的那一层才直连网关，其余层藏在它后面**。判不出的行搭不到上层，只能直连网关。
fn gateway_downstream_units(demand: &Demand, cands: &[Cand]) -> (u32, bool) {
    let switches: Vec<&LineSpec> = demand
        .lines
        .iter()
        .filter(|l| matches!(l.class.as_deref(), Some("switch") | Some("chassis")))
        .collect();
    let rank_of = |l: &LineSpec| -> u8 {
        effective_layer(&l.label, l.layer.as_deref())
            .map(layer_rank)
            .unwrap_or(0)
    };
    // 层位最高的那一层 = 直连网关的那一层（与 build_links 排序后「挂不上」的那批一致）。
    //
    // round 309（review 308 P3-308-1）：**这一层库里要是根本选不出机型，就得跳到下一层**。
    // 造单实测：出口网关 + 核心 400 电口（库里没有）+ 接入 10 台 —— 核心这行 0 台可选，
    // 实际接线是接入 10 台直连网关（【连接】如实说 10 台），门槛却按「核心 1 台 + 1 = 2」
    // 算、不触发任何约束，同屏又是两个数。现在按「这一行在库里有没有一台过得了硬约束」筛，
    // 选不出的层不参与「最高层」的比较——与实际建边（只按选出来的行）同一个集合。
    // round 310（自查造单 `t310_opt_switch`）：**全光单里接入层的交换机不在网关的账上**。
    // 客户写「出口网关 + 接入交换机 10 台 + 光 AP 100 台」时，引擎给这一层配的其实是 ONU
    // （D-549 等价品类），接线是 `网关 → OLT → 分光器 → 接入交换机`——【连接】里网关只挂 1 台 OLT。
    // 原口径把「OLT 台数 + 接入交换机台数」一起加，打出「按下游 11 台 + 1 个上行估，这一层要 12 个电口，
    // 库里最宽也只有 10」，客户照这句话会以为要串联/加交换机，实际只差 2 个口。
    // 判据：**有 OLT 时，接入层（rank 1）的行挂在分光器下面**，不直连网关；
    // 核心 / 汇聚（rank ≥2）与判不出层位的行仍按 D-569 口径直连网关（`build_links` 同规则）。
    let has_olt = demand.lines.iter().any(|l| l.class.as_deref() == Some("olt"));
    // round 312（自查造单 `t312b_opt_sw_fiber`）：上一版「有 OLT 就把接入层排除」砍得过头。
    // 客户写「接入交换机 24 电口 + 2 个万兆上联」时，ONU 的光口是 PON 复用口、顶不了上联
    // （`onu_fill_block_reason` 会拦），引擎选的是真以太网交换机，**它是直连网关的**
    // ——【连接】写「共 11 台、差 7 个」，门槛却因为「有 OLT」把这层排掉、一句不说。
    // 判据改成：只有**这一层确实能被 ONU 顶掉**（层位允许 + 有能过硬约束的 ONU 候选）时，
    // 才把它当成挂在分光器后面、不算网关口。
    // round 317（review 310 P2）：判不出层位的交换行（标签只写「交换机」）原来不在这条排除里——
    // 同一个现场只把标签写成「接入交换机」，就多算 10 台、多一句「12 个电口够不上」、多 223 元，
    // 而接线里引擎给它配的就是 ONU（挂分光器，根本不占网关口）。
    // 判据回到「这台最后会不会变成 ONU」：层位是接入**或判不出**，且候选池里真有 ONU 过得了硬约束。
    let excludes_under_optical = |i: usize| -> bool {
        let l = &demand.lines[i];
        // round 325（review 317 P2）：ONU 是**全光单**里的等价品类，两个前置必须先成立，
        // 否则「池里有 ONU 过得了这层硬约束」会被读成「这一行会变成 ONU」：
        //   ① 这单真在跑光偏好（`legacy_ethernet` 的利旧单根本不跑，ONU 不会出现）；
        //   ② 这一行没钉死以太网型号（点名了就替不掉，客户点的就是以太网交换机）。
        // 实测 `t325_pin_eth`（全光单，接入层标签「交换机」、钉死 8 电口机 ×10）：
        // 改前把它当 ONU 排掉 → 网关只要 4 个口（321 元）、偏离「差 7」、还留着
        // 「库里最宽的 10 口够不上 12 个」这种不存在的缺口；而它实际是直连网关的 10 台以太网交换机。
        if !demand.optical_ok || demand.legacy_ethernet {
            return false;
        }
        // round 337（收 review 328 建议、原地改名）：原名 `pins_ethernet_only` 说的是
        // 「点名了型号」+「姓以太网」，读起来像「这一行只点了以太网机型」；
        // 实际判的是**点名清单里一台光族都没有**（点了几台、有没有混着光机都不影响这一句）。
        let pinned_without_any_optical = !l.models.is_empty()
            && !l
                .models
                .iter()
                .any(|sku| cands.iter().any(|c| &c.sku == sku && c.is_optical()));
        if pinned_without_any_optical {
            return false;
        }
        let accessish = rank_of(l) == layer_rank("access") || rank_of(l) == 0;
        has_olt && accessish && onu_fills_layer(l, i, &demand.lines, cands)
    };
    let usable: Vec<&LineSpec> = switches
        .iter()
        .copied()
        .filter(|l| {
            // 找回行下标：`switches` 是 `demand.lines` 的引用，按指针相等定位。
            let idx = demand
                .lines
                .iter()
                .position(|x| std::ptr::eq(x, *l))
                .unwrap_or(usize::MAX);
            !excludes_under_optical(idx)
        })
        .filter(|l| line_has_any_candidate(l, cands))
        .collect();
    let top_rank = usable.iter().map(|l| rank_of(l)).max();
    let upstream_units: u32 = match top_rank {
        Some(top) => usable
            .iter()
            .filter(|l| rank_of(l) == top)
            .map(|l| l.qty)
            .sum(),
        None => 0,
    };
    // 没有交换机层时（只有 AP、或 AP + 摄像头），这些设备也要落到网关的口上，
    // 不能因为"没交换机"就让端口约束消失——那样 4 口家用机会被放行（N-173-6）。
    // review 273 必修（P2）：全光单里网关下接的是 **OLT 台数**。原来这里只数交换机与
    // AP / 摄像头，光族 AP 改判后连 AP 都数不到 → `direct_units = 0` → 网关不加任何端口
    // 约束，引擎自己挑了一台只有 4 个净下联口的机子去接 10 层 OLT，再回头叫客户换网关，
    // 而库里明明有更宽、还更便宜的型号。现在把 OLT 台数算进来。
    let olt_units: u32 = demand
        .lines
        .iter()
        .filter(|l| l.class.as_deref() == Some("olt"))
        .map(|l| l.qty)
        .sum();
    // 有 OLT 时终端同样不直连网关（在分光器/ONU 后面），否则同一台设备会被数两遍。
    let terminal_units: u32 = if switches.is_empty() && !has_olt {
        demand
            .lines
            .iter()
            .filter(|l| matches!(l.class.as_deref(), Some("ap") | Some("camera")))
            .map(|l| l.qty)
            .sum()
    } else {
        0
    };
    let direct_units = olt_units + upstream_units + terminal_units;
    let has_switch_layer = !switches.is_empty();
    (direct_units, has_switch_layer)
}

pub fn ensure_gateway(demand: &mut Demand, cands: &[Cand]) -> Option<String> {
    let has_gw = demand
        .lines
        .iter()
        .any(|l| matches!(l.class.as_deref(), Some("gateway") | Some("router")));
    // D-823：录了外网宽带就说明这单要落地出网，哪怕原需求只有一层也按出口网关补出来，
    // 否则「外网宽带 → 配 2.5G 口网关」在单层单里没有落点。
    let has_wan_bandwidth = demand
        .ctx
        .get("wan_bandwidth_mbps")
        .and_then(|v| v.trim().parse::<f64>().ok())
        .is_some_and(|v| v > 0.0);
    let whole = looks_like_whole_network(demand);
    if has_gw || (!whole && !has_wan_bandwidth) {
        return None;
    }
    // 网关的 LAN 口得接得下所有接入交换机，否则就是「网关门数不够」——
    // 实测不约束的话会给 130 间客房的酒店配一台 4 口家用级路由，那是方案错，不是排序错。
    // 先分清「核心/汇聚层」和「接入层」：判据与 mark_poe_budget_required 同口径
    // （光口 ≥24，或有万兆上联且电口不多于 4 个）。
    //
    // D-544 连带修（族隔离后暴露）：原来把**所有**交换机台数都当网关的 LAN 口需求，
    // 案例 11 合计 24 台接入 → 网关要电口 ≥24 → 真网关（EG 系列 10 口）全被淘汰，
    // 结果由易光的 24 口 PON 设备 MODEL-0170 顶上——**这才是那台假网关能进来的通道**。
    // 有核心层时网关只上联核心，不接每台接入，端口需求按核心台数算才对。
    // review 309 P3-309-1：原来这里传 `&[]`（一律当「有」），D-572 ③ 却写「与自动补网关同一本账」——
    // 条款与代码相反。现在改收真实候选池：自动补网关也跳过「库里选不出机型」的层，
    // 与 `build_links` / 显式门槛共用同一个判断。调用点必须在 `load_candidates` 之后（现序如此）。
    let (direct_units, has_switch_layer) = gateway_downstream_units(demand, cands);
    // review 284 必修①（P1 潜在）：无线控制器也要占网关一个口（`build_links` 里就有一条
    // `网关 → 无线控制器` 的边），但补 AC 发生在选完网关之后 → 网关刚好插满时 AC 一来必差 1，
    // 而库里 6 口机型只贵几百。把 AC 台数并进端口需求，选型一次算够。
    // review 286 P2（承 284 ①）：**AC 只在没有交换层时才吃网关的口**。
    // 管理设备通常是就近挂在接入/核心交换机上，不是直连网关；原来一律算到网关头上，
    // 在「网关正好顶到天花板」那档会把本来能交付的单判成差 1（9 台接入 + 100 台 AP：
    // 不算 AC 正好 10 口插满，算上 AC 变 11 口 → 库里最宽也只有 10）。接线口径与 `link.rs` 必须一致。
    let ac_units: u32 = if has_switch_layer {
        0
    } else {
        demand
            .lines
            .iter()
            .filter(|l| l.class.as_deref() == Some("ac"))
            .map(|l| l.qty)
            .sum()
    };
    let want = direct_units + ac_units + 1;
    let mut hard = Vec::new();
    // 门槛设在「要接 ≥2 台下游」：只要 2 口（1 台下游 + 1 个上行）的网关现实里几乎不缺，
    // 而按缺失参数硬筛会把**没登记端口数**的便宜机型直接剔掉——实测单台 OLT 的光单因此
    // 从 105 的机型跳到 321，多花 216，只为一句「保证它有 2 个口」。真正要防的是
    // 「4 口机接 10 层 OLT」，从 want > 2 起约束才有区分意义。
    if want > 2 {
        hard.push(Requirement {
            slot: "copper_ports".into(),
            kind: Kind::AtLeast(want.min(24) as f64),
        });
    }
    let gw_label = if whole {
        "出口网关（按整网常规补的，不需要可删）"
    } else {
        "出口网关（按外网宽带补的，不需要可删）"
    };
    demand.lines.insert(
        0,
        LineSpec {
            label: gw_label.into(),
            class: Some("gateway".into()),
            qty: 1,
            hard,
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: false,
            auto_added: true,
            layer: None,
        },
    );
    let mut msg = if whole {
        "方案里补了出口网关：整网要落地，总得有个出网的口子。这层是补的，不需要可以整层删掉。".to_string()
    } else {
        "方案里补了出口网关：已录入外网宽带，需要一台网关落地出网。这层是补的，不需要可以整层删掉。".to_string()
    };
    // 截断必须说出来。静默按 24 口封顶，等于给 30 台接入配一台 24 口网关，
    // 用户只会看到"配了台连不下的机器"，却不知道为什么（N-173-6）。
    if want > 24 {
        msg.push_str(&format!(
            "\n  注意：下游 {direct_units} 台，网关只按 24 口约束——多的部分现场要走交换机级联/堆叠，别再往网关上加。"
        ));
    }
    Some(msg)
}

/// 自动补的网关，端口要求要落在库内真有的宽度上。
///
/// review 273（P3③）：`ensure_gateway` 把「下联台数 + 1」当硬条件写死，库里最大网关都不够时
/// 会判成「这层没选出机型」——现场明明能靠串联/中间加交换机解决，整单却被毙。
/// 这里按**库内最宽的网关**封顶，并在封顶时说清「库里最宽就这么多」，把选择权交回客户。
///
/// 只动**引擎自己补的**那一行（标签前缀），客户自己写的网关行不碰——他们插不下是
/// 现场的拓扑问题，不该由引擎替他改需求。
/// 品类表里某品类有多少台成品。
///
/// 判「库里到底有没有这个品类」只能数**品类表**，不能数候选池：候选池至少被两道闸削过
/// （`filter_home_routers` 删家用路由、`load_candidates` 在 `optical_ok == false` 时删整族光机），
/// 用池子数出来的 0 会变成对客户说「库里没有这个品类」——那是假话。
pub fn count_class(classes: &std::collections::BTreeMap<String, String>, cls: &str) -> usize {
    classes.values().filter(|c| c.as_str() == cls).count()
}

/// 品类表里某品类的台数，**以库里 `role='finished'` 为真**（review 302 P3③）。
///
/// `count_class` 只看表：哪天有人改了 role 或下架却没重跑生成脚本，台数就虚高，
/// 而报错句（「库里 N 台 X 成品」）会跟着数错——这正是 round 299 修的那个 bug 的镜像。
/// 这里返回 `(表 ∩ 库成品 的台数, 表里有但库里不是成品/查不到的台数)`；后者 > 0 说明表该重生成。
pub fn count_class_in_db(
    db: &ictwb_db::Db,
    classes: &BTreeMap<String, String>,
    cls: &str,
) -> (usize, usize) {
    let conn = db.connection();
    let mut stmt = conn
        .prepare("SELECT sku_id FROM sku WHERE role = 'finished'")
        .expect("读 sku");
    let finished: std::collections::BTreeSet<String> = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .expect("query sku")
        .filter_map(Result::ok)
        .collect();
    let mut hit = 0;
    let mut drift = 0;
    for (model, c) in classes {
        if c.as_str() != cls {
            continue;
        }
        if finished.contains(model) {
            hit += 1;
        } else {
            drift += 1;
        }
    }
    (hit, drift)
}

/// 库里网关的最宽口数：`(最宽下联电口, 最宽总口数含光口)`。
///
/// 抽出来是为了能单测——`clamp_gateway_ports` 要吃一个 `Demand`，不好在单测里造，
/// 而口径错误恰恰出在这个 max 上（见函数体注释）。
pub fn gateway_widest_ports(cands: &[Cand]) -> (f64, f64) {
    let is_gw = |c: &Cand| c.cls.as_deref() == Some("gateway") || c.cls.as_deref() == Some("router");
    let copper = cands
        .iter()
        .filter(|c| is_gw(c))
        .map(|c| c.supply.get("copper_ports").copied().unwrap_or(0.0))
        .fold(0.0f64, f64::max);
    let total = cands
        .iter()
        .filter(|c| is_gw(c))
        .map(|c| {
            c.supply.get("copper_ports").copied().unwrap_or(0.0)
                + c.supply.get("fiber_ports").copied().unwrap_or(0.0)
                + c.supply.get("fiber_10g_ports").copied().unwrap_or(0.0)
        })
        .fold(0.0f64, f64::max);
    (copper, total)
}

pub fn clamp_gateway_ports(demand: &mut Demand, cands: &[Cand]) -> Option<String> {
    let idx = demand.lines.iter().position(|l| {
        l.class.as_deref() == Some("gateway") && l.auto_added
    })?;
    // 库内网关的「最宽口数」。**必须与被它改写的门槛同口径**——门槛是 `copper_ports`，
    // 这里就不能拿「电口 + 光口」去比。
    //
    // 原实现按 `电口 + 千兆光 + 万兆光` 取 max，理由是「与 `downlink_per_unit` 同口径」。
    // 但 `triage` 判的就是 `copper_ports`：库里有一台 8 电 + 4 光的网关时，clamp 认为最宽
    // 12 口、把门槛从 14 压到 12，可**没有一台网关有 12 个电口**，整层直接 0 候选、
    // 整单判不可交付——比不改还糟（`t292_acport` 在系列名全开的表上复现：
    // 「这一层 0 台可选：库里 42 台 gateway 成品，这一档一台都没选上」）。
    // 光口能不能当下联是另一个问题（口径变更，要单独拍板），这里只保证「压到的上限确实有人满足」。
    // 名字必须和度量一致：第一个是**下联电口**数（就是门槛压的那个量），第二个才是含光口的总数。
    // round 300 的 bug 正是「量的和压的不是同一个量」，名字再反着放，下一个人还要踩一次。
    let (max_copper, max_with_optical) = gateway_widest_ports(cands);
    if max_copper <= 0.0 {
        return None;
    }
    // D-858：面板 AP 场景的网关要按档位带机量挑机型（经济 300 / 均衡 400~500 / 性能 700~1000 等），
    // 若把不满足的下联口门槛压成「最宽 10 口」，候选池就只剩 300 / 600 两档，三档又会并成同款。
    // 这种「本来就没有任何网关满足下联口数」的情况，面板 AP 单直接撤掉端口硬门槛，
    // 让带机量分档去选，端口不够照旧在提示里说清（其余场景维持原封顶口径）。
    let explicit_terminals = demand
        .ctx
        .get("terminals")
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|n| *n > 0.0)
        .is_some();
    let panel_mode = !explicit_terminals && demand.lines.iter().any(is_panel_ap_line);
    let line = &mut demand.lines[idx];
    let Some(req) = line.hard.iter_mut().find(|r| r.slot == "copper_ports") else {
        return None;
    };
    let want = match req.kind {
        Kind::AtLeast(v) => v,
        _ => return None,
    };
    if want <= max_copper + 1e-9 {
        return None;
    }
    if panel_mode {
        line.hard.retain(|r| r.slot != "copper_ports");
    } else {
        req.kind = Kind::AtLeast(max_copper);
    }
    // review 274 建议①：`want` 里已经含了 1 个上行口，原文「要接 N 个下联（含 1 个上行口）」
    // 自相矛盾——N 既当下联又当总数。拆成「下游台数 + 1 个上行 = 总数」。
    let down = (want - 1.0).max(0.0);
    let optical_note = if max_with_optical > max_copper + 1e-9 {
        format!(
            "（另有网关加上光口能把总数做到 {max_with_optical:.0} 个，但这一层按**下联电口**算，光口不计）"
        )
    } else {
        String::new()
    };
    let choice = if panel_mode {
        "已按档位带机量优先选型"
    } else {
        "已按最宽的那台配"
    };
    Some(format!(
        "出口网关这层：要接 {down:.0} 台下游 + 1 个上行 = {want:.0} 个口，已定品类的网关里最宽也只有 {max_copper:.0} 个电口（净下联 {:.0} 个）{optical_note}——{choice}，多出来的部分现场要走交换机串联或中间加一台，不要再往网关上加。报价单里若有还没定品类的设备，可能还有更宽的机器；先把品类定完，再决定要不要加交换机。",
        (max_copper - 1.0).max(0.0)
    ))
}

/// 客户自己写了网关行、却**没写端口要求**时，按下游台数补一条电口门槛
/// （用户 2026-12-11 拍板，收 review 304 那条裁定）。
///
/// 为什么要有：不补的话，客户只写「出口网关」= 引擎放弃一切端口要求，于是给 10 层汇聚
/// 直连的单配了一台 4 口机，再回头叫客户换网关——方案错，不是排序错。
/// **这不推翻 review 274**：274 的原意是「客户点名**型号**就别强加要求」，判据是型号 vs 品类。
/// 只写品类、没写端口，本来就等于把「接得下」这件事交给引擎。
///
/// 口径四条：
/// - 只在**唯一一行**显式网关时补；≥2 台网关的接法（主备 / 双出口）没定，补出来的单台要求
///   会替客户做决定（与 `link::gateway_port_shortfalls` 的 278/279 口径一致）；
/// - `qty=1`、`models` 为空、该行没有任何 `copper_ports` 要求；
/// - 门槛 = `min(下游台数 + 1, 库里最宽电口)`：库里最宽都够不上时按最宽取，
///   剩下的缺口照旧进偏离清单（不能因为够不上就退回一台更窄的）；
/// - 下游台数走 `gateway_downstream_units`，与自动补网关那本账同源。
pub fn require_ports_for_explicit_gateway(demand: &mut Demand, cands: &[Cand]) -> Option<String> {
    let (max_copper, max_with_optical) = gateway_widest_ports(cands);
    if max_copper <= 0.0 {
        // 库里一台网关都没登记电口数：补了也没人满足，等于把整层筛空。
        return None;
    }
    let idxs: Vec<usize> = demand
        .lines
        .iter()
        .enumerate()
        .filter(|(_, l)| matches!(l.class.as_deref(), Some("gateway") | Some("router")))
        .map(|(i, _)| i)
        .collect();
    if idxs.len() != 1 {
        return None;
    }
    let idx = idxs[0];
    let (down, has_switch_layer) = gateway_downstream_units(demand, cands);
    // review 309 S-309-1：控制器没有交换层可挂时**也占网关一个口**（`build_links` 就有一条
    // `网关 → 无线控制器` 的边、`ensure_gateway` 的 `want` 里也含 `ac_units`），
    // 显式门槛原来看不见这 1 个口，两边差一个口——库里若缺「净 N 口」那台就会露头。
    // 有交换层时控制器挂交换机，不占网关（与 289/295 的挂层规则一致）。
    let ac_units: u32 = if has_switch_layer {
        0
    } else {
        demand
            .lines
            .iter()
            .filter(|l| l.class.as_deref() == Some("ac"))
            .map(|l| l.qty)
            .sum()
    };
    let need = down + ac_units;
    // 只要 2 口（1 台下游 + 1 个上行）现实里几乎不缺，从 ≥2 台下游起约束才有意义
    // ——与 `ensure_gateway` 里 `want > 2` 同一个判据。
    if need < 2 {
        return None;
    }
    let want = (need as f64 + 1.0).min(max_copper);
    if want <= 2.0 {
        return None;
    }
    {
        let line = &demand.lines[idx];
        if line.qty != 1
            || !line.models.is_empty()
            || line.auto_added
            || line.hard.iter().any(|r| r.slot == "copper_ports")
        {
            return None;
        }
    }
    demand.lines[idx].hard.push(Requirement {
        slot: "copper_ports".into(),
        kind: Kind::AtLeast(want),
    });
    // 措辞分两路：够得上就说「按接得下挑」；够不上就说「按最宽的配」，
    // **不能**先说「已按 31 个挑机」再说「库里只有 10 个」——那是自相矛盾。
    let capped = (need as f64 + 1.0) > max_copper + 1e-9;
    let tail = if capped {
        // 「够不上」这四个字必须说，但不能自己编一个缺口数：这里的下游台数是**估算**
        // （没核心层时把接入层全算进来），真实缺口要看【连接】那行按实际接线算的口。
        format!(
            "库里最宽的网关也只有 {max_copper:.0} 个电口（净下联 {:.0} 个），够不上这一层要的：已按最宽的配。实际接线若仍差口，以【连接】与偏离清单那条为准——现场要走交换机串联或中间加一台",
            (max_copper - 1.0).max(0.0)
        )
    } else {
        format!(
            "库里最宽的网关有 {max_copper:.0} 个电口，这一行按「接得下」挑，不再纯比价挑便宜的"
        )
    };
    let optical_note = if max_with_optical > max_copper + 1e-9 {
        format!(
            "（另有网关加上光口总数能做到 {max_with_optical:.0} 个，但下联按**电口**算，光口不计）"
        )
    } else {
        String::new()
    };
    let ac_note = if ac_units > 0 {
        format!(" + 控制器 {ac_units} 台")
    } else {
        String::new()
    };
    Some(format!(
        "· 你写了出口网关但没写端口要求：按下游 {down} 台{ac_note} + 1 个上行估，这一层要 {:.0} 个电口。{tail}{optical_note}",
        need as f64 + 1.0
    ))
}

/// 家用级无线路由名单（D-575，用户 2026-12-11 拍板：「家用路由器不进非家用场景及有线网络配单」）。
///
/// 名单本身**不写进代码**（R-03：代码里出现真实型号即 CI 不通过），放 `.local/home-router.tsv`，
/// 第一列型号前缀或精确型号、第二列官网定位依据。文件不存在 = 名单为空（不做任何排除）。
const HOME_ROUTER_LIST: &str = ".local/home-router.tsv";

fn home_router_patterns() -> Vec<String> {
    std::fs::read_to_string(crate::paths::resolve_repo_relative(HOME_ROUTER_LIST))
        .map(|t| parse_home_router_list(&t))
        .unwrap_or_default()
}

fn parse_home_router_list(text: &str) -> Vec<String> {
    text.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split('\t').next())
        .map(|m| m.split_whitespace().collect::<String>().to_uppercase())
        .filter(|m| !m.is_empty() && m != "型号")
        .collect()
}

/// 场景准入（D-575）：家用路由器**不进非家用场景、也不进有线（以太网）配单**。
///
/// 事实背景（2026-12-11 实测）：库内最便宜的几台「出口网关」全是家用无线路由，其中一台
/// 官网写明 1×10/100 WAN + 3×10/100 LAN、最大上行 100Mbps、推荐带机 48 台；400 台 AP 的全光单
/// 经济档按「只要 2 口」纯比价就选中了它——所有 AP 的上行压在一个百兆口上，物理上带不动。
///
/// 判据不是「点位多不多」（那是阈值，属 D-117），而是**场景**：只有「家用场景 + 全光单」
/// 才允许家用路由出场（需求侧写 `context.scene = residential` 且 `optical: true`）。
pub fn filter_home_routers(cands: &mut Vec<Cand>, demand: &Demand) -> Vec<String> {
    let patterns = match std::fs::read_to_string(crate::paths::resolve_repo_relative(HOME_ROUTER_LIST)) {
        Ok(t) => parse_home_router_list(&t),
        // review 281 必修③：名单读不到就整套规则失效，必须说出来——否则换台机器 /
        // 文件被改名，「家用机带 400 台 AP」那个原 bug 会一声不吭地回来。
        Err(e) => {
            return vec![format!(
                "· [注意] 家用路由名单读不到（{HOME_ROUTER_LIST}：{e}）——「家用路由器不进非家用场景」这条本次**没生效**，出口候选里可能混进家用无线路由，请核对后重出"
            )];
        }
    };
    if patterns.is_empty() {
        return vec![format!("· [注意] 家用路由名单是空的（{HOME_ROUTER_LIST}）——这条规则本次没生效")];
    }
    filter_home_routers_with(cands, demand, &patterns)
}

fn filter_home_routers_with(
    cands: &mut Vec<Cand>,
    demand: &Demand,
    patterns: &[String],
) -> Vec<String> {
    if patterns.is_empty() {
        return Vec::new();
    }
    let home_ok = demand.optical_ok
        && demand
            .ctx
            .get("scene")
            .map(|s| s.eq_ignore_ascii_case("residential"))
            .unwrap_or(false);
    if home_ok {
        return Vec::new();
    }
    let is_home = |sku: &str| {
        let up = sku.split_whitespace().collect::<String>().to_uppercase();
        patterns.iter().any(|p| up.starts_with(p.as_str()))
    };
    let removed: Vec<String> = cands
        .iter()
        .filter(|c| {
            let gw = matches!(c.cls.as_deref(), Some("gateway") | Some("router"));
            gw && is_home(&c.sku)
        })
        .map(|c| c.sku.clone())
        .collect();
    cands.retain(|c| {
        let gw = matches!(c.cls.as_deref(), Some("gateway") | Some("router"));
        !(gw && is_home(&c.sku))
    });
    if removed.is_empty() {
        return Vec::new();
    }

    let mut notes = vec![format!(
        "· 按「家用路由器不进非家用场景 / 不进有线网络配单」的口径（D-575），本次已排除 {} 台家用无线路由——出口网关只在商用网关里选。出路有三条：①是住宅/住家的全光单，写 context.scene = residential 且 optical: true；②商铺 / 办公 / 园区这类非家用单，一律按商用网关出，家用机不承接；③人工指定商用型号后再出",
        removed.len()
    )];

    // review 281 必修②：客户点名的机型若正是被规则踢掉的家用路由，不能报「不在库里」——
    // 它在库，只是不承接这类单；报错方向错了，客户会去白建替代表。
    let mut named_home: Vec<&str> = Vec::new();
    for line in &demand.lines {
        for m in &line.models {
            if removed.iter().any(|r| r.eq_ignore_ascii_case(m)) {
                named_home.push(m.as_str());
            }
        }
    }
    if !named_home.is_empty() {
        named_home.sort_unstable();
        named_home.dedup();
        notes.push(format!(
            "· 你点名的 {} 是家用无线路由——它在库，不是缺货、也不是要建替代关系；按 D-575 不承接非家用 / 有线单。要么换成商用网关，要么这是住宅全光单（写 context.scene = residential 且 optical: true）",
            named_home.join("、")
        ));
    }
    notes
}

/// D-524：哪些机箱可以**不配独立主控**直接装配。
///
/// 判据是官网产品描述里的**槽位结构**，不是「有没有 engine_for 边」：
/// 没有独立管理槽、管理功能由业务板承担的机箱，就不该为它硬配一块主控，更不该
/// 因为「没有主控边」被判成配不出来（只写电口的框式需求曾因此被配成桌面机）。
///
/// 名单**不写在代码里**（R-03：代码里出现真实型号即 CI 不通过），放在本地数据文件，
/// 由人工按官网描述逐台判定后登记，第一列型号、第二列依据：
///   `.local/chassis-no-engine.tsv`
/// 文件不存在 = 一台都不放行（安全默认：宁可多配一块主控，也不静默少配）。
/// 描述没写清槽位结构的机箱**暂不登记**，等补到证据再加。
const NO_ENGINE_LIST: &str = ".local/chassis-no-engine.tsv";

/// 解析免主控名单正文（D-524 / round 183 P0）。
///
/// 名单本身放 `.local/`：里面是真实型号，按 R-03 不能进仓库与单测。
/// 型号按「去掉所有空白、统一大写」比对——原来精确串匹配，名单里多一个空格
/// 或写小写，这台机箱就被静默当成「不在名单」，不报错也不提示。
fn parse_whitelist(text: &str) -> std::collections::BTreeSet<String> {
    text.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split('\t').next())
        .map(|m| m.split_whitespace().collect::<String>().to_uppercase())
        .filter(|m| !m.is_empty() && m != "MODEL")
        .collect()
}

/// 名单 ∩「官网 card_slots 原值含主控引擎插槽」必须为空（round 183 P0 判据）。
///
/// 名单的原依据是报价单「产品描述」，而 D-010 / R-04 明定描述不作标准参数；
/// 一旦官网原值写着有主控槽，这台机箱就必须配主控，名单里出现即视为写错、剔除。
fn effective_whitelist(
    text: &str,
    with_engine_slot: &std::collections::BTreeSet<String>,
) -> std::collections::BTreeSet<String> {
    let slot_norm: std::collections::BTreeSet<String> = with_engine_slot
        .iter()
        .map(|m| m.split_whitespace().collect::<String>().to_uppercase())
        .collect();
    let mut out = std::collections::BTreeSet::new();
    for name in parse_whitelist(text) {
        if slot_norm.contains(&name) {
            eprintln!(
                "[拦] {name} 的官网参数写着「主控引擎插槽」，不属于免主控机型，名单里这条已忽略"
            );
            continue;
        }
        out.insert(name);
    }
    out
}


/// OLT 上那个「SFP/PON 光口」到底是哪一种身份（D-552）。
///
/// D-550 把「自适应=支持」当成「能接以太网设备」的唯一判据，round 194 审出这不够：
/// 有些卡是**纯以太网接入卡**（48 口千兆 SFP，插普通模块接交换机就是设计用途），
/// 官网「PON/以太光模块自适应」写的是「不支持」——它不需要自适应，因为它本来就是以太网口。
/// 把 false 一律当「不许接下挂」，会把最该接下挂的卡挡掉。所以分三种，不用新增槽位。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PonSfpRole {
    /// 复用口：插 PON 模块是分光口，插普通模块就是以太网口（官网写自适应=支持）
    Adaptive,
    /// 本来就是以太网口：有千兆 SFP 口、没有 PON 能力，天生能接下挂
    EthernetOnly,
    /// 不是可接以太网设备的 SFP 口
    None,
}

pub fn pon_sfp_role(c: &Cand) -> PonSfpRole {
    let has = |slot: &str| c.supply.get(slot).copied().unwrap_or(0.0);
    if has("pon_ethernet_adaptive") >= 1.0 {
        return PonSfpRole::Adaptive;
    }
    // D-553（round 195 审查 Q4）：这两道限定都是拿实测机型踩出来的，缺一条就会
    // 主动教客户干 D-550 明令禁止的事。
    // ① 光口全是万兆上联位：`fiber_ports == fiber_10g_ports` 且确实有上联口数
    //    （实测一台 24 电 + 2 万兆上联的机型：fiber=2、fiber_10g=2、分光口缺失，
    //    原来会被判成「本来就是以太网口，直接可接下挂」——那两个口正是上联位）。
    // ② 千兆光口数必须**多于**万兆口数，才算「另有千兆以太网光口」。
    //    48 口千兆 SFP、只有 2 个万兆的那类卡才留在这里；2 光口全是万兆的不算。
    let fiber = has("fiber_ports");
    let ten_g = has("fiber_10g_ports");
    let uplink = has("uplink_sfp_ports");
    // ③ 千兆光口与分光口同值 = 这批口全是 PON 口（盒式 OLT 的 4/4、8/8、12/12 都是这样），
    //    不能算「另有千兆以太网光口」。
    let pon = c.supply.get("pon_split_ports").copied();
    let all_pon = matches!(pon, Some(v) if v > 0.0 && v >= fiber - 1e-9);
    let all_uplink = fiber > 0.0 && (fiber - ten_g).abs() < 1e-9 && uplink > 0.0;
    if fiber > ten_g + 1e-9 && !all_uplink && !all_pon {
        PonSfpRole::EthernetOnly
    } else {
        PonSfpRole::None
    }
}

/// 这台机器的上联还富余几个口（D-552）。`None` = 官网没给出上联口数，**判不了**，
/// 不许当成 0（当成 0 会把能接下挂的说成不能），也不许当成无限。
pub fn uplink_spare(c: &Cand, reserved: f64) -> Option<f64> {
    let total = c.supply.get("uplink_sfp_ports").copied()?;
    if total <= 0.0 {
        return None;
    }
    Some((total - reserved).max(0.0))
}

/// 这台候选是不是「必须插业务卡才算整机」的机框（D-551）。
///
/// 判据两条同时成立：自己写了业务卡槽位（`card_slots ≥ 1`），且库里确实有板卡
/// 按 `fits_chassis` 边插它。只看第一条会误杀「槽位字段填了但其实是整机」的机型；
/// 只看边会漏掉「槽位数没采到」的机框。两条都靠数据，不看型号名。
///
/// 为什么要从普通候选池里剔出去：机框官网写的是**整机最大能力**（插满卡才有那么多口），
/// 拿它当成品比价等于报空壳。剔除后这一层如果没有盒式成品，会自然落到装配路径。
fn is_chassis_form(c: &Cand, edges: &[crate::assemble::Edge]) -> bool {
    let boards: Vec<&crate::assemble::Edge> = edges
        .iter()
        .filter(|e| e.relation == "fits_chassis" && e.child == c.sku)
        // D-553：种类必须是板卡。库里有 5 条方向写反的边（把一台 6 槽局端当成
        // 4 口卡的「板」），不看种类会把方向错的数据当真。老构造（种类为空）放行。
        .filter(|e| e.part_kind.is_empty() || e.part_kind == "board")
        .collect();
    // D-553（round 195 审查 Q1）：这条判据改成**只看板卡边数**，不再看 `card_slots`。
    // 两个实测构造说明为什么：
    // · 漏剔——删掉一台机框的 `card_slots`（官网没采到「模块插槽」），原来会立刻放行，
    //   200 点位单退回空壳机框中标（56,590）；
    // · 误杀——给盒式机补一个 `card_slots=1` 加一条板卡边，原来会把它当成机框剔掉，
    //   这层从 57,620 涨到 62,660（+8.7%）。
    // 库内 9 台机框的板卡边最少 2 条（2/3/4/5/7），所以「≥2 条板卡边」既挡得住漏剔、
    // 又不会把只加了 1 个扩展槽的盒式机误杀。`card_slots` 仍用于装配时的插槽校验，不参与剔除。
    // 已知缺口：若将来出现**单槽机框**（只有 1 张卡可选），这条会漏判，届时按 card_slots 兜底。
    boards.len() >= 2
}

/// 真机框：官网写了 ≥2 个业务接口板插槽（D-556）。
///
/// 与 `is_chassis_form`（看板卡边）互补：这台机器的口到底在不在卡上，
/// 官网的「模块插槽」比边数据更直接。防火墙那种「带扩展槽的整机」没有 `card_slots`，
/// 因此不会被误剔——这是 D-554 Q2 那个回归的守门条件。
fn is_rigid_chassis(c: &Cand) -> bool {
    c.supply.get("card_slots").copied().unwrap_or(0.0) >= 2.0
}

/// 读一份单列名单（第一列是型号），静默失败——用于只做提示的名单。
fn load_name_set(path: &str) -> std::collections::BTreeSet<String> {
    std::fs::read_to_string(crate::paths::resolve_repo_relative(path))
        .map(|t| parse_whitelist(&t))
        .unwrap_or_default()
}

/// 这台机器有没有「装配」这条路径（D-555，替代 D-554 的 class 白名单）。
///
/// 判两件事，缺一不可：
/// 1. **有板可插**：库里存在以它为 parent 的 `fits_chassis` 板卡边；
/// 2. **有主控方案**：有 `engine_for` 边，或在免主控名单里，或在「业务板兼任」名单里。
///
/// D-554 用的是 `class ∈ {chassis, switch, olt}`，那是白名单语义：将来把网桥、
/// 无线控制器接进装配，不改名单就再打一次「剔了却不入池」。按 SKU 判以后，
/// 加一台新型号只要把板卡边和主控关系补上，剔不剔自动就对。
/// 反例（防火墙）：有 2 条扩展卡边、但没有任何主控方案 → 不可装配 → 保留整机。
fn sku_has_assembly_path(
    c: &Cand,
    edges: &[crate::assemble::Edge],
    no_engine: &std::collections::BTreeSet<String>,
    shared: &std::collections::BTreeSet<String>,
) -> bool {
    let k = c.sku.split_whitespace().collect::<String>().to_uppercase();
    // 方向：`fits_chassis` 边存的是「板 → 机框」（parent=板卡、child=机框），
    // 与 `is_chassis_form` 同一口径（那里也是 `child == 自己`）。
    // 库里有 5 条方向写反的边（parent=机框、child=板），双向判会让 4 口卡也「有板可插」。
    let has_boards = edges.iter().any(|e| {
        e.child == c.sku && e.relation == "fits_chassis" && (e.part_kind.is_empty() || e.part_kind == "board")
    });
    let has_engine = edges.iter().any(|e| e.parent == c.sku && e.relation == "engine_for")
        || no_engine.contains(&k)
        || shared.contains(&k);
    has_boards && has_engine
}

/// 「主控槽由业务板兼任」名单（D-554）。与免主控名单是两件事：
/// · 免主控 = 官网根本没有主控槽，管理靠业务板；
/// · 业务板兼任 = 官网有主控槽，但槽里插任意业务板都能当主控（不用买独立主控 SKU）。
/// 后者必须**多插一块业务板**，插槽预算按「业务槽 + 主控槽」算。
/// 名单同样放 `.local/`（真实型号不进代码，R-03）：
///   `.local/chassis-shared-engine.tsv`
/// 交叉校验反过来做：名单里的机型官网参数**必须**写着「主控引擎插槽」，
/// 否则就是拿「免主控」当「兼任」，那等于少配一块板。
const SHARED_ENGINE_LIST: &str = ".local/chassis-shared-engine.tsv";

/// 「有官网模块插槽、但库里没有主控方案」的已知缺口（D-556）。
/// 这类机型两头都不能碰：当整机裸卖 = 空壳价（6 个业务槽全空），装配又缺主控件。
/// 列表只用于**把沉默变红**——CI 拿它区分「历史缺口」与「新引入的缺口」，
/// 引擎里它们一律不进普通池、不进装配池，并在输出里点名。
const KNOWN_GAP_LIST: &str = ".local/chassis-known-gap.tsv";

fn effective_shared(
    text: &str,
    with_engine_slot: &std::collections::BTreeSet<String>,
) -> std::collections::BTreeSet<String> {
    let slot_norm: std::collections::BTreeSet<String> = with_engine_slot
        .iter()
        .map(|m| m.split_whitespace().collect::<String>().to_uppercase())
        .collect();
    let mut out = std::collections::BTreeSet::new();
    for name in parse_whitelist(text) {
        if !slot_norm.contains(&name) {
            eprintln!(
                "[拦] {name} 的官网参数里没有「主控引擎插槽」，不属于「业务板兼任主控」，名单里这条已忽略"
            );
            continue;
        }
        out.insert(name);
    }
    out
}

/// 加载两份名单（D-555 从 `mark_no_engine_ok` 里抽出来，因为池过滤也要用）。
/// 返回 (免主控, 兼任主控, 兼任且确认可转发)。后两个是同一个名单的不同列。
fn engine_plan_sets(
    with_engine_slot: &std::collections::BTreeSet<String>,
) -> (
    std::collections::BTreeSet<String>,
    std::collections::BTreeSet<String>,
    std::collections::BTreeSet<String>,
) {
    let wl = match std::fs::read_to_string(crate::paths::resolve_repo_relative(NO_ENGINE_LIST)) {
        Ok(text) => effective_whitelist(&text, with_engine_slot),
        Err(_) => {
            // 名单不存在就是「一台都不放行」——但必须说出来，
            // 否则这批框式会悄悄涨回 5.3 万，输出里一个字都不提。
            eprintln!(
                "  提示：没读到免主控名单（{}），所有机箱都按「必须配主控」处理",
                NO_ENGINE_LIST
            );
            Default::default()
        }
    };
    let shared = match std::fs::read_to_string(crate::paths::resolve_repo_relative(SHARED_ENGINE_LIST)) {
        Ok(text) => effective_shared(&text, with_engine_slot),
        Err(_) => Default::default(),
    };
    // D-555：第三列写 yes 才认「兼主控之后端口照常转发」。默认不认——
    // 官网原文只证了「能当主控」，没证「当主控后还能带 ONU」。
    let carry = match std::fs::read_to_string(crate::paths::resolve_repo_relative(SHARED_ENGINE_LIST)) {
        Ok(text) => parse_shared_carry(&text),
        Err(_) => Default::default(),
    };
    (wl, shared, carry)
}

/// 兼任名单第三列 `carries_business_ports=yes` 的机型。
fn parse_shared_carry(text: &str) -> std::collections::BTreeSet<String> {
    text.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let mut it = l.split('\t');
            let name = it.next()?;
            let yes = it.any(|col| {
                let c = col.trim().to_lowercase().replace(' ', "");
                c == "carries_business_ports=yes" || c == "ports=yes"
            });
            if !yes {
                return None;
            }
            Some(name.split_whitespace().collect::<String>().to_uppercase())
        })
        .collect()
}

fn mark_no_engine_ok(
    pool: &mut [Cand],
    wl: &std::collections::BTreeSet<String>,
    shared: &std::collections::BTreeSet<String>,
    carry: &std::collections::BTreeSet<String>,
) {
    for c in pool.iter_mut() {
        let k = c.sku.split_whitespace().collect::<String>().to_uppercase();
        if wl.contains(&k) {
            c.supply.insert("no_engine_ok".to_string(), 1.0);
        }
        if shared.contains(&k) {
            c.supply.insert("engine_shared_slot".to_string(), 1.0);
            if !carry.contains(&k) {
                // 默认保守：兼任那块板只出控制
                c.supply.insert("engine_shared_no_ports".to_string(), 1.0);
            }
        }
    }
}

/// 库里案例总数（含被排除的）。只用于把「空转」说出来，不参与任何判定。
pub fn count_cases(db: &ictwb_db::Db) -> i64 {
    db.connection()
        .query_row("SELECT count(*) FROM case_lib", [], |r| r.get(0))
        .unwrap_or(0)
}

/// D-492：选型期给每台受电设备预留的 PoE 功率（W）。
/// 取吸顶 AP 的常见值；只用于"优先选预算够的机型"，最终判定仍按型号真值。
const POE_RESERVE_W: f64 = 25.5;

fn is_switch_line(l: &LineSpec) -> bool {
    matches!(l.class.as_deref(), Some("switch") | Some("chassis"))
}

/// D-521 / D-523：把候选按「PoE 预算够 + 端口够带下游」切成两组，达标组在前。
///
/// 这两条是**不可跨越的线**：口数贴合（D-520）只能在这两组内部排，不能跨线。
/// 抽成独立函数是为了能单测——round 181 指出这套分组一条用例都没有，
/// smoke 的「端口不够」场景在修之前和修之后都拦，抓不到回归。
/// D-526：容量 / 转发率不淘汰，但**降档要降到最接近的档位**。
///
/// 用户当场指出：案例 8 的核心层要 1.36Tbps，引擎给了 432Gbps 的接入级机型——
/// 那不是「降一档」，是一步跳到底。根因是 D-525 把容量放进 `expect` 之后，
/// 它只参与记账、完全不参与排序，经济档按成本挑，最便宜的那台就赢了。
///
/// 这里按「容量是否满足」切两组：满足的**全体**优先（组内仍按档位键挑最省的）；
/// 一台都不满足时，按缺口从小到大排，最接近的在前，而不是最便宜的在前。
/// 端口与形态仍在前面判：这个分区只作用在已经通过硬约束的候选里。
fn perf_split<'a>(ordered: Vec<&'a Scored>, line: &LineSpec) -> Vec<Vec<&'a Scored>> {
    let mut meets: Vec<&Scored> = Vec::new();
    let mut falls: Vec<&Scored> = Vec::new();
    for s in ordered {
        let mut ok = true;
        for e in &line.expect {
            if e.slot != "switch_capacity_gbps" && e.slot != "forwarding_mpps" {
                continue;
            }
            match s.cand.supply.get(&e.slot) {
                Some(have) if *have + 1e-9 >= e.demand => {}
                Some(_) => {
                    ok = false;
                    break;
                }
                // 库内没这项数据：不能当成「满足」，也不能当成「差多少」——排在不满足组末尾
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            meets.push(s);
        } else {
            falls.push(s);
        }
    }
    // 都不满足时，缺口小的在前（headroom 是 expect 的最小比值，越小越差）
    falls.sort_by(|a, b| {
        let ha = a.headroom.unwrap_or(0.0);
        let hb = b.headroom.unwrap_or(0.0);
        hb.partial_cmp(&ha).unwrap_or(std::cmp::Ordering::Equal)
    });
    // D-527（用户 2026-12-09 拍板「贵到 1.5 倍以上就让位」）：
    // 接入层需求里的「交换容量 396Gbps / 包转发率 110Mpps」绝大多数是抄模板抄来的，
    // 为了满足这个数换贵一档的机型不划算——案例 11 会因此从 52.3 万涨到 74.6 万。
    // 所以**接入层**额外加一道价格容忍：达标组最便宜的机型若比不达标组最接近的那台
    // 还贵 1.5 倍以上，就让位给后者（容量差多少照旧写偏离）。
    // 核心 / 汇聚层不适用：用户明确要求「核心就算降档也要降到最接近的档位」，
    // 案例 8 的 6100 比 432Gbps 那台贵 2.8 倍，这里若也让位就退回接入级机型了。
    // round 184 P2-2：原来只看 label 有没有「接入」两个字，标签不规范（比如整句需求原文
    // 当 label、或者写成「接入层-监控」之外的叫法）时规则会**静默失效**，谁也发现不了。
    // 现在双判据：label 说不含核心/汇聚，且这层本身就是交换机（class=switch）；
    // 判不出来就不启用让位——宁可保守按满足优先，也不在不确定的层上擅自降配。
    // D-569（round 210 审查）：让位判据也走统一的层位函数，跟 ONU 闸、孤立汇聚同口径。
    let is_switch = line.class.as_deref() == Some("switch");
    let is_access = is_switch
        && matches!(
            effective_layer(&line.label, line.layer.as_deref()),
            Some("access")
        );
    if is_access && !meets.is_empty() && !falls.is_empty() {
        // 成本价是唯一计价口径（用户 2026-12-09 当场重申「严厉禁止以售价核算」）。
        // 成本缺失（<=0）才回落到报价，且回落本身不该发生——缺成本的行由 D-522 的数据体检覆盖。
        let unit = |s: &Scored| if s.cand.cost > 0.0 { s.cand.cost } else { s.cand.price };
        let cheapest = |v: &[&Scored]| v.iter().map(|s| unit(s)).fold(f64::INFINITY, f64::min);
        let pm = cheapest(&meets);
        // round 184 P1-1：比较基准必须是**缺口最接近的那台**，不是不达标组里最便宜的。
        // falls 在上面已经按 headroom 从近到远排好（第一台就是最近的），直接取它；
        // 取最便宜那台等于让「便宜但差 90 倍」的机型代表整组，会触发错误让位。
        let pn = falls.first().map(|s| unit(s)).unwrap_or(f64::INFINITY);
        if pn > 0.0 && pm > 1.5 * pn {
            return vec![falls, meets];
        }
    }
    vec![meets, falls]
}

fn budget_port_split<'a>(
    ordered: &[&'a Scored],
    line: &LineSpec,
    downstream_units: u32,
    downstream_poe_w: f64,
) -> Vec<Vec<&'a Scored>> {
    if !is_switch_line(line) || downstream_units == 0 || line.qty == 0 {
        return vec![ordered.to_vec()];
    }
    // round 335（用户 2026-12-12 拍板「优先用型号真实受电功率」）：
    // 原来是 `台数 × 25.5 W` 的假设值。实测库里 AP 整机功耗 6 W，按 25.5 摊等于把需求放大四倍：
    // 60 台 AP 分 8 台接入，预留口径要 191 W/台 → 180 W 那台（718 元）出局、换 836 元那台，多花 944 元。
    // 现在按**最可能选中的那台受电设备**的真实功率（`pd_watts`）摊，取不到才退回 25.5 W。
    let per_unit_need = downstream_poe_w / f64::from(line.qty);
    let budget_ok = |s: &Scored| {
        s.cand
            .supply
            .get("poe_budget_w")
            .map(|w| *w + 1e-9 >= per_unit_need)
            .unwrap_or(false)
    };
    // 端口够不够带下游：每台留 1 个上联口，剩下的才能接终端。
    // 8 口机 × 4 台只腾得出 28 个口，挂不上 30 个 AP——把 16 口机（2.25 倍）
    // 按 D-520 降走，方案就从「能交付」变成「差 2 口」（p6b 实测）。
    let ports_ok = |s: &Scored| {
        let cu = s.cand.supply.get("copper_ports").copied().unwrap_or(0.0);
        (cu - 1.0).max(0.0) * f64::from(line.qty) + 1e-9 >= f64::from(downstream_units)
    };
    // round 328（自查造单 `t328b_ap40`，P2）：端口是**硬的**（插不下就是插不下），
    // PoE 预留是**软的**（每台 25.5 W 的假设值）。原来两者合成一个 partition，
    // 一旦「预算够」一台都没有，整张表原样返回、端口约束被一起丢掉：
    // 40 台 AP 直挂 4 台汇聚时，库里 24 口 PoE 机（240W）明明插得下，却因为
    // 4 台要各摊 255W 的预留没人满足，回退到最便宜的 6 口机 → 端口账判不可交付。
    // 现在分两级：端口够的先保，再在端口够的里面挑预算够的；都不满足才垫到最后。
    let (both, ports_short): (Vec<&Scored>, Vec<&Scored>) =
        ordered.iter().partition(|s| ports_ok(s));
    let (fits, budget_short): (Vec<&Scored>, Vec<&Scored>) =
        both.iter().partition(|s| budget_ok(s));
    let mut groups: Vec<Vec<&Scored>> = Vec::new();
    if !fits.is_empty() {
        groups.push(fits);
    }
    if !budget_short.is_empty() {
        groups.push(budget_short);
    }
    if !ports_short.is_empty() {
        // round 328：谁都插不下时，排**口最多**的那台在前面，不排最便宜的。
        // 200 台 AP 直挂 4 台汇聚：库里最宽 48 口 → (48−1)×4 = 188 口，差 13 个；
        // 原来按价格排会选出 6 口机，提示写成「可用 20 口、要 201 台、差 181」，
        // 客户以为整单要推翻重来，实际只差 13 口（加一台或换 48 口机）。
        let mut wide = ports_short;
        wide.sort_by(|a, b| {
            let ca = a.cand.supply.get("copper_ports").copied().unwrap_or(0.0);
            let cb = b.cand.supply.get("copper_ports").copied().unwrap_or(0.0);
            cb.partial_cmp(&ca).unwrap_or(std::cmp::Ordering::Equal)
        });
        groups.push(wide);
    }
    // round 328：只剩一组时（比如谁都插不下）**返回这一组**，不退回原顺序——
    // 退回原顺序等于把「口最多优先」也一起丢掉，200 台 AP 的单又会选 6 口机。
    if groups.is_empty() {
        return vec![ordered.to_vec()];
    }
    groups
}

/// 某层「0 台可选」时到底该说哪句。
///
/// **为什么抽成函数**：这两句话最早写死在 `plan_network.rs` 的输出循环里，于是
/// round 297 修句子的时候没有任何回归能锁住它——189 个探针里只有 1 个能碰到这条分支，
/// 而且碰巧是靠「分光器」那单的形状撞上的。审查要求补探针，但探针形状一变这条分支就
/// 又没人管，所以把判断与措辞抽成纯函数，用单测直接锁。
///
/// **口径（review 297 必修①②）**：
/// - `lib_count` 必须是**全库同品类成品台数**，不能用 `Triage::blocked`（那个数含「品类不符」，
///   把一个不可能约束套在交换机层，`blocked` 里几百台全是网关，写成「几百台同品类全被淘汰」）；
/// - 也不能用过滤后的候选池（家用路由闸会把整类网关删掉，于是「库里全是家用路由」的单
///   会打出「库里没有 gateway 品类的成品」）。
pub fn empty_layer_sentence(class: Option<&str>, lib_count: usize) -> String {
    // review 299 P3①：`None` 原来兜底成「这个」，拼出来是「库里 5 台 **这个** 成品」
    // ——像手抖，不像系统在说话。没指定品类时说「该品类」。
    // review 298 P3：品类名一律走 `cls_label`，不许把 `fe_switch` 这种英文原词甩给客户。
    let name = class.map(cls_label).unwrap_or("该品类");
    if lib_count > 0 {
        format!(
            "这一层 0 台可选：库里 {lib_count} 台{name}成品，这一档一台都没选上（端口 / 容量 / 形态 / 场景准入 / 点名锁定没过），**不是品类没货**——要不要放宽需求，见这一档下面的说明"
        )
    } else if class.is_none() {
        // 没指定品类时不能用「{name} 品类」的模板，会拼成「没有 该品类 品类的成品」。
        "库里**没有该品类的成品**——不是参数差一点，是这个品类没货（配件/授权不能单独当成品，R-06）".to_string()
    } else {
        format!(
            "库里**没有{name}品类的成品**——不是参数差一点，是这个品类没货（配件/授权不能单独当成品，R-06）"
        )
    }
}

/// 品类表与库不一致时的提醒句（review 303 P3①：只有百兆那条路会提，`[0 台可选]` 那条丢了）。
///
/// 为什么抽出来：这句话在 bin 里出现两次（百兆说明、零台可选），第一版只有百兆那条有，
/// 而两条路的台数都「按库算」——表里多出几台「在库里不是成品」的机型时，客户会看到
/// 「库里 N 台」跟品类表对不上，却不被告知该重跑生成脚本。抽成纯函数，一句一个单测锁住。
pub fn drift_notice(class: &str, drift: usize) -> Option<String> {
    if drift == 0 {
        return None;
    }
    Some(format!(
        "[注意] 品类表与库不一致：表里有 {drift} 台{}在库里不是成品（或已下架），台数按库算；该重跑品类生成脚本",
        cls_label(class)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_slot_human_label_never_leaks_internal_id() {
        assert_eq!(slot_human("cap_p3740"), "VLAN");
        assert_eq!(slot_human("cap_p3754"), "PPPoE");
        assert!(!slot_human("cap_p3740").contains("cap_p"));
    }

    /// round 559（D-715）：两个交换机层时，补「必须带 PoE」的必须是**最靠近终端**的那层。
    ///
    /// 反例是案例5 原样：`交换机` 3 台（特征 `24口(非POE)`）+ `24口POE交换机` 2 台 + 13 台 AP。
    /// 旧判据按「台数最多的接入层」挑，把 PoE 硬约束压到 3 台非 PoE 接入机上——三台各多花 329 元、
    /// 真正要供电的 2 台 POE 交换机却什么约束都没有（只是碰巧选到的型号带 PoE，换一台便宜的就没电了）。
    #[test]
    fn poe_goes_to_the_switch_layer_closest_to_the_terminals() {
        let sw = |label: &str, qty: u32| LineSpec {
            label: label.into(),
            class: Some("switch".into()),
            qty,
            hard: vec![Requirement {
                slot: "copper_ports".into(),
                kind: Kind::AtLeast(24.0),
            }],
            expect: vec![],
            models: vec![],
            need_poe_budget: false,
            layer: None,
            auto_added: false,
        };
        let ap = LineSpec {
            label: "无线网络(AP)".into(),
            class: Some("ap".into()),
            qty: 13,
            hard: vec![],
            expect: vec![],
            models: vec![],
            need_poe_budget: false,
            layer: None,
            auto_added: false,
        };
        let mut d = Demand {
            title: "t559".into(),
            lines: vec![sw("交换机", 3), sw("24口POE交换机", 2), ap],
            rules: vec![],
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: false,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
        };
        let note = ensure_poe_need(&mut d).expect("补了就要说清补在哪一层");
        let has_poe = |i: usize| d.lines[i].hard.iter().any(|r| r.slot == "poe");
        assert!(!has_poe(0), "3 台非 PoE 接入层不许被压 PoE：{}", d.lines[0].label);
        assert!(has_poe(1), "真正接 AP 的那层必须带 PoE");
        assert!(note.contains("24口POE交换机"), "提示要点名是哪一层补的：{note}");
        assert!(!note.contains("「交换机」"), "提示不许把非 PoE 层说成已按 PoE 筛：{note}");
    }

    /// round 559：点名了型号的层照样豁免（round 337 的规矩）——点名非 PoE 机型不许把整单判死。
    #[test]
    fn a_pinned_layer_is_not_forced_to_poe() {
        let mut d = Demand {
            title: "t559".into(),
            lines: vec![
                LineSpec {
                    label: "接入交换机".into(),
                    class: Some("switch".into()),
                    qty: 2,
                    hard: vec![Requirement {
                        slot: "copper_ports".into(),
                        kind: Kind::AtLeast(24.0),
                    }],
                    expect: vec![],
                    models: vec!["ACME-SW 24".into()],
                    need_poe_budget: false,
                    layer: Some("access".into()),
                    auto_added: false,
                },
                LineSpec {
                    label: "无线覆盖".into(),
                    class: Some("ap".into()),
                    qty: 40,
                    hard: vec![],
                    expect: vec![],
                    models: vec![],
                    need_poe_budget: false,
                    layer: None,
                    auto_added: false,
                },
            ],
            rules: vec![],
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: false,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
        };
        let note = ensure_poe_need(&mut d).expect("点名了就不补，但必须说出来");
        assert!(d.lines[0].hard.iter().all(|r| r.slot != "poe"), "点名层不许被压 PoE");
        assert!(note.contains("点名"), "要说清是因为点名才没补：{note}");
    }

    /// round 459（review 457 P2-457-1）：**品类一台都没登记过的槽位，不作为硬约束**。
    /// 反例就是这句：`机房 4 个光口，2 台路由器` —— gateway 23 个型号里 `fiber_ports` 0 条，
    /// 压成硬约束后在任何库状态下都必然配不出来（补参也补不出来，那是品类字段缺失）。
    #[test]
    fn 品类没有该参数的槽位不压成硬约束() {
        let cls = |c: Option<&str>, qty: u32, slot: &str| LineSpec {
            label: "机房 4 个光口，2 台路由器".into(),
            class: c.map(str::to_string),
            qty,
            hard: vec![Requirement {
                slot: slot.into(),
                kind: Kind::AtLeast(4.0),
            }],
            expect: vec![],
            models: vec![],
            need_poe_budget: false,
            layer: None,
            auto_added: false,
        };
        let mk = || Demand {
            title: "t".into(),
            lines: vec![cls(Some("gateway"), 2, "fiber_ports")],
            rules: vec![],
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: false,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
        };
        let mut d = mk();
        let fact = |slot: &str| Fact {
            slot: slot.into(),
            value: Some(8.0),
            tier: None,
            grade: ictwb_evidence::Grade::E1,
            manual_entry: false,
            verified: true,
        };
        // 库里 gateway 只有 copper_ports：光口这条不存在 → 不压硬约束 + 明说「未登记」
        let gw = Cand {
            sku: "GW-1".into(),
            series: None,
            cls: Some("gateway".into()),
            price: 100.0,
            cost: 50.0,
            grade: ictwb_schema::Grade::E1,
            supply: Supply::new(),
            facts: vec![fact("copper_ports")],
            assembly: None,
            over: vec![],
            no_engine: false,
            gateway_model: None,
            gateway_lock: None,
        };
        let notes = relax_slots_no_class_has(&mut d, std::slice::from_ref(&gw));
        assert!(d.lines[0].hard.is_empty(), "光口不该留在硬约束里");
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains("都没有登记光口"), "{notes:?}");

        // 只要有一台登记过这条参数 → 保持原样（缺值是另一回事，进人工，不是品类缺参数）
        let mut with = gw.clone();
        with.facts.push(fact("fiber_ports"));
        let mut d2 = mk();
        let notes = relax_slots_no_class_has(&mut d2, &[gw, with]);
        assert_eq!(d2.lines[0].hard.len(), 1, "有一台登记过就不能降");
        assert!(notes.is_empty(), "{notes:?}");

        // 没点名品类的层不替他决定
        let mut d3 = mk();
        d3.lines[0].class = None;
        relax_slots_no_class_has(&mut d3, &[]);
        assert_eq!(d3.lines[0].hard.len(), 1, "class=None 不动");
    }

    /// round 461（review 459 P2-459-2）、round 462 改成端到端。
    ///
    /// 459 的用例直接调 `relax_slots_no_class_has`（测函数）；461 改成扫 `plan.rs` 源码字面量，
    /// **review 461 当场构造出假绿**：把真实调用那三行换成一行注释、注释里原样写上那段字面量，
    /// 用例照样 ok，而同一棵树上 `机房 4 个光口，2 台路由器` 已经从有金额退回无金额。
    /// 结论：护栏必须判**行为**。这里直接拿「gateway 一台都没登记光口」的需求跑主入口——
    /// 摘掉那三行调用，这句必然配不出来 / 不出声，这条就红。
    #[test]
    fn 放宽逻辑必须接在配单主入口上() {
        let gw = Cand {
            sku: "GW-ONLY-COPPER".into(),
            series: None,
            cls: Some("gateway".into()),
            price: 100.0,
            cost: 50.0,
            grade: ictwb_schema::Grade::E1,
            supply: Supply::new(),
            facts: vec![Fact {
                slot: "copper_ports".into(),
                value: Some(8.0),
                tier: None,
                grade: ictwb_evidence::Grade::E1,
                manual_entry: false,
                verified: true,
            }],
            assembly: None,
            over: vec![],
            no_engine: false,
            gateway_model: None,
            gateway_lock: None,
        };
        let demand = Demand {
            title: "机房 4 个光口，2 台路由器".into(),
            lines: vec![LineSpec {
                label: "机房 4 个光口，2 台路由器".into(),
                class: Some("gateway".into()),
                qty: 2,
                hard: vec![Requirement {
                    slot: "fiber_ports".into(),
                    kind: Kind::AtLeast(4.0),
                }],
                expect: vec![],
                models: vec![],
                need_poe_budget: false,
                layer: None,
                auto_added: false,
            }],
            rules: vec![],
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: false,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
        };
        let rig = Rig {
            parts: Default::default(),
            edges: Vec::new(),
            with_engine_slot: Default::default(),
        };
        let cfg = ictwb_scoring::Config::default();
        let known = ictwb_match::rule_text::Known { slots: &[], models: &[] };
        let (_, sets, notices) =
            plan_all_tiers_full(&demand, &[gw], &cfg, &known, None, &[], &rig);
        assert!(
            !sets.is_empty() && sets.iter().all(|s| !s.rows.is_empty()),
            "放宽逻辑没接在配单主入口上——这句会退回「配不出来」：{notices:?}"
        );
        assert!(
            notices.iter().any(|n| n.contains("都没有登记光口")),
            "放宽接通了就必须明说「这品类没登记光口」，不许静默降级：{notices:?}"
        );
    }

    /// review 298 P3：客户看到的品类名不许是英文原词。这里把库里真在用的品类逐个钉住。
    #[test]
    fn 品类都有中文名_不把英文原词露给客户() {
        for (cls, cn) in [
            ("switch", "交换机"),
            ("fe_switch", "百兆交换机"),
            ("ap", "无线 AP"),
            ("gateway", "网关"),
            ("ac", "无线控制器"),
            ("media_converter", "光纤收发器"),
            ("security", "安全设备"),
        ] {
            assert_eq!(cls_label(cls), cn, "{cls} 的中文名不对");
            assert!(
                !cls_label(cls).contains('_'),
                "{cls} 的中文名还是英文原词：{}",
                cls_label(cls)
            );
        }
    }

    /// 需求原文里的「百兆」和「千兆」不能混判：`10/100/1000` 是千兆。
    #[test]
    fn 需求百兆识别_不吃千兆写法() {
        assert!(demand_mentions_fe("24口百兆交换机2台"));
        assert!(demand_mentions_fe("24 口 10/100M 接入"));
        assert!(demand_mentions_fe("接入层用 10-100M 的"));
        assert!(!demand_mentions_fe("24口千兆交换机2台"));
        assert!(!demand_mentions_fe("24口 10/100/1000 接入"));
        assert!(!demand_mentions_fe("上联 1000M，24 口电口"));
        assert!(!demand_mentions_fe("24 口电口 + 4 个万兆光"));
    }

    /// 必修①：库里没百兆机就不说这句（说了是噪声）；有就必须说，且要点出台数。
    #[test]
    fn 百兆机排除说明_有台数才说且不露英文原词() {
        assert!(fe_excluded_notice(0, false).is_none());
        let a = fe_excluded_notice(12, false).expect("库里有百兆机就要说");
        assert!(a.contains("12 台"), "要点出台数：{a}");
        assert!(a.contains("百兆"), "要出现「百兆」二字：{a}");
        assert!(!a.contains("fe_switch"), "不许露英文原词：{a}");
        let b = fe_excluded_notice(12, true).expect("需求写百兆更要说");
        // 点名了百兆机的单不能说「本次不选百兆机」——那时百兆池是参与的，两句会打架
        assert!(fe_selected_notice(0, true).is_none());
        let c = fe_selected_notice(12, true).expect("点名百兆就有话");
        assert!(!c.contains("本次不选"), "点名了百兆还说「不选百兆」自相矛盾：{c}");
        assert!(c.contains("百兆池"), "{c}");
        // review 302 P3③：只有一层百兆时不许说「其余层按千兆出」——没有其余层
        let one = fe_selected_notice(12, false).expect("单层也有话");
        assert!(!one.contains("其余层"), "单层说「其余层」是空话：{one}");
        assert!(one.contains("百兆池"), "{one}");
        assert!(b.contains("千兆"), "要说明本单按千兆出：{b}");
        assert!(b.contains("百兆"), "要接住客户说的百兆：{b}");
    }

    /// round 421（P2-413-1）：登记在 `param_stale` 的旧口径值不许进能力面。
    /// 判据不是「导入报了几行」，是**同一颗库里加一条登记前后，引擎看到的供给变了**。
    #[test]
    fn 旧口径登记之后_引擎不再拿它当能力() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let reg = ictwb_registry::Registry::load(root.join("core/registry/slot-registry.yaml"))
            .expect("槽位表");
        let db = ictwb_db::Db::open_in_memory(&reg.to_schema()).expect("开内存库");
        let conn = db.connection();
        conn.execute(
            "INSERT INTO quote_file (quote_file_id, brand, file_sha256, column_map_json) \
             VALUES ('qf1','XX','x','{}')",
            [],
        )
        .expect("quote_file");
        conn.execute(
            "INSERT INTO sku (sku_id, brand, role, price, cost, quote_file_id) \
             VALUES ('XX-A','XX','subassembly',100.0,20.0,'qf1')",
            [],
        )
        .expect("sku");
        conn.execute(
            "INSERT INTO sku_param (sku_model, slot_id, normalization_target_version, \
                 param_value_raw, norm_value, source_url, fetched_at, source_type, \
                 verified, manual_entry, evidence_grade) \
             VALUES ('XX-A','fiber_10g_ports',1,'4','4','u','2026-12-13','official_field',1,0,'E1')",
            [],
        )
        .expect("sku_param");
        let classes = BTreeMap::new();
        let rig = Rig::load(&db, &classes);
        assert_eq!(
            rig.parts.get("XX-A").and_then(|c| c.supply.get("fiber_10g_ports")).copied(),
            Some(4.0),
            "没登记时应当看得见"
        );
        conn.execute(
            "INSERT INTO param_stale (sku_model, slot_id, detected_at, reason) \
             VALUES ('XX-A','fiber_10g_ports','2026-12-13','旧口径遗留')",
            [],
        )
        .expect("param_stale");
        let rig = Rig::load(&db, &classes);
        assert_eq!(
            rig.parts.get("XX-A").and_then(|c| c.supply.get("fiber_10g_ports")).copied(),
            None,
            "登记之后同一个值不能再当能力（只报不滤等于没修）"
        );
        let still: i64 = conn
            .query_row("SELECT count(*) FROM sku_param WHERE sku_model='XX-A'", [], |r| r.get(0)) // param-reads: raw 统计
            .expect("行数");
        assert_eq!(still, 1, "登记不是删行：原值与来源要留档");
        let live: i64 = conn
            .query_row("SELECT count(*) FROM sku_param_live WHERE sku_model='XX-A'", [], |r| {
                r.get(0)
            })
            .expect("视图");
        assert_eq!(live, 0, "视图是读能力那一道口：登记过的行不许从它露出来");

        // 反向：有了新值就得撤登记，否则一条过期登记会把真值也挡在门外
        conn.execute(
            "DELETE FROM param_stale WHERE sku_model = 'XX-A' AND slot_id = 'fiber_10g_ports'",
            [],
        )
        .expect("撤登记");
        let rig = Rig::load(&db, &classes);
        assert_eq!(
            rig.parts.get("XX-A").and_then(|c| c.supply.get("fiber_10g_ports")).copied(),
            Some(4.0),
            "撤掉登记后应当恢复可见"
        );
    }

    fn cand(sku: &str, price: f64, cu: f64, poe: f64) -> Cand {
        let mut supply = Supply::new();
        supply.insert("copper_ports".into(), cu);
        supply.insert("poe".into(), poe);
        Cand {
            sku: sku.into(),
            
            series: None,
cls: Some("switch".into()),
            price,
            cost: price * 0.2,
            grade: ictwb_schema::Grade::E1,
            supply,
            facts: vec![],
            assembly: None,
            over: Vec::new(),
            no_engine: false, gateway_model: None, gateway_lock: None,
        }
    }

    fn line8() -> LineSpec {
        LineSpec {
           auto_added: false,
            label: "8口POE".into(),
            class: Some("switch".into()),
            qty: 1,
            hard: vec![
                Requirement { slot: "copper_ports".into(), kind: Kind::AtLeast(8.0) },
                Requirement { slot: "poe".into(), kind: Kind::AtLeast(8.0) },
            ],
            expect: vec![],
            models: vec![],
            need_poe_budget: false,
            layer: None,
        }
    }

    fn f(slot: &str, v: Option<f64>) -> ictwb_match::Fact {
        ictwb_match::Fact {
            slot: slot.into(),
            value: v,
            tier: None,
            grade: ictwb_evidence::Grade::E1,
            manual_entry: false,
            verified: true,
        }
    }

    fn fiber_line(gig: f64, ten: f64) -> LineSpec {
        LineSpec {
           auto_added: false,
            label: "核心".into(),
            class: Some("switch".into()),
            qty: 1,
            hard: vec![
                Requirement { slot: "fiber_ports".into(), kind: Kind::AtLeast(gig) },
                Requirement { slot: "fiber_10g_ports".into(), kind: Kind::AtLeast(ten) },
            ],
            expect: vec![],
            models: vec![],
            need_poe_budget: false,
            layer: None,
        }
    }

    fn fiber_cand(sku: &str, gig: f64, ten: f64, f40: f64) -> Cand {
        let mut c = cand(sku, 100.0, 0.0, 0.0);
        c.facts = vec![
            f("fiber_ports", Some(gig)),
            f("fiber_10g_ports", Some(ten)),
            f("fiber_40g_ports", Some(f40)),
        ];
        c
    }

    fn cap_cand(sku: &str, cost: f64, cap: f64, head: f64) -> Scored {
        let mut supply = Supply::new();
        supply.insert("switch_capacity_gbps".into(), cap);
        Scored {
            cand: Cand { sku: sku.into(), series: None, cls: Some("switch".into()), price: cost, cost,
                grade: ictwb_schema::Grade::E1, supply, facts: vec![], assembly: None,
                over: Vec::new(), no_engine: false, gateway_model: None, gateway_lock: None },
            score: 100.0, headroom: Some(head),
        }
    }

    fn cap_line() -> LineSpec {
        LineSpec { auto_added: false, label: "12口接入交换机".into(), class: Some("switch".into()), qty: 1,
            hard: vec![], expect: vec![ictwb_scoring::Expectation::new("switch_capacity_gbps", 100.0)],
            models: vec![], need_poe_budget: false, layer: None }
    }

    /// round 184 P1-1（审查）：「贵到 1.5 倍就让位」的比较基准必须是**缺口最接近的那台**。
    /// 反例构造：不达标组里有一台便宜但差 90 倍的机器（1,000 元），另一台只差 1.2 倍（9,000 元）；
    /// 达标机 3,000 元。按「最便宜那台」比，3,000 > 1.5×1,000 会让位，把差 90 倍的机器配进方案；
    /// 按「最接近那台」比，3,000 < 1.5×9,000，不让位——这才是对的。
    #[test]
    fn yield_compares_against_nearest_shortfall_not_cheapest() {
        let m = cap_cand("MEETS", 3000.0, 120.0, 1.2);
        let near = cap_cand("NEAR", 9000.0, 83.0, 0.83);
        let far = cap_cand("FAR", 1000.0, 1.1, 0.011);
        let v = vec![m, near, far];
        let groups = perf_split(v.iter().collect(), &cap_line());
        assert_eq!(groups[0][0].cand.sku, "MEETS", "基准取最近缺口，不该让位给差 90 倍的便宜机");
    }

    /// 正例：达标机比最近缺口机贵 2 倍以上，确实该让位——否则这条规则等于没写。
    #[test]
    fn yield_still_fires_when_meets_is_far_pricier_than_nearest() {
        let m = cap_cand("MEETS", 20000.0, 120.0, 1.2);
        let near = cap_cand("NEAR", 9000.0, 83.0, 0.83);
        let v = vec![m, near];
        let groups = perf_split(v.iter().collect(), &cap_line());
        assert_eq!(groups[0][0].cand.sku, "NEAR", "贵 2.2 倍就该让位");
    }

    /// D-529（用户 2026-12-09 拍板）：经济档不能是「成本最省但客户最贵」的一档。
    /// 实例就是案例11 的 3120（成本 1,598 / 报价 8,000）vs 3100（成本 1,672 / 报价 6,688）：
    /// 成本只差 4.4%，落在 5% 容差内，所以选报价低的 3100。
    #[test]
    fn economy_prefers_lower_cost_inside_tolerance() {
        let cheap_cost_pricy = Scored {
            cand: Cand { sku: "A".into(), series: None, cls: Some("switch".into()), price: 8000.0, cost: 1598.0,
                grade: ictwb_schema::Grade::E1, supply: Supply::new(), facts: vec![],
                assembly: None, over: Vec::new(), no_engine: false, gateway_model: None, gateway_lock: None },
            score: 100.0, headroom: None,
        };
        let dearer_cost_cheaper_price = Scored {
            cand: Cand { sku: "B".into(), series: None, cls: Some("switch".into()), price: 6688.0, cost: 1672.0,
                grade: ictwb_schema::Grade::E1, supply: Supply::new(), facts: vec![],
                assembly: None, over: Vec::new(), no_engine: false, gateway_model: None, gateway_lock: None },
            score: 100.0, headroom: None,
        };
        let v = vec![cheap_cost_pricy, dearer_cost_cheaper_price];
        // D-534：容差内也是成本说话。A 报价 8000 但成本 1598，B 报价便宜但成本贵 74 元，
        // 选 A——报价高不再是理由，红线「售价不得参与选型比价」原样成立。
        assert_eq!(pick_top(Tier::Economy, &v).map(|s| s.cand.sku.as_str()), Some("A"),
            "容差内要挑成本低的，报价不参与");
    }

    /// round 185 P3：容差是**含等号**的（`成本 ≤ 最低成本 ×（1+容差）`），
    /// 恰好在边界上要算「在内」，差一点点才排到外面。这两个用例把边界钉住。
    #[test]
    fn economy_tolerance_boundary_is_inclusive() {
        // D-534：容差**含等号**，且过滤与排序共用 `within_cost_cap`，所以这个断言就是判定本身。
        assert!(within_cost_cap(1050.0, 1000.0, 0.05), "恰好 +5.000% 在内");
        assert!(!within_cost_cap(1050.1, 1000.0, 0.05), "+5.01% 在外");
        // 链路：带内挑成本最低，不挑报价最低（报价彻底退出比较）
        let mk = |sku: &str, price: f64, cost: f64| Scored {
            cand: Cand {
                sku: sku.into(),
                
                series: None,
cls: Some("switch".into()),
                price,
                cost,
                grade: ictwb_schema::Grade::E1,
                supply: Supply::new(),
                facts: vec![],
                assembly: None,
                over: Vec::new(),
                no_engine: false, gateway_model: None, gateway_lock: None,
            },
            score: 100.0,
            headroom: None,
        };
        let v = vec![mk("COST_LOW", 9000.0, 1000.0), mk("AT_CAP", 6000.0, 1050.0)];
        assert_eq!(
            pick_top_with(Tier::Economy, &v, 0.05).map(|s| s.cand.sku.as_str()),
            Some("COST_LOW"),
            "两个都在带内时按成本挑，报价低的那个不许因为报价而胜出"
        );
    }

    /// D-540（用户 2026-12-09 拍板「恢复容差本意」）：容差带内按**综合分**挑，不再死按成本。
    /// 场景就是这一条的来历：一台便宜 40 元但端口差一档，一台贵 40 元（+4%，在 5% 带内）却完全贴合。
    /// 带内挑贴合的那台；出了带子（反证那条）仍只认便宜。
    #[test]
    fn economy_tolerance_prefers_better_fit_within_band() {
        let mk = |sku: &str, cost: f64, score: f64| Scored {
            cand: Cand { sku: sku.into(), series: None, cls: Some("switch".into()), price: 9000.0, cost,
                grade: ictwb_schema::Grade::E1, supply: Supply::new(), facts: vec![],
                assembly: None, over: Vec::new(), no_engine: false, gateway_model: None, gateway_lock: None },
            score, headroom: None,
        };
        let v = vec![mk("CHEAP", 1000.0, 90.0), mk("FIT", 1040.0, 100.0)];
        assert_eq!(pick_top_with(Tier::Economy, &v, 0.05).map(|s| s.cand.sku.as_str()), Some("FIT"),
            "带内要挑更贴合的：贵 4% 换来完全贴合，正是 5% 容差存在的理由");
        // 带子收窄到 2% 时 1040 已在带外，应回到便宜的
        assert_eq!(pick_top_with(Tier::Economy, &v, 0.02).map(|s| s.cand.sku.as_str()), Some("CHEAP"),
            "容差收紧后同一组候选应回到成本优先，证明分带真的在起作用");
    }

    /// 反证：成本差超出容差，护栏不许插手——成本便宜的仍然胜出，否则经济档就不经济了。
    #[test]
    fn economy_keeps_cheapest_cost_when_gap_exceeds_tolerance() {
        let a = Scored {
            cand: Cand { sku: "A".into(), series: None, cls: Some("switch".into()), price: 8000.0, cost: 1598.0,
                grade: ictwb_schema::Grade::E1, supply: Supply::new(), facts: vec![],
                assembly: None, over: Vec::new(), no_engine: false, gateway_model: None, gateway_lock: None },
            score: 100.0, headroom: None,
        };
        let b = Scored {
            cand: Cand { sku: "B".into(), series: None, cls: Some("switch".into()), price: 6000.0, cost: 3000.0,
                grade: ictwb_schema::Grade::E1, supply: Supply::new(), facts: vec![],
                assembly: None, over: Vec::new(), no_engine: false, gateway_model: None, gateway_lock: None },
            score: 100.0, headroom: None,
        };
        let v = vec![b, a];
        assert_eq!(pick_top(Tier::Economy, &v).map(|s| s.cand.sku.as_str()), Some("A"),
            "成本高 87%，护栏不能把经济档推去选它");
    }

    /// D-528：官网「千兆SFP光口 0」的机型不是接不了千兆——万兆口插千兆模块就是千兆口。
    /// 案例8 的 6100：24 万兆 + 2 个 40G、千兆口 0，需求「24 千兆光 + 4 万兆」。
    /// 20 个由富余万兆顶（24−4），4 个由 40G 拆 4×10G 顶；两笔都要能查出来，且不许静默。
    #[test]
    fn ten_gig_and_40g_can_cover_gigabit_fiber() {
        let t = triage(&fiber_line(24.0, 4.0), &[fiber_cand("BIG", 0.0, 24.0, 2.0)]);
        assert_eq!(t.ok.len(), 1, "端口是够的（靠降速），不该被淘汰");
        let c = &t.ok[0];
        assert_eq!(c.supply.get("gig_via_10g").copied(), Some(20.0));
        assert_eq!(c.supply.get("gig_via_40g").copied(), Some(4.0));
    }

    /// 反证：万兆口只够满足万兆要求时，一个都不能拿来顶千兆——否则等于拿上联口充数。
    /// 24 万兆但要求 24 万兆 → 富余 0；只有一个 40G 也只能补 4 个，凑不齐 24 千兆。
    #[test]
    fn no_spare_ten_gig_means_no_covering() {
        let t = triage(&fiber_line(24.0, 24.0), &[fiber_cand("TIGHT", 0.0, 24.0, 1.0)]);
        assert!(t.ok.is_empty(), "万兆全被占满、40G 只够补 4 个，就不能算满足 24 千兆");
        assert_eq!(t.blocked, 1);
    }

    /// 有真千兆光口的机型不该被打上降速标记——那是凭空造缺口。
    #[test]
    fn real_gig_fiber_ports_are_not_marked_downgraded() {
        let t = triage(&fiber_line(24.0, 4.0), &[fiber_cand("REAL", 28.0, 4.0, 0.0)]);
        assert_eq!(t.ok.len(), 1);
        assert!(t.ok[0].supply.get("gig_via_10g").is_none(), "有 28 个真千兆口，不该记降速");
        assert!(t.ok[0].supply.get("gig_via_40g").is_none());
    }

    /// D-585（原 D-520，2026-12-12 用户把阈值从 2.0 收到 1.5）：
    /// 8 口需求下 8 口 = 1 倍（贴合）、12 口 = 1.5 倍（仍算贴合）、16 口 = 2 倍（判超配）、24 口 = 3 倍。
    /// 除了比值，**必须验谓词本体**：把 `<= 1.5` 改成 `< 1.5`（12 口那条会翻成超配），
    /// 或把阈值改回 2.0（16 口那条会翻成贴合），这里都要红。
    #[test]
    fn port_over_one_and_half_times_is_flagged() {
        let l = line8();
        let a = cand("A-8", 100.0, 8.0, 8.0);
        let b = cand("B-12", 95.0, 12.0, 12.0);
        let c = cand("C-16", 90.0, 16.0, 16.0);
        let d = cand("D-24", 80.0, 24.0, 24.0);
        assert!((port_over_ratio(&l, &a) - 1.0).abs() < 1e-9);
        assert!((port_over_ratio(&l, &b) - 1.5).abs() < 1e-9);
        assert!((port_over_ratio(&l, &c) - 2.0).abs() < 1e-9);
        assert!((port_over_ratio(&l, &d) - 3.0).abs() < 1e-9);
        // 谓词本体：1.5 倍正好在线上算贴合（`<=`），2 倍起判超配
        assert!(port_fits(&l, &a) && port_fits(&l, &b), "1.0 与 1.5 倍都算贴合");
        assert!(!port_fits(&l, &c) && !port_fits(&l, &d), "2.0 与 3.0 倍必须判超配");
    }

    /// round 436（P3-434-2）：把「433 进不了池、434 就进池」这条行为变化钉成可读判据。
    ///
    /// 现场是 4 台 ONU 的 `fiber_ports` 从 2 改成 0（官网「千兆SFP=2」与「总数=2」冲突，取 0）。
    /// 它们此前不是被某一族闸口挡掉，而是被**端口超配线**挡住：需求写「8 个电口」时，
    /// 超配比按 `电口 + 千兆光口` 算——
    ///   旧数据：12 电 + 2 千兆光 = 14，14/8 = 1.75 > 1.5 → 判超配，排到贴合组之后；
    ///   新数据：12 电 + 0 = 12，12/8 = 1.5 → 两台都贴合，600 元才靠价格胜出。
    /// （437 实测修正：这不是淘汰线——`triage` 两个口径都放行，见
    ///  `over_port_machine_sorts_behind_fit_machine_but_is_not_dropped`。）
    /// 也就是说：这 2 个口以前被**同时算进千兆光口和万兆光口**，虚高了总口数。
    /// 这条测试同时守住「`port_over_ratio` 的分子只有电口 + 千兆光口」——一旦有人把万兆
    /// 也加进分子，`zero_gig` 会变成 14/8=1.75，与旧数据的错误行为一起复活。
    #[test]
    fn gig_ports_double_counted_as_ten_gig_pushes_candidate_over_port_limit() {
        let l = line8();
        let mut old_shape = cand("ONU-old", 600.0, 12.0, 8.0); // 千兆 2 与万兆 2 是同一批口
        old_shape.supply.insert("fiber_ports".into(), 2.0);
        old_shape.supply.insert("fiber_10g_ports".into(), 2.0);
        let mut new_shape = cand("ONU-new", 600.0, 12.0, 8.0);
        new_shape.supply.insert("fiber_ports".into(), 0.0);
        new_shape.supply.insert("fiber_10g_ports".into(), 2.0);
        assert!(
            (port_over_ratio(&l, &old_shape) - 1.75).abs() < 1e-9,
            "旧口径把 2 个万兆口也当千兆光口，总口数虚高到 14"
        );
        assert!(!port_fits(&l, &old_shape), "1.75 倍必须判超配（433 时它被排到贴合组之后）");
        assert!((port_over_ratio(&l, &new_shape) - 1.5).abs() < 1e-9);
        assert!(port_fits(&l, &new_shape), "1.5 倍在线上算贴合（434 才轮得到比价）");
    }

    /// round 437（P3-436-2 返工）：上一轮我说「超配线把整台挡在门外」，实测是错的——
    /// `port_fits` 只在排序里做分区，**不淘汰**（`triage` 两个口径都放行，我验过）。
    /// 真实机理是：超配机排到贴合组后面，只要贴合组非空就永远轮不到它（哪怕更便宜）。
    /// 这条用例走真实排序入口 `order_by_port_fit`，把两件事钉住：
    ///   ① 600 元的超配机必须排在 970 元的贴合机后面；
    ///   ② 数据修正后（12 电 + 0 千兆光 = 1.5 倍）两台都贴合，顺序交回调用方（价格/分数），
    ///     不能再被超配分区打乱。
    #[test]
    fn over_port_machine_sorts_behind_fit_machine_but_is_not_dropped() {
        let l = line8();
        let fit970 = scored_of("FIT-970", 970.0, 8.0, 0.0);
        let over600 = scored_of("OVER-600", 600.0, 12.0, 2.0);
        let fixed600 = scored_of("FIXED-600", 600.0, 12.0, 0.0);

        let ordered = order_by_port_fit(vec![&over600, &fit970], &l);
        assert_eq!(ordered.len(), 2, "超配机不许被丢掉，只是排后面");
        assert_eq!(ordered[0].cand.sku, "FIT-970", "贴合机先排，哪怕贵 370 元");
        assert_eq!(ordered[1].cand.sku, "OVER-600");

        // 修数据后两台都贴合：顺序原样交回（调用方按分数/成本排），不再有分区效果
        let ordinal = order_by_port_fit(vec![&fixed600, &fit970], &l);
        assert_eq!(ordinal[0].cand.sku, "FIXED-600", "两台都贴合时不该被分区挪动");
        assert!(port_fits(&l, &fixed600.cand) && port_fits(&l, &fit970.cand));
    }

    /// round 438（P3-437-3）：超配机被选中时必须有话说——D-585 收 1.5 倍线的本意是
    /// 「别无声多花钱」，静默地把 48 口机当 26 口需求用，等于回到老毛病。
    #[test]
    fn over_port_pick_must_say_it_out_loud() {
        let mut l = line8();
        l.hard = vec![Requirement { slot: "copper_gige_ports".into(), kind: Kind::AtLeast(26.0) }];
        let big = scored_of("BIG-48", 100.0, 48.0, 0.0);
        let tight = scored_of("TIGHT-28", 100.0, 28.0, 0.0);
        let note = port_over_note(&l, &big.cand).expect("1.85 倍必须出声");
        assert!(note.contains("1.85") && note.contains("26") && note.contains("48"), "{note}");
        assert!(
            port_over_note(&l, &tight.cand).is_none(),
            "1.08 倍在贴合线内，不该唠叨"
        );
        // round 439（P3-438-3）：2 口需求配 5 口机是 2.5 倍，但只多 3 个口——这种小单不许喊
        // 「多花的钱在这里」，否则提示在大量小单上刷屏，久了没人看。
        let mut tiny = l.clone();
        tiny.hard = vec![Requirement { slot: "copper_ports".into(), kind: Kind::AtLeast(2.0) }];
        let five = scored_of("FIVE", 100.0, 5.0, 0.0);
        assert!(
            port_over_note(&tiny, &five.cand).is_none(),
            "只多 3 个口不该报：比值大但绝对差小"
        );
    }

    fn scored_of(sku: &str, price: f64, cu: f64, gig: f64) -> Scored {
        let mut c = cand(sku, price, cu, 8.0);
        c.supply.insert("fiber_ports".into(), gig);
        Scored { cand: c, score: 100.0, headroom: None }
    }

    /// D-523（round 181 P2）：分组那两条线必须有单测，否则删掉分组也照样全绿。
    ///
    /// 场景照搬 x1 反例：1 台 8 口 POE 带 12 个 AP。
    /// - 8 口机：成本更低（排前面），但 PoE 预算 240W 不够 306W、且只腾得出 7 口挂不下 12 台；
    /// - 24 口机：成本略高，预算 370W、23 口够用。
    /// 分组正确时第一组第一个必须是 24 口机；**把分组回退掉，第一名就会变回 8 口机**——
    /// 这正是这条用例要抓的回归。
    #[test]
    fn poe_budget_and_downlink_ports_cannot_be_crossed() {
        let mut cheap = cand("A-8P", 2600.0, 8.0, 8.0);
        cheap.supply.insert("poe_budget_w".into(), 240.0);
        let mut big = cand("B-24P", 6600.0, 24.0, 24.0);
        big.supply.insert("poe_budget_w".into(), 370.0);

        // 经济档按成本：便宜的 8 口机本来排第一
        let ordered_vec = vec![
            Scored { cand: cheap.clone(), score: 100.0, headroom: Some(1.0) },
            Scored { cand: big.clone(), score: 100.0, headroom: Some(1.0) },
        ];
        let ordered: Vec<&Scored> = ordered_vec.iter().collect();

        let groups = budget_port_split(&ordered, &line8(), 12, 12.0 * POE_RESERVE_W);
        assert_eq!(groups.len(), 2, "预算/端口不达标的那台要被分到第二组");
        assert_eq!(groups[0][0].cand.sku, "B-24P", "第一组（能带 12 台 AP 的）只能是大口机");
        assert_eq!(groups[1][0].cand.sku, "A-8P", "8 口机退到第二组，但仍保留在候选里");

        // 反证：12 台 AP 对 4 台 8 口机是「端口够、预算不够」，退化成单组时必须还排在前面，
        // 说明这条用例真的在测分组，而不是碰巧通过。
        let single = budget_port_split(&ordered, &line8(), 0, 0.0);
        assert_eq!(single.len(), 1, "没有下游设备时不分组");
        assert_eq!(single[0][0].cand.sku, "A-8P", "不分组时便宜的排第一（这就是回退后的样子）");
    }

    /// round 328（自查造单 `t328_ap_on_agg`，P1/P2）：端口是硬的、PoE 预留是软的，两级不能合并。
    ///
    /// `line8()` 是 1 台，8 台下游每台要摊 204 W 预留：
    /// - 6 口 / 60 W（最便宜）：端口、预算都不够；
    /// - 24 口 / 150 W：**端口够（23 ≥ 8）、预算差 54 W**；
    /// - 48 口 / 500 W：两样都够。
    /// 合并成一个 partition 时「预算够」一台都没有 → 整表原样返回 → 选到 6 口机、整单判不可交付；
    /// 两级分组的第一组必须是 48 口机，第二组是「只差预算」的 24 口机，6 口机垫最后。
    #[test]
    fn poe_budget_shortfall_does_not_drop_the_port_constraint() {
        let mk = |sku: &str, cost: f64, cu: f64, w: f64| {
            let mut c = cand(sku, cost, cu, cu);
            c.supply.insert("poe_budget_w".into(), w);
            Scored { cand: c, score: 100.0, headroom: Some(1.0) }
        };
        let v = vec![mk("A-6P", 100.0, 6.0, 60.0), mk("B-24P", 500.0, 24.0, 150.0), mk("C-48P", 2000.0, 48.0, 500.0)];
        let ordered: Vec<&Scored> = v.iter().collect();

        let g = budget_port_split(&ordered, &line8(), 8, 8.0 * POE_RESERVE_W);
        assert_eq!(g.len(), 3, "两样都够 / 只差预算 / 端口不够，必须分三组");
        assert_eq!(g[0][0].cand.sku, "C-48P", "第一组是两样都够的");
        assert_eq!(g[1][0].cand.sku, "B-24P", "只差 PoE 预算但插得下的，排第二组、不能被丢掉");
        assert_eq!(g[2][0].cand.sku, "A-6P", "6 口机垫最后");

        // 谁都插不下（200 台）时只剩一组，这一组必须按**口最多**排，不能退回价格序：
        // 否则提示会写成「可用 20 口、差 181」，客户以为整单要推翻，实际只差 13 口。
        let g2 = budget_port_split(&ordered, &line8(), 200, 200.0 * POE_RESERVE_W);
        assert_eq!(g2.len(), 1, "全都不够端口时只有一组");
        assert_eq!(g2[0][0].cand.sku, "C-48P", "组内按铜口降序，不按价格");
    }

    /// 光口堆太多也算超配：8 电 + 24 光 对 8 电 + 2 光，合计 32/10 = 3.2。
    /// 案例 1 的「8 口层配 8 电 + 28 光、多花 7,230」就是只看电口漏掉的（round 180）。
    #[test]
    fn stacked_fiber_ports_count_as_over_provision() {
        let mut l = line8();
        l.hard.push(Requirement { slot: "fiber_ports".into(), kind: Kind::AtLeast(2.0) });
        let mut c = cand("D-8", 100.0, 8.0, 8.0);
        c.supply.insert("fiber_ports".into(), 24.0);
        assert!(
            (port_over_ratio(&l, &c) - 3.2).abs() < 1e-9,
            "8 电 + 24 光 对 8 电 + 2 光要算 3.2 倍，实际 {}",
            port_over_ratio(&l, &c)
        );
    }

    // ---------- D-525：三级口径（形态 / 端口 / 容量） ----------

    /// triage 判的是 facts（证据），supply 只用于打分——测试里两样都得填，
    /// 只填 supply 会得到「候选全被淘汰」，看着像功能没生效（第一次就踩了）。
    fn box_cand(sku: &str, price: f64, ports: f64, cap: Option<f64>) -> Cand {
        let mut supply = Supply::new();
        supply.insert("copper_ports".into(), ports);
        // 这些夹具模拟核心层可选的三层盒式机型；核心 / 汇聚层只收已验证三层（layer3）。
        supply.insert("__layer3".into(), 1.0);
        if let Some(c) = cap {
            supply.insert("switch_capacity_gbps".into(), c);
        }
        Cand {
            sku: sku.into(),
            
            series: None,
cls: Some("switch".into()),
            price,
            cost: price * 0.2,
            grade: ictwb_schema::Grade::E1,
            supply,
            facts: vec![ictwb_match::Fact {
                slot: "copper_ports".into(),
                value: Some(ports),
                tier: None,
                grade: ictwb_evidence::Grade::E1,
                manual_entry: false,
                verified: true,
            }],
            assembly: None,
            over: Vec::new(),
            no_engine: false, gateway_model: None, gateway_lock: None,
        }
    }

    fn line_copper(n: f64) -> LineSpec {
        LineSpec {
           auto_added: false,
            label: "核心".into(),
            class: Some("switch".into()),
            qty: 2,
            hard: vec![Requirement { slot: "copper_ports".into(), kind: Kind::AtLeast(n) }],
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: false,
            layer: None,
        }
    }

    #[test]
    fn capacity_shortfall_never_blocks_a_box_switch() {
        // 用户拍板（D-525）：容量与转发率排第三，差多少都不淘汰。
        // 案例 8 核心层需求 1.36Tbps，盒式里最合适的那台只有 432Gbps（差 3.1 倍），
        // 原来按硬约束全灭、被顶成 4 台 4U 机框；现在必须留在可选里，缺口另行提醒并记账。
        let mut l = line_copper(8.0);
        l.expect.push(Expectation { slot: "switch_capacity_gbps".into(), demand: 1360.0 });
        let c = box_cand("BOX", 100.0, 8.0, Some(432.0));
        let t = triage(&l, std::slice::from_ref(&c));
        assert_eq!(t.ok.len(), 1, "容量差 3 倍不能把候选淘汰（D-525）");
        assert_eq!(t.blocked, 0);
    }

    #[test]
    fn box_line_never_borrows_a_chassis_when_a_box_is_available() {
        // 形态第一优先级：盒式层只要有盒式机能配，就不许拿框式装配顶上。
        // 原来兜底对所有 class 都试，再把装配产物的 class 改成需求 class 混过品类判定，
        // 案例 8 的盒式核心层就是这么被顶成 4 台 4U 机框、整单从 11 万涨到 38 万的。
        let mut boxc = box_cand("BOX-8P", 500.0, 8.0, None);
        boxc.cls = Some("switch".into());
        let mut chassis = box_cand("CH-7U", 8000.0, 0.0, None);
        chassis.cls = Some("chassis".into());
        chassis.facts.clear();
        let demand = Demand {
            title: "t".into(),
            lines: vec![line_copper(8.0)],
            rules: Vec::new(),
            ctx: BTreeMap::new(),
            poe_load_w: None,
            optical_ok: false,
        legacy_ethernet: false,
            uplink_ports_reserved: None,
        };
        let rig = Rig {
            parts: Default::default(),
            edges: vec![crate::assemble::Edge::new("CH-7U", "CH-CM", "engine_for")],
            with_engine_slot: Default::default(),
        };
        let cfg = ictwb_scoring::Config::default();
        let known = ictwb_match::rule_text::Known { slots: &[], models: &[] };
        let (t, sets, _) =
            plan_all_tiers_full(&demand, &[boxc, chassis], &cfg, &known, None, &[], &rig);
        assert_eq!(t[0].ok.len(), 1, "盒式层应直接可选");
        assert!(
            sets[0].rows.iter().all(|r| r.cand.assembly.is_none()),
            "盒式有货时不许拿框式装配顶上"
        );
        assert!(sets[0].rows.iter().all(|r| !r.cand.supply.contains_key("form_ref_only")));
    }

    #[test]
    fn core_layer_tiers_step_up_by_cost_and_never_reuse_one_model() {
        // D-799（用户 2026-12-18 投诉「经济档比均衡 / 性能还高」「均衡和性能同一个型号」）：
        // 核心 / 汇聚盒式层三档按成本阶梯取档，三档必须是三台不同机型、成本严格递增。
        let l = line_copper(8.0);
        let demand = Demand {
            title: "t".into(),
            lines: vec![l],
            rules: Vec::new(),
            ctx: BTreeMap::new(),
            poe_load_w: None,
            optical_ok: false,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
        };
        let c1 = box_cand("LOW-1000", 3000.0, 8.0, Some(1000.0));
        let c2 = box_cand("MID-2000", 5000.0, 8.0, Some(2000.0));
        let c3 = box_cand("HIGH-3000", 7000.0, 8.0, Some(3000.0));
        let rig = Rig { parts: Default::default(), edges: Vec::new(), with_engine_slot: Default::default() };
        let cfg = ictwb_scoring::Config::default();
        let known = ictwb_match::rule_text::Known { slots: &[], models: &[] };
        let (_, sets, _) =
            plan_all_tiers_full(&demand, &[c1, c2, c3], &cfg, &known, None, &[], &rig);
        let picks: Vec<&str> = sets.iter().map(|s| s.rows[0].cand.sku.as_str()).collect();
        assert_eq!(picks, vec!["LOW-1000", "MID-2000", "HIGH-3000"], "核心层三档必须按成本阶梯各取一台");
    }

    #[test]
    fn economy_rule_preference_yields_only_when_over_20_percent_pricier() {
        let models: Vec<String> = vec!["CHEAP-8".into(), "PRICEY-8".into()];
        let known = ictwb_match::rule_text::Known { slots: &[], models: &models };
        let cfg = ictwb_scoring::Config::default();
        let rig =
            Rig { parts: Default::default(), edges: Vec::new(), with_engine_slot: Default::default() };
        let mut line = line_copper(8.0);
        line.label = "接入".into();
        let demand = Demand {
            title: "t".into(),
            lines: vec![line],
            rules: vec![("R-100".into(), "优先用 PRICEY-8".into())],
            ctx: BTreeMap::new(),
            poe_load_w: None,
            optical_ok: false,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
        };

        // 规则首选贵 21%（成本 20 → 24.2）：经济档让位，标「为控预算偏离」；均衡 / 性能仍按规则。
        let cheap = box_cand("CHEAP-8", 100.0, 8.0, Some(1000.0));
        let pricey = box_cand("PRICEY-8", 121.0, 8.0, Some(1000.0));
        let (_, sets, notices) = plan_all_tiers_full(
            &demand,
            &[cheap.clone(), pricey.clone()],
            &cfg,
            &known,
            None,
            &[],
            &rig,
        );
        let pick = |tier: Tier| {
            sets.iter().find(|s| s.tier == tier).unwrap().rows[0].cand.sku.as_str()
        };
        assert_eq!(pick(Tier::Economy), "CHEAP-8", "经济档超过 20% 应退出规则首选");
        assert_eq!(pick(Tier::Balanced), "PRICEY-8", "均衡档不受预算让位");
        assert_eq!(pick(Tier::Performance), "PRICEY-8", "性能档不受预算让位");
        assert!(
            notices.iter().any(|n| n.contains("经济档 · 为控预算偏离规则 R-100")),
            "偏离必须留痕，实际提示：{notices:?}"
        );

        // 规则首选只贵 19%：仍在预算线内，经济档照规则首选。
        let near = box_cand("PRICEY-8", 119.0, 8.0, Some(1000.0));
        let (_, sets2, notices2) =
            plan_all_tiers_full(&demand, &[cheap, near], &cfg, &known, None, &[], &rig);
        let eco2 = sets2.iter().find(|s| s.tier == Tier::Economy).unwrap();
        assert_eq!(eco2.rows[0].cand.sku, "PRICEY-8", "贵 19% 不出预算线，仍按规则首选");
        assert!(
            !notices2.iter().any(|n| n.contains("为控预算偏离规则 R-100")),
            "未越线不许乱标偏离，实际提示：{notices2:?}"
        );
    }

    #[test]
    fn soft_switch_feature_can_be_deviated_by_economy_but_must_be_noted() {
        let known = ictwb_match::rule_text::Known { slots: &[], models: &[] };
        let cfg = ictwb_scoring::Config::default();
        let rig = Rig { parts: Default::default(), edges: Vec::new(), with_engine_slot: Default::default() };
        let mut line = line_copper(8.0);
        line.label = "接入".into();
        line.expect = vec![Expectation::new("lacp", 1.0)];
        let demand = Demand {
            title: "t".into(),
            lines: vec![line],
            rules: Vec::new(),
            ctx: BTreeMap::new(),
            poe_load_w: None,
            optical_ok: false,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
        };
        let cheap = box_cand("NO-LACP", 100.0, 8.0, Some(1000.0));
        let mut full = box_cand("HAS-LACP", 300.0, 8.0, Some(1000.0));
        full.supply.insert("lacp".into(), 1.0);
        let (_, sets, _) = plan_all_tiers_full(
            &demand,
            &[cheap, full],
            &cfg,
            &known,
            None,
            &[],
            &rig,
        );
        let row = |tier: Tier| &sets.iter().find(|s| s.tier == tier).unwrap().rows[0];
        let eco = row(Tier::Economy);
        assert_eq!(eco.cand.sku, "NO-LACP", "经济档允许按成本偏离软约束");
        let note = eco.note.as_deref().unwrap_or_default();
        assert!(note.contains("软约束未满足") && note.contains("LACP"), "软约束偏离必须注明：{note}");
        assert_eq!(row(Tier::Balanced).cand.sku, "HAS-LACP", "均衡档综合分应优先满足软约束");
        assert_eq!(row(Tier::Performance).cand.sku, "HAS-LACP", "性能档应优先满足软约束");
    }

    #[test]
    fn core_layer_ladder_respects_expectation_gap_first() {
        // D-526 优先于档位规则：一台满足期望项的都没有时，不许按成本阶梯把客户推到更差的机型，
        // 三档都取缺口最小的那台（这里只有两台候选，阶梯无法拉开）。
        let mut l = line_copper(8.0);
        l.expect.push(Expectation::new("switch_capacity_gbps", 4000.0));
        let demand = Demand {
            title: "t".into(),
            lines: vec![l],
            rules: Vec::new(),
            ctx: BTreeMap::new(),
            poe_load_w: None,
            optical_ok: false,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
        };
        let far = box_cand("FAR-1000", 3000.0, 8.0, Some(1000.0));
        let near = box_cand("NEAR-3000", 7000.0, 8.0, Some(3000.0));
        let rig = Rig { parts: Default::default(), edges: Vec::new(), with_engine_slot: Default::default() };
        let cfg = ictwb_scoring::Config::default();
        let known = ictwb_match::rule_text::Known { slots: &[], models: &[] };
        let (_, sets, _) =
            plan_all_tiers_full(&demand, &[far, near], &cfg, &known, None, &[], &rig);
        for s in &sets {
            assert_eq!(s.rows[0].cand.sku, "NEAR-3000", "{}档：无人满足期望时必须取最接近的", s.tier.label());
        }
    }

    #[test]
    fn capacity_meeting_candidate_beats_a_cheaper_shortfall() {
        // 用户当场指正（D-526）：案例 8 核心层要 1.36Tbps，引擎给了 432Gbps 的接入级机型——
        // 那不是降一档，是一步跳到底。容量满足的候选必须排在更便宜但不满足的前面；
        // 只有一台满足的都没有时，才按缺口从小到大退档。
        let mut l = line_copper(8.0);
        l.expect.push(Expectation { slot: "switch_capacity_gbps".into(), demand: 1360.0 });
        let cheap = box_cand("CHEAP-432", 5000.0, 8.0, Some(432.0));
        let meet = box_cand("MEET-2560", 37000.0, 8.0, Some(2560.0));
        let demand = Demand {
            title: "t".into(),
            lines: vec![{
                let mut l2 = line_copper(8.0);
                l2.expect.push(Expectation { slot: "switch_capacity_gbps".into(), demand: 1360.0 });
                l2
            }],
            rules: Vec::new(),
            ctx: BTreeMap::new(),
            poe_load_w: None,
            optical_ok: false,
        legacy_ethernet: false,
            uplink_ports_reserved: None,
        };
        let rig = Rig {
            parts: Default::default(),
            edges: Vec::new(),
            with_engine_slot: Default::default(),
        };
        let cfg = ictwb_scoring::Config::default();
        let known = ictwb_match::rule_text::Known { slots: &[], models: &[] };
        let (_, sets, _) =
            plan_all_tiers_full(&demand, &[cheap, meet], &cfg, &known, None, &[], &rig);
        for s in &sets {
            assert_eq!(
                s.rows[0].cand.sku, "MEET-2560",
                "{}档：容量满足的机型必须优先，不能因为便宜就降到不满足的档位",
                s.tier.label()
            );
        }

        // 反例：一台满足的都没有时，选缺口最小的，而不是最便宜的。
        let worst = box_cand("WORST-108", 1000.0, 8.0, Some(108.0));
        let near = box_cand("NEAR-672", 9000.0, 8.0, Some(672.0));
        let (_, sets2, _) = plan_all_tiers_full(
            &demand,
            &[worst, near],
            &cfg,
            &known,
            None,
            &[],
            &rig,
        );
        assert_eq!(sets2[0].rows[0].cand.sku, "NEAR-672", "都不满足时要取最接近的档位");
    }

    #[test]
    fn access_layer_yields_capacity_when_the_meeting_model_is_way_pricier() {
        // D-527（用户拍板）：接入层的容量指标常是模板值。达标机型比不达标那台贵 1.5 倍以上时，
        // 让位给不达标但更接近客户实际规模的那台；核心层不适用（见上一条）。
        let mk = |label: &str| {
            let mut l = line_copper(8.0);
            l.label = label.to_string();
            l.expect.push(Expectation { slot: "switch_capacity_gbps".into(), demand: 396.0 });
            l
        };
        let cheap = box_cand("CHEAP-336", 5100.0, 8.0, Some(336.0));
        let meet = box_cand("MEET-432", 15800.0, 8.0, Some(432.0));
        let cfg = ictwb_scoring::Config::default();
        let known = ictwb_match::rule_text::Known { slots: &[], models: &[] };
        let rig = Rig {
            parts: Default::default(),
            edges: Vec::new(),
            with_engine_slot: Default::default(),
        };

        let access = Demand {
            title: "t".into(),
            lines: vec![mk("12口监控交换机 接入交换机")],
            rules: Vec::new(),
            ctx: BTreeMap::new(),
            poe_load_w: None,
            optical_ok: false,
        legacy_ethernet: false,
            uplink_ports_reserved: None,
        };
        let (_, sets, _) = plan_all_tiers_full(
            &access,
            &[cheap, meet],
            &cfg,
            &known,
            None,
            &[],
            &rig,
        );
        assert_eq!(
            sets[0].rows[0].cand.sku, "CHEAP-336",
            "接入层：达标机型贵 3 倍时要让位给便宜的"
        );

        // 核心层同一组候选：必须选达标的，不许退回接入级机型
        let core = Demand {
            title: "t".into(),
            lines: vec![mk("核心交换机")],
            rules: Vec::new(),
            ctx: BTreeMap::new(),
            poe_load_w: None,
            optical_ok: false,
        legacy_ethernet: false,
            uplink_ports_reserved: None,
        };
        let (_, sets2, _) = plan_all_tiers_full(
            &core,
            &[box_cand("CHEAP-336", 5100.0, 8.0, Some(336.0)), box_cand("MEET-432", 15800.0, 8.0, Some(432.0))],
            &cfg,
            &known,
            None,
            &[],
            &rig,
        );
        assert_eq!(
            sets2[0].rows[0].cand.sku, "MEET-432",
            "核心层：再贵也要满足容量，不许降到接入级"
        );
    }

    #[test]
    fn core_and_aggregation_layers_only_accept_verified_layer3() {
        let mut access = box_cand("ACCESS-24", 500.0, 24.0, None);
        access.supply.remove("__layer3");
        let core = box_cand("CORE-24", 3000.0, 24.0, None);
        let cfg = ictwb_scoring::Config::default();
        let known = ictwb_match::rule_text::Known { slots: &[], models: &[] };
        let rig = Rig {
            parts: Default::default(),
            edges: Vec::new(),
            with_engine_slot: Default::default(),
        };
        let mk = |label: &str| Demand {
            title: "t".into(),
            lines: vec![LineSpec {
                auto_added: false,
                label: label.into(),
                class: Some("switch".into()),
                qty: 1,
                hard: vec![Requirement { slot: "copper_ports".into(), kind: Kind::AtLeast(24.0) }],
                expect: Vec::new(),
                models: Vec::new(),
                need_poe_budget: false,
                layer: None,
            }],
            rules: Vec::new(),
            ctx: BTreeMap::new(),
            poe_load_w: None,
            optical_ok: false,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
        };
        for label in ["核心交换机", "汇聚交换机"] {
            let d = mk(label);
            let (t, sets, _) = plan_all_tiers_full(
                &d,
                &[access.clone(), core.clone()],
                &cfg,
                &known,
                None,
                &[],
                &rig,
            );
            assert_eq!(t[0].ok.len(), 1, "{label}：只留三层候选");
            assert_eq!(sets[0].rows[0].cand.sku, "CORE-24", "{label}：不许拿二层接入机顶");
        }
        // 反例：接入层仍可选便宜的接入机。
        let d = mk("有线接入");
        let (_, sets, _) = plan_all_tiers_full(
            &d,
            &[access, core],
            &cfg,
            &known,
            None,
            &[],
            &rig,
        );
        assert_eq!(sets[0].rows[0].cand.sku, "ACCESS-24", "接入层不受核心/汇聚准入影响");
    }

    #[test]
    fn norm_layer_ignores_device_negation_words() {
        assert_eq!(norm_layer("核心层 24口非网管交换机 1台"), Some("core"), "非网管不能否定核心层");
        assert_eq!(norm_layer("汇聚层 24口非PoE交换机 1台"), Some("aggregation"), "非PoE不能否定汇聚层");
        assert_eq!(norm_layer("核心层 24口特别版交换机"), Some("core"));
        assert_eq!(norm_layer("非接入核心"), None, "真正的层位否定仍要保守返回 None");
        assert_eq!(norm_layer("不是核心"), None);
    }

    #[test]
    fn explicit_layer2_in_core_is_forced_to_layer3_with_deviation_notice() {
        let mut access = box_cand("ACCESS-24", 500.0, 24.0, None);
        access.supply.remove("__layer3");
        let core = box_cand("CORE-24", 3000.0, 24.0, None);
        let cfg = ictwb_scoring::Config::default();
        let known = ictwb_match::rule_text::Known { slots: &[], models: &[] };
        let rig = Rig {
            parts: Default::default(),
            edges: Vec::new(),
            with_engine_slot: Default::default(),
        };
        let d = parse_demand(
            r#"{"title":"t","lines":[{"label":"监控汇聚网管交换机","class":"switch","qty":1,"layer2_only":true,"hard":[{"slot":"copper_ports","at_least":24}]}]}"#,
        )
        .expect("需求 JSON");
        assert_eq!(
            d.ctx.get("layer2_keys").map(String::as_str),
            Some("监控汇聚网管交换机\u{1f}0")
        );
        let (_, sets, notices) = plan_all_tiers_full(
            &d,
            &[access, core],
            &cfg,
            &known,
            None,
            &[],
            &rig,
        );
        assert_eq!(
            sets[0].rows[0].cand.sku, "CORE-24",
            "核心/汇聚层一律按已验证三层配，不拿二层机顶替"
        );
        assert!(
            notices.iter().any(|n| n.contains("[偏离]") && n.contains("客户写的是二层") && n.contains("成本增加 约 500 元") && n.contains("需人工确认")),
            "强抬三层必须输出真实的成本增量（成本 600-100=500）与人工确认偏离：{notices:?}"
        );

        // 反例：没写二层的汇聚层仍只收已验证三层，不冒出二层偏离。
        let d = parse_demand(
            r#"{"title":"t","lines":[{"label":"监控汇聚网管交换机","class":"switch","qty":1,"hard":[{"slot":"copper_ports","at_least":24}]}]}"#,
        )
        .expect("需求 JSON");
        let core = box_cand("CORE-24", 3000.0, 24.0, None);
        let mut access = box_cand("ACCESS-24", 500.0, 24.0, None);
        access.supply.remove("__layer3");
        let (_, sets, notices) = plan_all_tiers_full(
            &d,
            &[access, core],
            &cfg,
            &known,
            None,
            &[],
            &rig,
        );
        assert_eq!(sets[0].rows[0].cand.sku, "CORE-24", "未写二层的汇聚层仍只收三层");
        assert!(!notices.iter().any(|n| n.contains("客户写的是二层")), "{notices:?}");

        // 反例：句里出现「二层」但 layer2_only=false（否定 / 能力 / 拓扑描述），不得误报偏离。
        let d = parse_demand(
            r#"{"title":"t","lines":[{"label":"核心层 二层交换机","class":"switch","qty":1,"hard":[{"slot":"copper_ports","at_least":24}]}]}"#,
        )
        .expect("需求 JSON");
        let mut core = box_cand("CORE-24", 3000.0, 24.0, None);
        core.supply.insert("__layer3".to_string(), 1.0);
        let mut access = box_cand("ACCESS-24", 500.0, 24.0, None);
        access.supply.remove("__layer3");
        let (_, sets, notices) = plan_all_tiers_full(
            &d,
            &[access, core],
            &cfg,
            &known,
            None,
            &[],
            &rig,
        );
        assert_eq!(sets[0].rows[0].cand.sku, "CORE-24", "核心层仍只收三层");
        assert!(!notices.iter().any(|n| n.contains("客户写的是二层")), "label 含二层但 layer2_only=false 不应出偏离：{notices:?}");
    }

    #[test]
    fn layer2_flag_is_advisory_and_all_core_lines_stay_layer3() {
        let mut access = box_cand("ACCESS-24", 500.0, 24.0, None);
        access.supply.remove("__layer3");
        let core = box_cand("CORE-24", 3000.0, 24.0, None);
        let cfg = ictwb_scoring::Config::default();
        let known = ictwb_match::rule_text::Known { slots: &[], models: &[] };
        let rig = Rig {
            parts: Default::default(),
            edges: Vec::new(),
            with_engine_slot: Default::default(),
        };
        let d = parse_demand(
            r#"{"title":"t","lines":[{"label":"汇聚交换机","class":"switch","qty":1,"layer2_only":true,"hard":[{"slot":"copper_ports","at_least":24}]},{"label":"汇聚交换机","class":"switch","qty":1,"hard":[{"slot":"copper_ports","at_least":24}]}]}"#,
        )
        .expect("需求 JSON");
        let (_, sets, _) = plan_all_tiers_full(&d, &[access, core], &cfg, &known, None, &[], &rig);
        assert_eq!(sets[0].rows[0].cand.sku, "CORE-24", "第一行虽写二层，核心/汇聚层仍按三层");
        assert_eq!(sets[0].rows[1].cand.sku, "CORE-24", "第二行同样只收三层");
    }

    // ---------- round 183 P0：名单 ∩「有主控槽」= 空 ----------

    #[test]
    fn whitelist_drops_chassis_whose_official_slots_have_engine() {
        // 名单是人工维护的，型号大小写、首尾空格都可能和库里不一样；
        // 官网原值写着有主控槽的，一律不算免主控（D-010：产品描述不作参数）
        let text = "model\tsource\nAAAA-1\t描述里说没有\n bbbb-2 \t描述里说没有\n";
        let mut slots = std::collections::BTreeSet::new();
        slots.insert("aaaa-1".to_string());
        let wl = effective_whitelist(text, &slots);
        assert!(!wl.contains("AAAA-1"), "官网有主控槽的机型不得留在名单");
        assert!(wl.contains("BBBB-2"), "没主控槽的机型要保留，且首尾空格不挡");
    }

    #[test]
    fn whitelist_without_slot_evidence_keeps_everything() {
        // 库读不到 card_slots 时不能反过来把人写好的名单全清空——那会让框式凭空涨 5 万
        let text = "model\tsource\nAAAA-1\tx\n";
        let wl = effective_whitelist(text, &Default::default());
        assert_eq!(wl.len(), 1);
    }
    // D-575：家用路由的场景准入
    fn gw(sku: &str) -> Cand {
        let mut c = cand(sku, 105.0, 4.0, 0.0);
        c.cls = Some("gateway".into());
        c
    }
    fn dem(scene: &str, optical: bool) -> Demand {
        Demand {
            title: "t".into(),
            lines: vec![line8()],
            rules: vec![],
            ctx: [("scene".to_string(), scene.to_string())].into_iter().collect(),
            poe_load_w: None,
            optical_ok: optical,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
        }
    }

    #[test]
    fn home_router_is_excluded_from_office_plans_even_if_cheapest() {
        let mut c = vec![gw("HOME-A1"), gw("BIZ-B1")];
        let msgs = filter_home_routers_with(&mut c, &dem("office", true), &["HOME-".into()]);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].sku, "BIZ-B1");
        assert!(msgs.iter().any(|m| m.contains("家用无线路由")), "{msgs:?}");
    }

    #[test]
    fn home_router_is_excluded_from_wired_plans_even_at_home() {
        let mut c = vec![gw("HOME-A1"), gw("BIZ-B1")];
        assert!(!filter_home_routers_with(&mut c, &dem("residential", false), &["HOME-".into()]).is_empty());
        assert_eq!(c.len(), 1);
    }

    #[test]
    fn home_router_is_kept_for_home_optical_plans() {
        let mut c = vec![gw("HOME-A1")];
        assert!(filter_home_routers_with(&mut c, &dem("residential", true), &["HOME-".into()]).is_empty());
        assert_eq!(c.len(), 1);
    }

    // D-358 / D-276②：无线控制器补层
    fn ac_cand(sku: &str, cost: f64, cap: f64) -> Cand {
        let mut c = cand(sku, cost * 3.0, 0.0, 0.0);
        c.cls = Some("ac".into());
        c.cost = cost;
        c.supply.insert("mesh_managed_devices".into(), cap);
        c
    }
    fn ap_demand(n: u32) -> Demand {
        let mut d = dem("office", false);
        d.lines = vec![LineSpec {
           auto_added: false,
            label: "无线覆盖".into(),
            class: Some("ap".into()),
            qty: n,
            hard: vec![],
            expect: vec![],
            models: vec![],
            need_poe_budget: false,
            layer: None,
        }];
        d
    }

    #[test]
    fn hundred_plus_aps_get_a_capacity_qualified_controller_not_the_cheapest() {
        let cands = vec![ac_cand("AC-SMALL", 100.0, 200.0), ac_cand("AC-BIG", 500.0, 1200.0)];
        let mut d = ap_demand(400);
        let msg = ensure_wireless_controller(&mut d, &cands).unwrap();
        assert!(msg.contains("400 台 AP"), "{msg}");
        assert_eq!(d.lines.len(), 2, "要多一行 AC");
        assert_eq!(d.lines[1].class.as_deref(), Some("ac"));
        assert_eq!(d.lines[1].models, vec!["AC-BIG".to_string()], "只取管得下的最便宜的");
        assert_eq!(d.lines[1].hard[0].slot, "mesh_managed_devices");
    }

    #[test]
    fn small_wireless_plans_do_not_get_a_controller_but_must_say_who_manages() {
        let cands = vec![ac_cand("AC-BIG", 500.0, 1200.0)];
        let mut d = ap_demand(50);
        let msg = ensure_wireless_controller(&mut d, &cands).unwrap();
        assert!(msg.contains("200") && msg.contains("150") && msg.contains("100"), "三档阈值要说清：{msg}");
        assert!(msg.contains("网关内置 AC") && msg.contains("路由模式"), "要说清谁在管：{msg}");
        assert_eq!(d.lines.len(), 1, "未达最低档阈值不单独配");
    }

    #[test]
    fn no_controller_can_hold_the_aps_is_a_stated_negative_deviation() {
        let cands = vec![ac_cand("AC-SMALL", 100.0, 200.0)];
        let mut d = ap_demand(400);
        let msg = ensure_wireless_controller(&mut d, &cands).unwrap();
        assert!(msg.contains("负偏离"), "{msg}");
        assert!(msg.contains("200"), "要把库里最大能管多少说出来：{msg}");
        assert_eq!(d.lines.len(), 1, "管不下就不许塞一台凑数");
    }

    #[test]
    fn a_controller_the_customer_wrote_is_left_alone() {
        let cands = vec![ac_cand("AC-BIG", 500.0, 1200.0)];
        let mut d = ap_demand(400);
        d.lines.push(LineSpec {
           auto_added: false,
            label: "无线控制器".into(),
            class: Some("ac".into()),
            qty: 1,
            hard: vec![],
            expect: vec![],
            models: vec![],
            need_poe_budget: false,
            layer: None,
        });
        // round 323：客户写的那行不再「原样放过」——它一条容量要求都没有，
        // 引擎会按成本挑最便宜那台（很可能官网连「能管多少台」都没登记）。
        // 现在的口径：不另配一台，但把容量要求补到这行上，并说明补了多少台。
        let msg = ensure_wireless_controller(&mut d, &cands).expect("补容量要求要出声");
        assert!(msg.contains("能管多少台"), "{msg}");
        assert_eq!(d.lines.len(), 2, "不许再补一台");
        assert!(
            d.lines[1]
                .hard
                .iter()
                .any(|r| r.slot == "mesh_managed_devices"),
            "容量要求要落在这行上"
        );
    }

    /// round 323：客户点名了控制器、但该机型官网没登记「最大可管理设备数量」时，
    /// 引擎不许默默按成本选它——要把「带不带得动核不了」写出来。
    #[test]
    fn pinned_controller_without_capacity_data_is_flagged() {
        let mut c = cand("AC-NODATA", 300.0, 0.0, 0.0);
        c.cls = Some("ac".into());
        let cands = vec![c];
        let mut d = ap_demand(400);
        d.lines.push(LineSpec {
            auto_added: false,
            label: "无线控制器".into(),
            class: Some("ac".into()),
            qty: 1,
            hard: vec![],
            expect: vec![],
            models: vec!["AC-NODATA".into()],
            need_poe_budget: false,
            layer: None,
        });
        let msg = ensure_wireless_controller(&mut d, &cands).expect("要出声");
        assert!(msg.contains("核不了"), "{msg}");
        assert!(msg.contains("400"), "要把本单 AP 台数说出来：{msg}");
    }

    /// round 329（自查造单 `t329e_two_ac_rows`）：客户写了两行无线控制器时，
    /// 原来直接 return，两行都绕过容量口径——第二行被按成本挑了台没登记容量的机型，
    /// 输出对它一个字不提，方案照样判可交付。
    /// 现在的口径：**每行都按「单独管得起整单」补容量要求**，并保留「合成一行」的提醒。
    #[test]
    fn two_controller_rows_each_get_the_capacity_requirement() {
        let cands = vec![ac_cand("AC-SMALL", 100.0, 200.0), ac_cand("AC-BIG", 500.0, 1200.0)];
        let mut d = ap_demand(400);
        for label in ["无线控制器", "无线控制器2"] {
            d.lines.push(LineSpec {
                auto_added: false,
                label: label.into(),
                class: Some("ac".into()),
                qty: 1,
                hard: vec![],
                expect: vec![],
                models: vec![],
                need_poe_budget: false,
                layer: None,
            });
        }
        let msg = ensure_wireless_controller(&mut d, &cands).expect("两行都要出声");
        assert!(msg.contains("2 行无线控制器"), "要说清写了两行：{msg}");
        for i in [1usize, 2] {
            assert!(
                d.lines[i].hard.iter().any(|r| r.slot == "mesh_managed_devices"),
                "第 {i} 行也要补容量要求，不能只核第一行"
            );
        }
        assert_eq!(d.lines.len(), 3, "客户写的两行原样保留，不许再补一台 AC");
    }

    /// round 329：点名了「库里不是无线控制器」的型号时，原来会归因成
    /// 「这台官网没登记容量」——客户去查官网参数，而该查的是型号有没有写错。
    #[test]
    fn pinned_model_outside_the_controller_pool_says_so() {
        let cands = vec![ac_cand("AC-BIG", 500.0, 1200.0)];
        let mut d = ap_demand(60);
        d.lines.push(LineSpec {
            auto_added: false,
            label: "无线控制器".into(),
            class: Some("ac".into()),
            qty: 1,
            hard: vec![],
            expect: vec![],
            models: vec!["NOT-AN-AC".into()],
            need_poe_budget: false,
            layer: None,
        });
        let msg = ensure_wireless_controller(&mut d, &cands).expect("要出声");
        assert!(msg.contains("不在无线控制器库里"), "{msg}");
        assert!(!msg.contains("没登记"), "不许把「选不出来」说成「没登记参数」：{msg}");
    }

    // D-576：光 AP 能被独立控制器纳管（用户定性；官网只写「可管理 AP/交换/网关全部设备」），
    // 所以光 AP 单同样要配控制器——上一轮「光 AP 不配」的结论已被用户当场推翻。
    // 用户 2026-12-11 拍板：光 AP 单**超过 200 台**才配独立控制器
    //（依据：网关「最大可管理 AP 数(路由模式) 200」）。100~200 台不配，省 4,550。
    #[test]
    fn optical_150_aps_do_not_get_a_controller() {
        let cands = vec![ac_cand("AC-BIG", 500.0, 1200.0)];
        let mut d = dem("office", true);
        d.lines = vec![LineSpec {
           auto_added: false,
            label: "无线覆盖".into(),
            class: Some("optical_ap".into()),
            qty: 150,
            hard: vec![],
            expect: vec![],
            models: vec![],
            need_poe_budget: false,
            layer: None,
        }];
        let msg = ensure_wireless_controller(&mut d, &cands).unwrap();
        // review 288 P1：不许再说「网关自己管得下（官网登记 200）」——那个 200 是一台贵机型的登记值，
        // 本单交付的常是登记 32 台的百元机。只能说「按用户口径不配 + 本机口径未入库、现场确认」。
        assert!(msg.contains("整网口径、不是本机型号口径"), "{msg}");
        assert!(!msg.contains("网关自己管得下"), "不许把 200 说成网关能力：{msg}");
        assert_eq!(d.lines.len(), 1, "200 台以内不自动塞控制器");
    }

    #[test]
    fn optical_aps_also_get_a_controller_with_capacity() {
        let cands = vec![ac_cand("AC-BIG", 500.0, 1200.0)];
        let mut d = dem("office", true);
        d.lines = vec![LineSpec {
           auto_added: false,
            label: "无线覆盖".into(),
            class: Some("optical_ap".into()),
            qty: 400,
            hard: vec![],
            expect: vec![],
            models: vec![],
            need_poe_budget: false,
            layer: None,
        }];
        let msg = ensure_wireless_controller(&mut d, &cands).unwrap();
        assert!(msg.contains("400 台 AP"), "{msg}");
        assert_eq!(d.lines.len(), 2, "光 AP 单也要一行控制器");
        assert_eq!(d.lines[1].models, vec!["AC-BIG".to_string()]);
    }

    // D-859：未达阈值的披露必须说清「网关内置 AC 要满足路由模式可管理 AP 数」，不能再写“官网没登记”。
    #[test]
    fn small_plan_names_gateway_ac_rule_and_alternative_price() {
        let cands = vec![ac_cand("AC-BIG", 500.0, 1200.0)];
        let mut d = ap_demand(50);
        let msg = ensure_wireless_controller(&mut d, &cands).unwrap();
        assert!(msg.contains("路由模式"), "{msg}");
        assert!(msg.contains("500"), "要把另配多少钱说出来：{msg}");
        assert!(!msg.contains("没登记"), "能力表已入路由模式可管理 AP 数：{msg}");
    }

    #[test]
    fn independent_ac_thresholds_match_tier_rule() {
        assert_eq!(independent_ac_threshold(Tier::Economy), 200);
        assert_eq!(independent_ac_threshold(Tier::Balanced), 150);
        assert_eq!(independent_ac_threshold(Tier::Performance), 100);
    }

    #[test]
    fn gateway_ap_manage_counts_follow_route_and_nbr_formula() {
        let mut eg = cand("EG", 100.0, 0.0, 0.0);
        eg.supply.insert("ac_route_aps".into(), 150.0);
        assert!(gateway_ap_manage_ok(&eg, 150, 0));
        assert!(!gateway_ap_manage_ok(&eg, 151, 0));
        let mut nbr = cand("NBR", 100.0, 0.0, 0.0);
        nbr.supply.insert("ac_wall_aps".into(), 32.0);
        nbr.supply.insert("ac_normal_aps".into(), 16.0);
        assert!(gateway_ap_manage_ok(&nbr, 32, 0), "仅墙面 AP ≤ 32");
        assert!(!gateway_ap_manage_ok(&nbr, 33, 0));
        assert!(gateway_ap_manage_ok(&nbr, 0, 16), "仅普通 AP ≤ 16");
        assert!(!gateway_ap_manage_ok(&nbr, 0, 17));
        assert!(gateway_ap_manage_ok(&nbr, 16, 8), "混管：16*0.5+8≤16");
        assert!(!gateway_ap_manage_ok(&nbr, 16, 9));
        let bare = cand("NO-DATA", 100.0, 0.0, 0.0);
        assert!(!gateway_ap_manage_ok(&bare, 1, 0), "未登记管理数不得当能管");
    }

    // review 281 挂账（277 P2）：无线单没写接入交换机时，上联没账要说出来
    #[test]
    fn wireless_only_plan_admits_the_uplink_was_not_modelled() {
        let mut d = dem("office", false);
        d.lines = vec![LineSpec {
           auto_added: false,
            label: "无线覆盖".into(),
            class: Some("ap".into()),
            qty: 6,
            hard: vec![],
            expect: vec![],
            models: vec![],
            need_poe_budget: false,
            layer: None,
        }];
        let msg = note_wireless_uplink_unmodelled(&d).unwrap();
        assert!(msg.contains("6 台 AP") && msg.contains("怎么上联没算"), "{msg}");
        // 写了接入交换机的单不该出这句
        d.lines.push(LineSpec {
           auto_added: false,
            label: "接入".into(),
            class: Some("switch".into()),
            qty: 1,
            hard: vec![],
            expect: vec![],
            models: vec![],
            need_poe_budget: false,
            layer: None,
        });
        assert!(note_wireless_uplink_unmodelled(&d).is_none());
    }

    // round 526（D-663）：有线层一条要求都没写，点名说出来
    #[test]
    fn wired_layer_without_any_requirement_is_named() {
        let mut d = dem("office", false);
        d.lines = vec![LineSpec {
            auto_added: false,
            label: "弱电交换机".into(),
            class: Some("switch".into()),
            qty: 1,
            hard: vec![],
            expect: vec![],
            models: vec![],
            need_poe_budget: false,
            layer: None,
        }];
        let msg = note_wired_layer_without_requirement(&d).expect("要出声");
        assert!(msg.contains("弱电交换机（1 台）") && msg.contains("不校验口数"), "{msg}");
        // 写了端口要求就不再说
        d.lines[0].hard = vec![Requirement {
            slot: "copper_ports".into(),
            kind: Kind::AtLeast(24.0),
        }];
        assert!(note_wired_layer_without_requirement(&d).is_none());
        // 网关 / AP 由别的提示管，不在这里重复
        d.lines[0].class = Some("gateway".into());
        d.lines[0].hard.clear();
        assert!(note_wired_layer_without_requirement(&d).is_none());
    }

    // round 525（D-661）：AP 层没写无线指标，选型只在价格上比，必须出声
    #[test]
    fn ap_line_without_wireless_spec_says_selection_is_price_only() {
        let mut d = dem("office", false);
        d.lines = vec![LineSpec {
            auto_added: false,
            label: "6 台 AP".into(),
            class: Some("ap".into()),
            qty: 6,
            hard: vec![],
            expect: vec![],
            models: vec![],
            need_poe_budget: false,
            layer: None,
        }];
        let msg = note_ap_without_wireless_spec(&d).expect("要出声");
        assert!(
            msg.contains("6 台 AP") && msg.contains("不校验制式") && msg.contains("Wi-Fi 6"),
            "{msg}"
        );
        // 写了制式 / 速率就不该再说「没写无线指标」
        d.lines[0].hard = vec![Requirement {
            slot: "wifi_rate_mbps".into(),
            kind: Kind::AtLeast(1200.0),
        }];
        assert!(note_ap_without_wireless_spec(&d).is_none());
        // 没有 AP 层的单也不出这句
        d.lines[0].class = Some("switch".into());
        assert!(note_ap_without_wireless_spec(&d).is_none());
    }

    // review 281 必修②：点名的机型正好是被规则踢掉的家用路由，要说「它在库、按口径不承接」
    #[test]
    fn naming_a_home_router_says_excluded_not_missing() {
        let mut d = dem("office", false);
        let mut l = gw_line(1);
        l.models = vec!["HOME-A1".into()];
        d.lines = vec![l];
        let mut c = vec![gw("HOME-A1"), gw("BIZ-B1")];
        let msgs = filter_home_routers_with(&mut c, &d, &["HOME-".into()]);
        assert!(
            msgs.iter().any(|m| m.contains("你点名的 HOME-A1") && m.contains("不是缺货")),
            "{msgs:?}"
        );
        assert!(
            msgs.iter().any(|m| m.contains("商用网关")),
            "要给出可行出路：{msgs:?}"
        );
    }

    // round 548（T28 P3-545-1）：同名层要能分得开
    #[test]
    fn duplicate_layer_labels_get_an_index_only_when_needed() {
        // 只有一层叫「无线AP」→ 不加序号（免得每句都拖「（第 1 层）」）
        assert_eq!(dup_layer_tags(["无线AP"].into_iter()), vec![None]);
        // 两层同名 → 第 1 / 第 2
        assert_eq!(
            dup_layer_tags(["无线AP", "无线AP"].into_iter()),
            vec![Some("（第 1 层）".to_string()), Some("（第 2 层）".to_string())]
        );
        // 括号里的补充说明不参与比较：短名相同就算同名
        assert_eq!(
            dup_layer_tags(["无线AP（楼里）", "无线AP（厂房）"].into_iter()),
            vec![Some("（第 1 层）".to_string()), Some("（第 2 层）".to_string())]
        );
        // 名字本来就不同 → 都加
        assert_eq!(
            dup_layer_tags(["无线AP", "交换机"].into_iter()),
            vec![None, None]
        );
    }

    // D-575：终端数进硬门槛（只在需求写了 terminals 时）
    fn gw_line(qty: u32) -> LineSpec {
        LineSpec {
           auto_added: false,
            label: "出口网关".into(),
            class: Some("gateway".into()),
            qty,
            hard: vec![],
            expect: vec![],
            models: vec![],
            need_poe_budget: false,
            layer: None,
        }
    }

    #[test]
    fn terminals_become_a_hard_requirement_on_the_gateway_only() {
        let mut d = dem("office", false);
        d.lines = vec![gw_line(1), line8()];
        d.ctx.insert("terminals".into(), "400".into());
        let msg = apply_terminal_capacity(&mut d, None);
        assert!(msg.unwrap().contains("400"));
        assert_eq!(d.lines[0].hard.len(), 1);
        assert_eq!(d.lines[0].hard[0].slot, "client_capacity");
        assert!(d.lines[1].hard.iter().all(|r| r.slot != "client_capacity"), "交换机不按带机量判");
    }

    #[test]
    fn no_terminals_means_no_capacity_gate() {
        let mut d = dem("office", false);
        d.lines = vec![gw_line(1)];
        assert!(apply_terminal_capacity(&mut d, None).is_none());
        assert!(d.lines[0].hard.is_empty());
    }

    #[test]
    fn terminal_gate_is_not_added_twice() {
        let mut d = dem("office", false);
        d.lines = vec![gw_line(1)];
        d.ctx.insert("terminals".into(), "50".into());
        apply_terminal_capacity(&mut d, None);
        apply_terminal_capacity(&mut d, None);
        assert_eq!(d.lines[0].hard.len(), 1);
    }

    #[test]
    fn ap_units_derive_terminal_capacity_when_terminals_missing() {
        let mut d = dem("hotel", false);
        d.lines = vec![
            gw_line(1),
            LineSpec {
                auto_added: false,
                label: "无线覆盖".into(),
                class: Some("ap".into()),
                qty: 126,
                hard: vec![],
                expect: vec![],
                models: vec![],
                need_poe_budget: false,
                layer: None,
            },
        ];
        let msg = apply_terminal_capacity(&mut d, None).unwrap();
        assert!(msg.contains("3402"), "{msg}");
        assert_eq!(d.lines[0].hard[0].slot, "client_capacity");
        assert_eq!(d.lines[0].hard[0].kind, Kind::AtLeast(3402.0));
    }

    #[test]
    fn panel_ap_uses_tiered_estimate_not_ceiling_rate() {
        let mut d = dem("hotel", false);
        d.lines = vec![
            gw_line(1),
            LineSpec {
                auto_added: false,
                label: "无线覆盖".into(),
                class: Some("ap".into()),
                qty: 126,
                hard: vec![
                    Requirement { slot: "form".into(), kind: Kind::AtLeast(1.0) },
                    Requirement { slot: "form".into(), kind: Kind::AtMost(1.0) },
                ],
                expect: vec![],
                models: vec![],
                need_poe_budget: false,
                layer: None,
            },
        ];
        let msg = apply_terminal_capacity(&mut d, None).unwrap();
        assert!(msg.contains("面板 AP") && msg.contains("252") && msg.contains("5～8"), "{msg}");
        assert_eq!(d.lines[0].hard[0].kind, Kind::AtLeast(252.0), "经济档先按 2 台/AP 做硬门槛");
        assert_eq!(d.ctx.get("panel_ap_units").map(String::as_str), Some("126"));
        assert_eq!(d.ctx.get("panel_gateway_base").map(String::as_str), Some("0"));
    }

    #[test]
    fn home_router_list_parses_prefixes_and_skips_comments() {
        let t = "# 注释\n型号\t依据\nHOME-\t家用\n biz_9 \t小商铺\n";
        assert_eq!(parse_home_router_list(t), vec!["HOME-".to_string(), "BIZ_9".to_string()]);
    }

}

#[cfg(test)]
mod poe_admission_tests {
    use super::*;
    use ictwb_schema::Grade;

    fn cand(sku: &str, poe: bool, budget: Option<f64>) -> Cand {
        let mut supply = Supply::new();
        if poe {
            supply.insert("poe".into(), 1.0);
        }
        if let Some(b) = budget {
            supply.insert("poe_budget_w".into(), b);
        }
        // 门禁看的是 facts 不是 supply（只塞 supply 会判成「有值但无证据」）
        let facts: Vec<ictwb_match::Fact> = supply
            .iter()
            .map(|(slot, v)| ictwb_match::Fact {
                slot: slot.clone(),
                value: Some(*v),
                tier: None,
                grade: to_evidence(ictwb_schema::Grade::E1),
                manual_entry: false,
                verified: true,
            })
            .collect();
        Cand {
            sku: sku.into(),
            
            series: None,
cls: Some("switch".into()),
            price: 1000.0,
            cost: 800.0,
            grade: Grade::E1,
            supply,
            facts,
            assembly: None,
            over: Vec::new(),
            no_engine: false, gateway_model: None, gateway_lock: None,

        }
    }

    /// D-538（用户 2026-12-09 拍板「直接淘汰，不进方案」）：
    /// 整单要 PoE 时，「会 PoE 但没写总功率」的机型不得进候选——
    /// 它一旦被选中，整网供电账只能判 POWER_UNKNOWN。
    #[test]
    fn poe_without_budget_is_dropped_when_network_needs_poe() {
        let line = LineSpec {
           auto_added: false,
            label: "接入".into(),
            class: Some("switch".into()),
            qty: 1,
            hard: vec![Requirement { slot: "poe".into(), kind: Kind::Present }],
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: true,

            layer: None,
        };
        let ok = cand("HAS-BUDGET", true, Some(400.0));
        let missing = cand("NO-BUDGET", true, None);
        let no_poe = cand("NO-POE", false, None);
        let t = triage(&line, &[ok, missing, no_poe]);
        let kept: Vec<&str> = t.ok.iter().map(|c| c.sku.as_str()).collect();
        assert!(kept.contains(&"HAS-BUDGET"), "有预算的必须留");
        assert!(!kept.contains(&"NO-BUDGET"), "有 PoE 没预算的必须淘汰");
        assert!(!kept.contains(&"NO-POE"), "根本不会 PoE 的也满足不了 poe 约束");
        assert!(t.blocked >= 1, "缺预算被淘汰要计数，实际 {}", t.blocked);
        // 剩下的候选只能是有预算那台
        assert_eq!(kept, vec!["HAS-BUDGET"]);
    }

    fn ap(sku: &str, poe_in: Option<f64>, max_w: Option<f64>) -> Cand {
        let mut supply = Supply::new();
        if let Some(w) = poe_in {
            supply.insert("poe_in_w".into(), w);
        }
        if let Some(w) = max_w {
            supply.insert("power_max_w".into(), w);
        }
        let facts: Vec<ictwb_match::Fact> = supply
            .iter()
            .map(|(slot, v)| ictwb_match::Fact {
                slot: slot.clone(),
                value: Some(*v),
                tier: None,
                grade: to_evidence(ictwb_schema::Grade::E1),
                manual_entry: false,
                verified: true,
            })
            .collect();
        Cand {
            sku: sku.into(),
            
            series: None,
cls: Some("ap".into()),
            price: 700.0,
            cost: 300.0,
            grade: Grade::E1,
            supply,
            facts,
            assembly: None,
            over: Vec::new(),
            no_engine: false, gateway_model: None, gateway_lock: None,
        }
    }

    /// D-541（用户 2026-12-09 口头纠正「AP 不会缺受电功率，没有这个参数就看整机最大功耗，
    /// 同义不同名」）：只有整机最大功耗、没有受电标准换算值的 AP **不许淘汰**。
    /// 实测依据：33 台 AP 里 5 台如此，官网都写了「整机最大功耗」（12.95 / 12 / 18 / 18 / 7.5W）。
    #[test]
    fn ap_with_max_power_instead_of_poe_in_is_kept() {
        // AP 层不写「poe present」——那是交换机的供电能力约束；AP 这边只要求整单要 PoE
        let line = LineSpec {
           auto_added: false,
            label: "无线".into(),
            class: Some("ap".into()),
            qty: 1,
            hard: Vec::new(),
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: true,

            layer: None,
        };
        let max_only = ap("MAX-ONLY", None, Some(18.0));
        let both_none = ap("KNOW-NOTHING", None, None);
        let t = triage(&line, &[max_only, both_none]);
        let kept: Vec<&str> = t.ok.iter().map(|c| c.sku.as_str()).collect();
        assert!(kept.contains(&"MAX-ONLY"), "整机最大功耗就是受电功率，不许淘汰");
        assert!(!kept.contains(&"KNOW-NOTHING"), "两者都取不到才是真不知道，这时才淘汰");
        // 取到的值要能被受电功率函数读到（预算计算走的就是它）
        assert_eq!(pd_watts(&t.ok[0].supply), Some(18.0));
    }

    /// D-545：族判据的**证据面**——系列列写「SMB交换机产品」、但官网写着分光端口的，
    /// 照样判光族。round 190 的实机反例：一台 PON 局端（OLT）系列列写的是交换机产品、
    /// 品类被判机框，官网写 8 个千兆分光口 + 8 个 2.5G 分光口，只在「核心机框要 8 个万兆光口」
    /// 的单子里被选中过——当时挡住它的是品类，不是族。
    #[test]
    fn olt_is_optical_by_evidence_even_if_series_says_switch() {
        let mut supply = Supply::new();
        supply.insert("pon_split_ports".into(), 16.0);
        let c = Cand {
            sku: "OLT-LOOKALIKE".into(),
            series: Some("普通交换机产品".into()),
            cls: Some("chassis".into()),
            price: 12297.0,
            cost: 4211.0,
            grade: Grade::E1,
            supply,
            facts: Vec::new(),
            assembly: None,
            over: Vec::new(),
            no_engine: false, gateway_model: None, gateway_lock: None,
        };
        assert!(c.is_optical(), "有分光端口就是 PON 局端，系列列写什么都改不了事实");

        // 反例：普通交换机不该被判光族
        let plain = Cand {
            sku: "PLAIN-SW".into(),
            series: Some("普通交换机产品".into()),
            cls: Some("switch".into()),
            price: 8000.0,
            cost: 1598.0,
            grade: Grade::E1,
            supply: Supply::new(),
            facts: Vec::new(),
            assembly: None,
            over: Vec::new(),
            no_engine: false, gateway_model: None, gateway_lock: None,
        };
        assert!(!plain.is_optical(), "没有任何 PON 证据的以太网交换机不许被判光族");
    }

    /// D-545（round 189 P1-2 的收口）：上联是分光口但**有 PoE 受电口**的双模 AP
    /// 不判死——它光纤能上、网线也能上，挂在 PoE 交换机下是合法接法。
    #[test]
    fn dual_mode_ap_with_poe_in_ports_is_not_killed() {
        let line = LineSpec {
           auto_added: false,
            label: "无线".into(),
            class: Some("ap".into()),
            qty: 1,
            hard: Vec::new(),
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: true,

            layer: None,
        };
        let mut dual = ap("DUAL-MODE", Some(15.4), Some(12.95));
        dual.supply.insert("uplink_split".into(), 1.0);
        dual.supply.insert("poe_in_ports".into(), 1.0);
        let mut pure = ap("FIBER-ONLY", None, Some(18.0));
        pure.supply.insert("uplink_split".into(), 1.0);
        // 纯光 AP 没有 PoE 受电口（字段缺失）

        let t = triage(&line, &[dual, pure]);
        let kept: Vec<&str> = t.ok.iter().map(|c| c.sku.as_str()).collect();
        assert!(kept.contains(&"DUAL-MODE"), "有 PoE 受电口的双模 AP 不许误杀");
        assert!(!kept.contains(&"FIBER-ONLY"), "纯光 AP（无受电口）仍要判死");
    }

    /// D-544（用户 2026-12-09：「以太网配单默认不兼容、不使用易光产品」）：
    /// 族判据只认报价单「产品系列」列，不许按型号名猜（型号名类推已被第 14 轮否过）。
    #[test]
    fn optical_family_is_judged_by_series_only() {
        assert!(is_optical_family("SMB易光产品"));
        assert!(is_optical_family("全光线产品"));
        assert!(is_optical_family("PON接入"));
        assert!(!is_optical_family("SMB交换机产品"));
        assert!(!is_optical_family("SMB无线产品"));
        // 型号名里带 APF/NBF 不在本函数管辖范围：判据只看系列，不猜名字
        assert!(!is_optical_family(""));
    }

    /// D-543（用户 2026-12-09：「为什么会使用光 AP？」）：上联是**分光口**的 AP 是 PON 侧光 AP，
    /// 需要分光器/ONU + 本地 DC 电源，不能挂在 PoE 交换机下走网线。
    /// 参数再全也必须判死——这是接法层面不符（第 1 优先级），不是「缺值」。
    /// 实测依据：案例 11 曾把一台「上联 1 x 2.5G/千兆 SC 分光口」的 AP 选进方案。
    #[test]
    fn optical_uplink_ap_is_rejected_even_with_full_power() {
        let line = LineSpec {
           auto_added: false,
            label: "无线".into(),
            class: Some("ap".into()),
            qty: 1,
            hard: Vec::new(),
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: true,

            layer: None,
        };
        let mut fiber = ap("FIBER-AP", Some(15.4), Some(12.95));
        fiber.supply.insert("uplink_split".into(), 1.0);
        let mut copper = ap("COPPER-AP", None, Some(12.95));
        // 铜口机型没有 uplink_split 这个键，也必须是「可留」
        copper.supply.remove("uplink_split");
        let mut copper_false = ap("COPPER-AP-FALSE", None, Some(18.0));
        copper_false.supply.insert("uplink_split".into(), 0.0);

        let t = triage(&line, &[fiber, copper, copper_false]);
        let kept: Vec<&str> = t.ok.iter().map(|c| c.sku.as_str()).collect();
        assert!(!kept.contains(&"FIBER-AP"), "光 AP 不能挂在 PoE 交换机下，必须淘汰");
        assert!(kept.contains(&"COPPER-AP"), "没这个键的按网线 AP 处理，不许误杀");
        assert!(kept.contains(&"COPPER-AP-FALSE"), "明确不是分光口的必须留");
        assert!(t.blocked >= 1, "光 AP 淘汰要计数，实际 {}", t.blocked);
    }

    /// D-543：受电功率**整机最大功耗优先**。`poe_in_w` 是受电标准上限（at=30），
    /// 拿它当需求会把 7.5 W 的 AP 记成 15.4 W，预算系统性虚高。
    #[test]
    fn pd_watts_prefers_max_power_over_standard_cap() {
        let mut a = Supply::new();
        a.insert("poe_in_w".into(), 15.4);
        a.insert("power_max_w".into(), 7.5);
        assert_eq!(pd_watts(&a), Some(7.5), "有整机功耗就用整机功耗，别用标准上限");

        let mut b = Supply::new();
        b.insert("poe_in_w".into(), 30.0);
        assert_eq!(pd_watts(&b), Some(30.0), "没有整机功耗才退到标准上限");

        assert_eq!(pd_watts(&Supply::new()), None, "两者都取不到才是真不知道");
    }

    /// round 322：只要有一行要 PoE，`mark_poe_budget_required` 原来把**所有行**都置真，
    /// D-538 的准入于是拿「必须有 PoE 预算参数」去筛核心 / 汇聚——250 台 AP 的三层单里
    /// 核心只剩 1 台可选（恰好带 PoE），24 个万兆口没了，整单被判接不上。
    /// AP 只挂最靠终端那层：只有它需要 PoE 预算参数，其余交换层一律不置真。
    #[test]
    fn poe_budget_is_required_only_on_the_layer_facing_terminals() {
        let sw = |label: &str, layer: &str| LineSpec {
            auto_added: false,
            label: label.into(),
            class: Some("switch".into()),
            qty: 2,
            hard: vec![Requirement {
                slot: "copper_ports".into(),
                kind: Kind::AtLeast(24.0),
            }],
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: false,
            layer: Some(layer.into()),
        };
        let ap = LineSpec {
            auto_added: false,
            label: "无线AP".into(),
            class: Some("ap".into()),
            qty: 60,
            hard: vec![Requirement {
                slot: "poe".into(),
                kind: Kind::Present,
            }],
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: false,
            layer: None,
        };
        let mut d = Demand {
            title: "t".into(),
            lines: vec![sw("核心", "核心"), sw("汇聚", "汇聚"), sw("接入", "接入"), ap.clone()],
            rules: Vec::new(),
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: false,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
        };
        mark_poe_budget_required(&mut d);
        assert!(d.lines[2].need_poe_budget, "接入层才是插 AP 的那层");
        assert!(!d.lines[0].need_poe_budget, "核心不接终端，不该要 PoE 预算参数");
        assert!(!d.lines[1].need_poe_budget, "汇聚不接终端，不该要 PoE 预算参数");

        // 判不出层位时：按行序取最后一个交换层（离终端最近）
        let mut d2 = Demand {
            title: "t".into(),
            lines: vec![sw("A", ""), sw("B", ""), ap],
            rules: Vec::new(),
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: false,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
        };
        d2.lines[1].layer = None;
        d2.lines[0].layer = None;
        mark_poe_budget_required(&mut d2);
        assert!(d2.lines[1].need_poe_budget && !d2.lines[0].need_poe_budget);
    }

    /// round 188 P2：明确「不带 PoE」的交换机（`poe=0`）不该被 PoE 预算规则误杀——
    /// 判据是「会 PoE 且缺预算」，不是「有这个键且预算为 0」。
    #[test]
    fn non_poe_switch_is_not_killed_by_budget_rule() {
        let line = LineSpec {
           auto_added: false,
            label: "汇聚".into(),
            class: Some("switch".into()),
            qty: 1,
            hard: Vec::new(),
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: true,

            layer: None,
        };
        let mut no_poe = cand("NO-POE-SW", false, None);
        no_poe.supply.insert("poe".into(), 0.0);
        let t = triage(&line, &[no_poe]);
        assert_eq!(t.ok.len(), 1, "明确不带 PoE 的交换机不碰 PoE，不该被预算规则淘汰");
    }
}

/// D-546：全光产品线的两条新逻辑必须有单测 ——
/// 「补两级」与「四级链校验」都是照着用户口径写的，写错不会有别的门禁发现。
#[cfg(test)]
mod optical_line_tests {
    use super::*;

    fn mk(cls: &str, qty: u32) -> LineSpec {
        LineSpec {
           auto_added: false,
            label: cls.into(),
            class: Some(cls.into()),
            qty,
            hard: Vec::new(),
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: false,
            layer: None,
        }
    }

    fn opt_cand(sku: &str, kv: &[(&str, f64)]) -> Cand {
        let mut supply = Supply::new();
        for (k, v) in kv {
            supply.insert((*k).to_string(), *v);
        }
        Cand {
            sku: sku.into(),
            series: None,
            cls: Some("olt".into()),
            price: 1.0,
            cost: 1.0,
            grade: ictwb_schema::Grade::E1,
            supply,
            facts: vec![],
            assembly: None,
            over: Vec::new(),
            no_engine: false, gateway_model: None, gateway_lock: None,
        }
    }

    #[test]
    fn 光口身份分三态_纯以太网卡不许被自适应判假挡掉() {
        // 复用口：官网写自适应=支持
        let adaptive = opt_cand("A", &[("pon_ethernet_adaptive", 1.0), ("fiber_ports", 12.0), ("pon_split_ports", 12.0)]);
        assert_eq!(pon_sfp_role(&adaptive), PonSfpRole::Adaptive);
        // 纯以太网接入卡：48 口千兆 SFP、没有 PON 能力、官网「自适应=不支持」
        // ——它本来就能插普通模块接交换机，不需要自适应，不许判成「不能接下挂」
        let eth_only = opt_cand("B", &[("pon_ethernet_adaptive", 0.0), ("fiber_ports", 48.0)]);
        assert_eq!(pon_sfp_role(&eth_only), PonSfpRole::EthernetOnly);
        // 只有分光口、没有自适应：不能当以太网口
        let pon_only = opt_cand("C", &[("fiber_ports", 4.0), ("pon_split_ports", 4.0)]);
        assert_eq!(pon_sfp_role(&pon_only), PonSfpRole::None);
        // D-553：光口全是万兆上联位（2 电口 + 2 万兆上联）——不许说成「本来就是以太网口」
        let uplink_only = opt_cand("C2", &[("copper_ports", 24.0), ("fiber_ports", 2.0), ("fiber_10g_ports", 2.0), ("uplink_sfp_ports", 2.0)]);
        assert_eq!(pon_sfp_role(&uplink_only), PonSfpRole::None);
        // 48 口千兆 SFP + 2 个万兆：千兆多于万兆，这类才是真正的纯以太网接入卡
        let sfp48 = opt_cand("C3", &[("fiber_ports", 48.0), ("fiber_10g_ports", 2.0), ("uplink_sfp_ports", 2.0)]);
        assert_eq!(pon_sfp_role(&sfp48), PonSfpRole::EthernetOnly);
        // 连光口都没有
        let none = opt_cand("D", &[("copper_ports", 24.0)]);
        assert_eq!(pon_sfp_role(&none), PonSfpRole::None);
    }

    #[test]
    fn 上联富余按预留口数算_没有口数就如实说算不出来() {
        let four = opt_cand("E", &[("uplink_sfp_ports", 4.0)]);
        assert_eq!(uplink_spare(&four, 2.0), Some(2.0));
        // 预留比口数还多：富余按 0，不许算成负数
        let two = opt_cand("F", &[("uplink_sfp_ports", 2.0)]);
        assert_eq!(uplink_spare(&two, 3.0), Some(0.0));
        // 机框「根据实际业务卡类型和数量确定个数」→ 抽不到值 = 判不了
        let chassis = opt_cand("G", &[]);
        assert_eq!(uplink_spare(&chassis, 2.0), None);
    }

    #[test]
    fn 机框判据只看板卡边数_单条边不许把盒式机剔掉() {
        // D-553：两个方向都要挡住——漏剔是空壳价，误杀是这层贵 8.7%
        let boxy = opt_cand("BOX", &[("card_slots", 1.0)]);
        let one = [crate::assemble::Edge::with_kind("B1", "BOX", "fits_chassis", "board")];
        assert!(!is_chassis_form(&boxy, &one), "盒式机加了 1 个扩展槽 + 1 条边，不许判成机框");
        let two = [
            crate::assemble::Edge::with_kind("B1", "BOX", "fits_chassis", "board"),
            crate::assemble::Edge::with_kind("B2", "BOX", "fits_chassis", "board"),
        ];
        assert!(is_chassis_form(&boxy, &two));
        // 槽位没采到（官网漏「模块插槽」）但有多张卡能插：仍是机框，不许放行成空壳
        let no_slot = opt_cand("CHS", &[]);
        let two_for_chs = [
            crate::assemble::Edge::with_kind("B1", "CHS", "fits_chassis", "board"),
            crate::assemble::Edge::with_kind("B2", "CHS", "fits_chassis", "board"),
        ];
        assert!(is_chassis_form(&no_slot, &two_for_chs));
        // 方向写反的边（child 是自己、parent 才是机箱）不算
        let wrong_dir = [
            crate::assemble::Edge::with_kind("BOX", "X", "fits_chassis", "board"),
            crate::assemble::Edge::with_kind("BOX", "Y", "fits_chassis", "board"),
        ];
        assert!(!is_chassis_form(&boxy, &wrong_dir));
    }

    fn splitter_cand(downlink: f64) -> Cand {
        let mut supply = Supply::new();
        supply.insert("splitter_downlink_ports".into(), downlink);
        Cand {
            sku: "SPL".into(),
            // 族判据不在这里测：只用 cls=splitter + 下联口数（门禁禁散落族字面量）
            series: None,
            cls: Some("splitter".into()),
            price: 1000.0,
            cost: 300.0,
            grade: ictwb_schema::Grade::E1,
            supply,
            facts: vec![],
            assembly: None,
            over: Vec::new(),
            no_engine: false, gateway_model: None, gateway_lock: None,
        }
    }

    fn demand(optical: bool, points: u32) -> Demand {
        Demand {
            title: "t".into(),
            rules: Vec::new(),
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: optical,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
            lines: vec![mk("ap", points)],
        }
    }

    #[test]
    fn 全光单补出_olt_与分光器_且_ap_改判光族() {
        let mut d = demand(true, 32);
        let cands = vec![splitter_cand(32.0)];
        let msg = expand_optical(&mut d, &cands).expect("应当展开");
        assert!(msg.contains("OLT"), "{msg}");
        assert_eq!(d.lines.len(), 3, "原 1 层 + OLT + 分光器");
        assert_eq!(d.lines[0].class.as_deref(), Some("olt"));
        assert_eq!(d.lines[1].class.as_deref(), Some("splitter"));
        assert_eq!(d.lines[1].qty, 1, "32 点位 / 32 口 = 1 台");
        assert_eq!(d.lines[2].class.as_deref(), Some("optical_ap"), "AP 必须改判光族");
        // OLT 的分光口要求 = 分光器台数
        let need = d.lines[0]
            .hard
            .iter()
            .find(|r| r.slot == "pon_split_ports")
            .expect("OLT 层必须卡分光口数");
        assert!(matches!(need.kind, Kind::AtLeast(v) if (v - 1.0).abs() < 1e-9));
    }

    #[test]
    fn 六十四点位要两台分光器() {
        let mut d = demand(true, 64);
        let msg = expand_optical(&mut d, &[splitter_cand(32.0)]).unwrap();
        assert_eq!(d.lines[1].qty, 2, "{msg}");
        let need = d.lines[0]
            .hard
            .iter()
            .find(|r| r.slot == "pon_split_ports")
            .unwrap();
        assert!(matches!(need.kind, Kind::AtLeast(v) if (v - 2.0).abs() < 1e-9));
    }

    #[test]
    fn 全光单里的以太网交换机层原样保留() {
        // D-547（用户 2026-12-09 纠正）：全光网**可以**带以太网交换机——
        // 以太网交换机挂在 ONU 电口下是常规接法。expand_optical 只动光那一侧，
        // 不许把 switch 层改掉、删掉或拦掉（v2 曾写反成"全光单不混用以太网交换机"）。
        let mut d = demand(true, 32);
        d.lines.insert(0, mk("switch", 4));
        let msg = expand_optical(&mut d, &[splitter_cand(32.0)]).unwrap();
        assert!(msg.contains("可以"), "{msg}");
        assert_eq!(d.lines[0].class.as_deref(), Some("switch"), "以太网交换机层必须原样保留");
        assert_eq!(d.lines[0].qty, 4);
        assert_eq!(d.lines[1].class.as_deref(), Some("olt"));
        assert_eq!(d.lines[2].class.as_deref(), Some("splitter"));
        assert_eq!(d.lines[3].class.as_deref(), Some("optical_ap"));
    }

    #[test]
    fn 以太网单不展开() {
        let mut d = demand(false, 32);
        assert!(expand_optical(&mut d, &[splitter_cand(32.0)]).is_none());
        assert_eq!(d.lines.len(), 1);
    }

    #[test]
    fn 库里没有分光器下联口就不展开() {
        // 取不到实测值就不瞎配：让需求自己写层，比按型号名猜 32 口可靠
        let mut d = demand(true, 32);
        assert!(expand_optical(&mut d, &[]).is_none());
        assert_eq!(d.lines.len(), 1);
    }

    fn row(cls: &str, qty: u32, slot: &str, v: f64) -> PlanRow {
        let mut supply = Supply::new();
        supply.insert(slot.into(), v);
        PlanRow {
            label: cls.into(),
            layer: None,
            qty,
            sub_to: None,
            auto_added: false,
            cand: Cand {
                sku: format!("{cls}-x"),
                series: None,
                cls: Some(cls.into()),
                price: 1.0,
                cost: 1.0,
                grade: ictwb_schema::Grade::E1,
                supply,
                facts: vec![],
                assembly: None,
                over: Vec::new(),
                no_engine: false, gateway_model: None, gateway_lock: None,
            },
            score: 0.0,
            headroom: None,
            note: None,
        }
    }

    fn set(rows: Vec<PlanRow>) -> PlanSet {
        PlanSet { tier: ictwb_tier::Tier::Economy, rows, missing: Vec::new(), orphans: Vec::new() }
    }

    #[test]
    fn 缺_olt_判不成立() {
        let s = set(vec![row("splitter", 1, "splitter_downlink_ports", 32.0), row("optical_ap", 32, "copper_ports", 1.0)]);
        let v = check_optical_topo(&s);
        assert!(v.iter().any(|x| x.contains("没有 OLT")), "{v:?}");
    }

    #[test]
    fn 分光口不够判不成立() {
        let s = set(vec![
            row("olt", 1, "pon_split_ports", 4.0),
            row("splitter", 8, "splitter_downlink_ports", 16.0),
            row("optical_ap", 32, "copper_ports", 1.0),
        ]);
        let v = check_optical_topo(&s);
        assert!(v.iter().any(|x| x.contains("分光口不够")), "{v:?}");
    }

    #[test]
    fn 下联口不够判不成立() {
        let s = set(vec![
            row("olt", 1, "pon_split_ports", 16.0),
            row("splitter", 1, "splitter_downlink_ports", 16.0),
            row("optical_ap", 32, "copper_ports", 1.0),
        ]);
        let v = check_optical_topo(&s);
        assert!(v.iter().any(|x| x.contains("下联口不够")), "{v:?}");
    }

    #[test]
    fn 四级链接得上就通过() {
        let s = set(vec![
            row("olt", 1, "pon_split_ports", 4.0),
            row("splitter", 2, "splitter_downlink_ports", 16.0),
            row("optical_ap", 32, "copper_ports", 1.0),
        ]);
        assert!(check_optical_topo(&s).is_empty());
    }

    /// D-549：全光单默认全用易光。便宜不是换以太网的理由。
    /// 判据用证据面（光口上联 / 分光口数）标族，不在测试里写产品线字面量。
    fn fam_cand(sku: &str, cls: &str, cost: f64, optical: bool, slot: &str) -> Cand {
        let mut supply = Supply::new();
        if optical {
            supply.insert(slot.into(), 1.0);
        }
        Cand {
            sku: sku.into(),
            series: None,
            cls: Some(cls.into()),
            price: cost * 2.0,
            cost,
            grade: ictwb_schema::Grade::E1,
            supply,
            facts: vec![],
            assembly: None,
            over: Vec::new(),
            no_engine: false, gateway_model: None, gateway_lock: None,
        }
    }

    #[test]
    fn 全光单接入层选易光不选更便宜的以太网() {
        let line = mk("switch", 2);
        let onu = fam_cand("OPT-NODE", "onu", 877.0, true, "uplink_split");
        let eth = fam_cand("ETH-SW", "switch", 231.0, false, "uplink_split");
        let mut ts = vec![triage(&line, &[onu, eth])];
        assert_eq!(ts[0].ok.len(), 2, "前提：两台都过硬约束，差别只在族");
        let notes = apply_optical_preference(&mut ts, std::slice::from_ref(&line), &[false]);
        assert_eq!(ts[0].ok.len(), 1, "易光有货时，非易光候选不参与选型");
        assert_eq!(ts[0].ok[0].sku, "OPT-NODE", "成本贵 3 倍也必须选易光");
        assert!(notes.is_empty(), "正常选到易光不该有提示");
    }

    #[test]
    fn 易光没有可满足机型时回退以太网并说出来() {
        let line = mk("switch", 2);
        let eth = fam_cand("ETH-SW", "switch", 231.0, false, "uplink_split");
        let mut ts = vec![triage(&line, &[eth])];
        let notes = apply_optical_preference(&mut ts, std::slice::from_ref(&line), &[false]);
        assert_eq!(ts[0].ok.len(), 1, "回退是允许的，方案不能因此变成不可交付");
        assert!(notes.iter().any(|n| n.contains("易光没有能满足")), "{notes:?}");
    }

    #[test]
    fn onu_只能顶最后一层接入_不许顶汇聚核心() {
        let mk = |cls: &str, label: &str| LineSpec {
           auto_added: false,
            label: label.into(),
            class: Some(cls.into()),
            hard: vec![],
            qty: 1,
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: false,
            layer: None,
        };
        // 汇聚（前面）+ 接入（后面）+ OLT + 分光器：汇聚那层不许 ONU 顶
        let lines = vec![
            mk("switch", "汇聚"),
            mk("switch", "接入"),
            mk("olt", "OLT"),
            mk("splitter", "分光器"),
        ];
        assert!(!onu_may_fill_switch(&lines[0], 0, &lines), "后面还有交换层，汇聚不许 ONU 顶");
        assert!(onu_may_fill_switch(&lines[1], 1, &lines), "最后一层且写明接入，可以 ONU 顶");

        // 客户把「接入」写在「汇聚」前面（真实需求里随手写）：
        // 末层是汇聚、首层是接入——两层都不许 ONU 顶，否则拓扑会整条反转。
        let reversed = vec![
            mk("switch", "接入"),
            mk("switch", "汇聚"),
            mk("olt", "OLT"),
            mk("splitter", "分光器"),
        ];
        // round 211 复审：行序不再影响判定——接入写在前面也还是接入层，
        // 物理上它就在最下面（上面才是汇聚），ONU 顶它是对的。
        assert!(
            onu_may_fill_switch(&reversed[0], 0, &reversed),
            "接入层不因行序靠前就失去资格"
        );
        assert!(!onu_may_fill_switch(&reversed[1], 1, &reversed), "汇聚层永远不许 ONU 顶");

        // 没有 OLT / 分光器：ONU 无上联，任何层都不许
        let bare = vec![mk("switch", "接入")];
        assert!(!onu_may_fill_switch(&bare[0], 0, &bare));

        // 最后一层但要求独立光口台数：ONU 的光口是 SFP/PON 复用口，不算以太网上联
        let mut uplink = mk("switch", "接入");
        uplink.hard.push(ictwb_match::Requirement {
            slot: "fiber_10g_ports".into(),
            kind: Kind::AtLeast(2.0),
        });
        let lines2 = vec![uplink, mk("olt", "OLT"), mk("splitter", "分光器")];
        assert!(!onu_may_fill_switch(&lines2[0], 0, &lines2));

        // 不是 switch 层就别管（OLT / AP 层原样）
        let lines3 = vec![mk("olt", "OLT"), mk("switch", "接入"), mk("splitter", "分光器")];
        assert!(onu_may_fill_switch(&lines3[0], 0, &lines3));
    }

    #[test]
    fn 层位字段压过名字里的瞎写() {
        let mk = |cls: &str, label: &str, layer: Option<&str>| LineSpec {
           auto_added: false,
            label: label.into(),
            class: Some(cls.into()),
            hard: vec![],
            qty: 1,
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: false,
            layer: layer.map(|x| x.to_string()),
        };
        let olt = || vec![mk("olt", "OLT", None), mk("splitter", "分光器", None)];

        // round 210 审查：声明与名字打架时**取更保守的那档**。
        // 客户把汇聚层误写成 layer=接入 时以前会放 ONU 上来、还一句提示都没有——现在拦住。
        let mut lines = vec![mk("switch", "汇聚", Some("接入"))];
        lines.extend(olt());
        assert!(
            !onu_may_fill_switch(&lines[0], 0, &lines),
            "声明与名字矛盾，按汇聚算，不许 ONU 顶"
        );
        assert!(
            onu_fill_block_reason(&lines[0], 0, &lines)
                .unwrap_or("")
                .contains("汇聚"),
            "提示必须点名是汇聚层，不能说「下面还有交换层」"
        );

        // 否定写法（非接入）不许反过来当接入放行
        let mut lines = vec![mk("switch", "接入", Some("非接入"))];
        lines.extend(olt());
        assert!(!onu_may_fill_switch(&lines[0], 0, &lines), "「非接入」不许判成接入");

        // 写了层位但认不出（IDC / 三层 / edge-uplink）：保守拦，不静默放宽
        let mut lines = vec![mk("switch", "接入交换机", Some("IDC 三层"))];
        lines.extend(olt());
        assert!(!onu_may_fill_switch(&lines[0], 0, &lines), "认不出层位就不许 ONU 顶");

        // 反过来：名字写着「接入」但层位标的是汇聚 → 宁可信层位，禁
        let mut lines = vec![mk("switch", "接入", Some("汇聚"))];
        lines.extend(olt());
        assert!(
            !onu_may_fill_switch(&lines[0], 0, &lines),
            "层位标汇聚，名字带接入也不许 ONU 顶"
        );

        // 英文/大小写也认
        let mut lines = vec![mk("switch", "Floor-A", Some("Access Layer"))];
        lines.extend(olt());
        assert!(onu_may_fill_switch(&lines[0], 0, &lines));

        // 写了层位=接入，但后面还有交换层：仍然不许（不能给下游交换机以太上联）
        let mut lines = vec![mk("switch", "接入A", Some("接入")), mk("switch", "接入B", Some("接入"))];
        lines.extend(olt());
        assert!(
            !onu_may_fill_switch(&lines[0], 0, &lines),
            "接入层后面还有交换机，ONU 顶不住"
        );

        // 认不出的层位词 → 当作没写，回落老的按名字猜
        let mut lines = vec![mk("switch", "汇聚", Some("第二机房"))];
        lines.extend(olt());
        assert!(!onu_may_fill_switch(&lines[0], 0, &lines), "认不出就按名字猜，还是禁");
    }

    #[test]
    fn 行序不影响层位判定() {
        let mk = |cls: &str, label: &str, layer: Option<&str>| LineSpec {
           auto_added: false,
            label: label.into(),
            class: Some(cls.into()),
            hard: vec![],
            qty: 1,
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: false,
            layer: layer.map(|x| x.to_string()),
        };
        let olt = || vec![mk("olt", "OLT", None), mk("splitter", "分光器", None)];
        let mut a = vec![mk("switch", "接入", None), mk("switch", "汇聚", None)];
        a.extend(olt());
        let mut b = vec![mk("switch", "汇聚", None), mk("switch", "接入", None)];
        b.extend(olt());
        // 两种写法：接入都能顶、汇聚都不能顶——同一份物理需求必须给同一个答案
        let (ai, bi) = (0usize, 1usize);
        assert!(onu_may_fill_switch(&a[ai], ai, &a), "写法 A：接入层可以顶");
        assert!(!onu_may_fill_switch(&a[1], 1, &a), "写法 A：汇聚层不许顶");
        assert!(onu_may_fill_switch(&b[bi], bi, &b), "写法 B：接入层可以顶");
        assert!(!onu_may_fill_switch(&b[0], 0, &b), "写法 B：汇聚层不许顶");
    }

    #[test]
    fn 层位与名字打架时提示说清哪边赢了() {
        let mk = |cls: &str, label: &str, layer: Option<&str>| LineSpec {
           auto_added: false,
            label: label.into(),
            class: Some(cls.into()),
            hard: vec![],
            qty: 1,
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: false,
            layer: layer.map(|x| x.to_string()),
        };
        let lines = vec![
            mk("switch", "汇聚交换机", Some("接入")),
            mk("olt", "OLT", None),
            mk("splitter", "分光器", None),
        ];
        let why = onu_fill_block_reason(&lines[0], 0, &lines).unwrap_or("");
        assert!(why.contains("层位写的是接入") && why.contains("名字写的是汇聚"), "{why}");
    }

    #[test]
    fn 网关这一级不许易光整机顶替() {
        let line = mk("gateway", 1);
        let pon_gw = fam_cand("PON-BOX", "gateway", 500.0, true, "pon_split_ports");
        let eth_gw = fam_cand("ETH-GW", "gateway", 900.0, false, "pon_split_ports");
        let mut ts = vec![triage(&line, &[pon_gw, eth_gw])];
        apply_optical_preference(&mut ts, std::slice::from_ref(&line), &[false]);
        assert_eq!(ts[0].ok.len(), 1);
        assert_eq!(ts[0].ok[0].sku, "ETH-GW", "路由器这一级是普通以太网设备的位置");
    }

    #[test]
    fn 等价品类只认两条且只对光族开口() {
        assert!(family_cls_equivalent("switch", "onu"), "ONU 就是全光网的接入设备");
        assert!(family_cls_equivalent("ap", "optical_ap"));
        assert!(!family_cls_equivalent("onu", "switch"), "反向不认，避免语义被反过来用");
        assert!(!family_cls_equivalent("switch", "optical_ap"), "光 AP 不是交换机");
        assert!(!family_cls_equivalent("gateway", "olt"));
    }
}

/// D-554：PON 容量三档的判据（round 196 审查 Q1）。单独成模块，避免再往 3 千行的
/// `optical_line_tests` 里塞——那块的构造器都是 OLT 口径，这里要分角色造。
#[cfg(test)]
mod onu_capacity_tests {
    use super::*;

    fn cand(cls: &str, sku: &str, kv: &[(&str, f64)]) -> Cand {
        let mut supply = Supply::new();
        for (k, v) in kv {
            supply.insert((*k).to_string(), *v);
        }
        Cand {
            sku: sku.into(),
            series: None,
            cls: Some(cls.into()),
            price: 1.0,
            cost: 1.0,
            grade: ictwb_schema::Grade::E1,
            supply,
            facts: vec![],
            assembly: None,
            over: Vec::new(),
            no_engine: false, gateway_model: None, gateway_lock: None,
        }
    }

    fn set(rows: Vec<(Cand, u32)>) -> PlanSet {
        PlanSet {
            tier: Tier::Balanced,
            rows: rows
                .into_iter()
                .map(|(c, q)| PlanRow {
                    label: c.sku.clone(),
                    layer: None,
                    qty: q,
                    cand: c,
                    score: 1.0,
                    headroom: None,
                    note: None,
                    sub_to: None,
                    auto_added: false,
                })
                .collect(),
            missing: vec![],
            orphans: vec![],
        }
    }

    #[test]
    fn 整机容量不够不许静默通过_500点位配400上限的局端要拦() {
        // 官网原文：机框「千兆分光整机ONU接入数 = 400（产品自身能力）」。500 台光 AP 超了。
        let s = set(vec![
            (cand("olt", "OLT-400", &[("pon_split_ports", 16.0), ("onu_access_max", 400.0), ("onu_port_max", 32.0)]), 1),
            (cand("splitter", "SPL-32", &[("splitter_downlink_ports", 32.0)]), 16),
            (cand("optical_ap", "OPT-AP", &[("copper_ports", 1.0)]), 500),
        ]);
        let v = check_optical_topo(&s);
        assert!(
            v.iter().any(|m| m.contains("整机 ONU 接入上限") && m.contains("500")),
            "500 台必须撞整机上限：{v:?}"
        );
        // 388 台没超（400 够），不该报这条
        let s2 = set(vec![
            (cand("olt", "OLT-400", &[("pon_split_ports", 13.0), ("onu_access_max", 400.0), ("onu_port_max", 32.0)]), 1),
            (cand("splitter", "SPL-32", &[("splitter_downlink_ports", 32.0)]), 13),
            (cand("optical_ap", "OPT-AP", &[("copper_ports", 1.0)]), 388),
        ]);
        let v2 = check_optical_topo(&s2);
        assert!(!v2.iter().any(|m| m.contains("整机 ONU 接入上限")), "{v2:?}");
    }

    #[test]
    fn 单口带不动要说清楚_每口35台超过32的口上限() {
        // 分光器下联 64 口（下联够），但每个分光口挂 35 台 ONU，超过官网单口 32 台
        let s = set(vec![
            (cand("olt", "OLT-P32", &[("pon_split_ports", 10.0), ("onu_access_max", 1000.0), ("onu_port_max", 32.0)]), 1),
            (cand("splitter", "SPL-64", &[("splitter_downlink_ports", 64.0)]), 10),
            (cand("optical_ap", "OPT-AP", &[("copper_ports", 1.0)]), 350),
        ]);
        let v = check_optical_topo(&s);
        assert!(
            v.iter().any(|m| m.contains("单口上限") && m.contains("35")),
            "每口 35 台必须撞单口 32 台：{v:?}"
        );
    }

    #[test]
    fn 没有主控方案的机器不许按机框剔出去_否则那一层会凭空少一台() {
        use crate::assemble::Edge;
        // D-555：判据从「class 是不是 chassis/switch/olt」改成「有板可插 + 有主控方案」。
        // 反例就是那台带 2 张扩展卡的防火墙：板卡边有，主控方案没有 → 不可装配 → 保留整机。
        let mut no_engine = std::collections::BTreeSet::new();
        no_engine.insert("BOX-NOENG".to_string());
        let empty = std::collections::BTreeSet::new();
        let edges = vec![
            // 真实方向：fits_chassis 边是「板 → 机框」
            Edge { parent: "CARD-A".into(), child: "BOX-OK".into(), relation: "fits_chassis".into(), part_kind: "board".into() },
            Edge { parent: "CARD-B".into(), child: "BOX-OK".into(), relation: "fits_chassis".into(), part_kind: "board".into() },
            Edge { parent: "BOX-OK".into(), child: "ENG".into(), relation: "engine_for".into(), part_kind: "engine".into() },
            Edge { parent: "CARD-A".into(), child: "BOX-NOENG".into(), relation: "fits_chassis".into(), part_kind: "board".into() },
            Edge { parent: "NSEC-1".into(), child: "FW".into(), relation: "fits_chassis".into(), part_kind: "board".into() },
            Edge { parent: "NSEC-2".into(), child: "FW".into(), relation: "fits_chassis".into(), part_kind: "board".into() },
            // 方向写反的边：把机框当成板，不能因此认为这台机框「有板可插」
            Edge { parent: "BOX-WRONG".into(), child: "CARD-A".into(), relation: "fits_chassis".into(), part_kind: "board".into() },
        ];
        assert!(sku_has_assembly_path(&cand("chassis", "BOX-OK", &[]), &edges, &empty, &empty), "有板 + 有主控边 → 可装配");
        assert!(sku_has_assembly_path(&cand("chassis", "BOX-NOENG", &[]), &edges, &no_engine, &empty), "有板 + 免主控名单 → 可装配");
        assert!(!sku_has_assembly_path(&cand("firewall", "FW", &[]), &edges, &no_engine, &empty), "有板但无主控方案 → 不可装配，保留整机");
        assert!(!sku_has_assembly_path(&cand("chassis", "BOX-WRONG", &[]), &edges, &no_engine, &empty), "方向写反的边不算「有板可插」");
        assert!(!sku_has_assembly_path(&cand("switch", "SW-PLAIN", &[]), &edges, &no_engine, &empty), "没有板卡边 → 不可装配");
    }

    #[test]
    fn 真机框按官网模块插槽判_带扩展槽的整机不算() {
        // D-556：带 1 个扩展槽的整机（防火墙）不能被当成机框剔掉，
        // 这是 D-554 Q2 那个回归的守门条件。
        assert!(is_rigid_chassis(&cand("olt", "BOX-6", &[("card_slots", 6.0)])));
        assert!(is_rigid_chassis(&cand("chassis", "BOX-2", &[("card_slots", 2.0)])));
        assert!(!is_rigid_chassis(&cand("firewall", "FW-1SLOT", &[("card_slots", 1.0)])), "1 个扩展槽不算机框");
        assert!(!is_rigid_chassis(&cand("firewall", "FW-NONE", &[])), "官网没写模块插槽不算机框");
    }

    #[test]
    fn 兼任主控默认不认端口可用_第三列写yes才认() {
        // round 197 回件 Q2：官网只证「能当主控」，没证「兼主控后端口照常转发」。
        // 默认保守，否则 388 点位会少插一块卡、交付一台带不动的机器。
        let text = "model\tsource\tports\nBOX-A\t官网：1个主控引擎插槽\t\nBOX-B\t官网：1个主控引擎插槽\tcarries_business_ports=yes\n";
        let carry = parse_shared_carry(text);
        assert!(!carry.contains("BOX-A"), "没写第三列 = 不认可转发：{carry:?}");
        assert!(carry.contains("BOX-B"), "写了 yes 才认：{carry:?}");
    }

    #[test]
    fn 业务板兼任主控名单要求官网真写着主控槽_否则等于少配一块板() {
        let mut slot_hit = std::collections::BTreeSet::new();
        slot_hit.insert("BOX-A".to_string());
        let text = "model\tsource\nBOX-A\t官网：1个主控引擎插槽（任意业务板可作主控）\nBOX-B\t官网：2个业务板插槽\n";
        let got = effective_shared(text, &slot_hit);
        assert!(got.contains("BOX-A"));
        assert!(!got.contains("BOX-B"), "官网没有主控槽的机型不许进兼任名单：{got:?}");
    }

    // ── D-572：配套网关是容量准入，不是预算让位（round 246-A 判定） ──────────────

    fn olt_cand(sku: &str, cost: f64, own: f64, with_gw: Option<f64>, gw: Option<&str>) -> Cand {
        let mut supply = Supply::new();
        supply.insert("onu_access_max".into(), own);
        supply.insert("pon_split_ports".into(), 48.0);
        if let Some(w) = with_gw {
            supply.insert("onu_access_max_with_gateway".into(), w);
        }
        let mut facts = vec![
            ictwb_match::Fact {
                slot: "onu_access_max".into(),
                value: Some(own),
                tier: None,
                grade: ictwb_evidence::Grade::E1,
                manual_entry: false,
                verified: true,
            },
            // 分光口也要有证据：少了它 triage 会把候选放进 unsure，而 unsure 不算「本单能选出」。
            ictwb_match::Fact {
                slot: "pon_split_ports".into(),
                value: Some(supply.get("pon_split_ports").copied().unwrap_or(0.0)),
                tier: None,
                grade: ictwb_evidence::Grade::E1,
                manual_entry: false,
                verified: true,
            },
        ];
        if let Some(w) = with_gw {
            facts.push(ictwb_match::Fact {
                slot: "onu_access_max_with_gateway".into(),
                value: Some(w),
                tier: None,
                grade: ictwb_evidence::Grade::E1,
                manual_entry: false,
                verified: true,
            });
        }
        Cand {
            sku: sku.into(),
            series: None,
            cls: Some("olt".into()),
            price: cost * 2.0,
            cost,
            grade: ictwb_schema::Grade::E1,
            supply,
            facts,
            assembly: None,
            over: Vec::new(),
            no_engine: false,
            gateway_model: gw.map(|g| g.to_string()),
            gateway_lock: None,
        }
    }

    fn plain_cand(sku: &str, cls: &str) -> Cand {
        Cand {
            sku: sku.into(),
            series: None,
            cls: Some(cls.into()),
            price: 100.0,
            cost: 50.0,
            grade: ictwb_schema::Grade::E1,
            supply: Supply::new(),
            facts: vec![],
            assembly: None,
            over: Vec::new(),
            no_engine: false,
            gateway_model: None,
            gateway_lock: None,
        }
    }

    fn olt_line(points: f64) -> LineSpec {
        LineSpec {
           auto_added: false,
            label: "OLT 局端".into(),
            class: Some("olt".into()),
            qty: 1,
            hard: vec![
                Requirement { slot: "pon_split_ports".into(), kind: Kind::AtLeast(16.0) },
                Requirement { slot: "onu_access_max".into(), kind: Kind::AtLeast(points) },
            ],
            expect: vec![],
            models: vec![],
            need_poe_budget: false,
            layer: None,
        }
    }

    // round 255（P1）：两级 OLT 一单里，每级按**自己**的点位判准入。
    // 旧实现只 find 第一条 olt 行：汇聚 200 自身够 → 判「不需要锁」，接入 450 就没再被问过，
    // 整单「不可交付」而备注还写「本单没选那台网关」——它没选是因为没人问它。
    #[test]
    fn 两层_olt_各按自己的点位判_不许只看第一层() {
        let cands = vec![
            olt_cand("OLT-300", 1000.0, 300.0, None, None),
            olt_cand("OLT-400", 900.0, 400.0, Some(800.0), Some("GW-A")),
            plain_cand("GW-A", "gateway"),
        ];
        let lines = vec![olt_line(200.0), olt_line(450.0)];
        let ds = decide_gateways(&lines, &cands);
        assert_eq!(ds.len(), 2, "两层都要有结论：{ds:?}");
        assert_eq!(ds[0].0, 0);
        assert_eq!(ds[0].1, GatewayNeed::NotNeeded, "汇聚 200 自身够，不该锁");
        assert_eq!(ds[1].0, 1);
        match &ds[1].1 {
            GatewayNeed::Locked { idx, model, need } => {
                assert_eq!(*idx, 1, "锁的位置必须是**接入层**那一行");
                assert_eq!(model, "GW-A");
                assert_eq!(*need, 450.0);
            }
            other => panic!("接入层 450 必须给出「配网关」的出路，实际 {other:?}"),
        }
    }

    // round 255（P1）：客户自己写了 OLT 行（且只写容量）时，补层不能整段放弃。
    // 三个后果都已实测：AP 没改判光族 → 上游网关层按「直连 450 台以太网 AP」判电口；
    // 没补分光器 → 全光链路断在中间；OLT 没有端口需求 → 机框装配连试都不试（可选 0）。
    #[test]
    fn 显式_olt_行只写容量_也要补分光器并给_olt_补分光口() {
        let mk_line = |cls: &str, qty: u32, hard: Vec<Requirement>| LineSpec {
           auto_added: false,
            label: cls.into(),
            class: Some(cls.into()),
            qty,
            hard,
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: false,
            layer: None,
        };
        let mut d = Demand {
            title: "t".into(),
            rules: Vec::new(),
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: true,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
            lines: vec![
                mk_line("ap", 450, Vec::new()),
                mk_line(
                    "olt",
                    1,
                    vec![Requirement { slot: "onu_access_max".into(), kind: Kind::AtLeast(450.0) }],
                ),
            ],
        };
        let msg = expand_optical(&mut d, &[cand("splitter", "SPL", &[("splitter_downlink_ports", 32.0)])])
            .expect("写了 OLT 也要补齐剩下的层");
        assert!(msg.contains("分光口"), "补了什么必须说出来：{msg}");
        assert!(
            d.lines.iter().any(|l| l.class.as_deref() == Some("optical_ap")),
            "AP 必须改判光族，否则上游按以太网 AP 判电口"
        );
        let sp = d.lines.iter().find(|l| l.class.as_deref() == Some("splitter")).expect("必须补分光器");
        assert_eq!(sp.qty, 15, "450 点位 / 单台 32 口 = 15 台");
        let olt = d.lines.iter().find(|l| l.class.as_deref() == Some("olt")).expect("客户那台 OLT 不许被顶掉");
        assert!(olt.hard.iter().any(|r| r.slot == "pon_split_ports"), "必须补分光口要求：{:?}", olt.hard);
        assert!(olt.hard.iter().any(|r| r.slot == "onu_access_max"), "客户写的容量条件要留着");
        assert_eq!(
            d.lines.iter().filter(|l| l.class.as_deref() == Some("olt")).count(),
            1,
            "不许因为客户写了一条 OLT 就再补一台"
        );
    }

    // round 256（P1）：补出来的分光口要求必须按**本层**点位算。
    // 旧写法拿整单点位套给每一层：三层（100/450/700）时 100 那层被要求 22 个分光口，
    // 而它自己只需要 4 个——客户看到的是「这层配不出来」，其实是拿上层的量在卡它。
    #[test]
    fn 多层_olt_的分光口要求按本层分到的点位算() {
        let mk_line = |cls: &str, qty: u32, at_least: Option<f64>| LineSpec {
           auto_added: false,
            label: cls.into(),
            class: Some(cls.into()),
            qty,
            hard: match at_least {
                Some(v) => vec![Requirement { slot: "onu_access_max".into(), kind: Kind::AtLeast(v) }],
                None => Vec::new(),
            },
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: false,
            layer: None,
        };
        let mut d = Demand {
            title: "t".into(),
            rules: Vec::new(),
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: true,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
            lines: vec![
                mk_line("ap", 700, None),
                mk_line("olt", 1, Some(100.0)),
                mk_line("olt", 1, Some(450.0)),
                mk_line("olt", 1, Some(700.0)),
            ],
        };
        expand_optical(&mut d, &[cand("splitter", "SPL", &[("splitter_downlink_ports", 32.0)])])
            .expect("该补分光器");
        let need_of = |label_points: f64| -> f64 {
            d.lines
                .iter()
                .filter(|l| l.class.as_deref() == Some("olt"))
                .find(|l| {
                    l.hard.iter().any(|r| r.slot == "onu_access_max" && matches!(r.kind, Kind::AtLeast(v) if (v - label_points).abs() < 1e-9))
                })
                .and_then(|l| l.hard.iter().find(|r| r.slot == "pon_split_ports"))
                .and_then(|r| match r.kind { Kind::AtLeast(v) => Some(v), _ => None })
                .expect("每层都要补分光口")
        };
        // round 258 改口径后：700 个点位按 100/450/700 分到 56/252/392，
        // 各层分光口 = ceil(本层分到的点位 / 32) = 2 / 8 / 13。
        assert!((need_of(100.0) - 2.0).abs() < 1e-9, "100 那层分到 56 台 → 2 个分光口，实际 {}", need_of(100.0));
        assert!((need_of(450.0) - 8.0).abs() < 1e-9, "450 那层分到 252 台 → 8 个，实际 {}", need_of(450.0));
        assert!((need_of(700.0) - 13.0).abs() < 1e-9, "700 那层分到 392 台 → 13 个，实际 {}", need_of(700.0));
    }

    // round 257（review 256 的 P1）：分光器台数也要按层累加。
    // 台数按整单算、每层 OLT 的分光口按本层算，两处口径打架：
    // 100/450/700 三层实际要 4+15+22=41 台，按整单只买 22 台，少 19 台 = 10,735 元；
    // 分光器不跨层复用，A 层的分光口再足也变不出分光器给 C 层。
    #[test]
    fn 多层_olt_的分光器台数按分摊点位算() {
        let mk_line = |cls: &str, qty: u32, at_least: Option<f64>| LineSpec {
           auto_added: false,
            label: cls.into(),
            class: Some(cls.into()),
            qty,
            hard: match at_least {
                Some(v) => vec![Requirement { slot: "onu_access_max".into(), kind: Kind::AtLeast(v) }],
                None => Vec::new(),
            },
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: false,
            layer: None,
        };
        let mut d = Demand {
            title: "t".into(),
            rules: Vec::new(),
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: true,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
            lines: vec![
                mk_line("ap", 700, None),
                mk_line("olt", 1, Some(100.0)),
                mk_line("olt", 1, Some(450.0)),
                mk_line("olt", 1, Some(700.0)),
            ],
        };
        expand_optical(&mut d, &[cand("splitter", "SPL", &[("splitter_downlink_ports", 32.0)])])
            .expect("该补分光器");
        let sps: Vec<&LineSpec> = d
            .lines
            .iter()
            .filter(|l| l.class.as_deref() == Some("splitter"))
            .collect();
        // round 258 用户拍板「按整单点位买」：700 个点位按 100/450/700 分到 56/252/392，
        // 各层 2/8/13 台，合计 23 台（22 是整单口径，多 1 台是各层分别取整）。
        // review 260 其余①：多层按层拆行，这里核行数、合计、每行台数（拆行不许改合计）。
        let qtys: Vec<u32> = sps.iter().map(|l| l.qty).collect();
        assert_eq!(qtys.len(), 3, "三层要拆成 3 行，实得 {qtys:?}");
        assert_eq!(qtys.iter().sum::<u32>(), 23, "三层按分摊点位应 2+8+13=23 台");
        for q in [2u32, 8, 13] {
            assert!(qtys.contains(&q), "每层台数应含 {q}，实得 {qtys:?}");
        }
        // review 262 建议①：每行只按本层算口数（ceil(本层点位 / 本层台数)），
        // 不再继承各层最大值。100/450/700 分到 56 / 252 / 392，对应 28 / 32 / 31 口。
        let needs: Vec<f64> = sps
            .iter()
            .map(|sp| {
                sp.hard
                    .iter()
                    .find(|r| r.slot == "splitter_downlink_ports")
                    .and_then(|r| match r.kind {
                        Kind::AtLeast(v) => Some(v),
                        _ => None,
                    })
                    .expect("分光器层要有下联口要求")
            })
            .collect();
        for (n, q) in needs.iter().zip([2u32, 8, 13].iter()) {
            let expect = match q {
                2 => 28.0,
                8 => 32.0,
                _ => 31.0,
            };
            assert!((n - expect).abs() < 1e-9, "每行按本层算：{q} 台那层应 {expect} 口，实际 {n}");
        }
    }

    // review 256 建议④：两层 100+600 别再只靠探针（`two_olt_600`）。
    // 这台是「差得多就看得见」的那一版：应 4+19=23 台，按整单只买 19 台。
    #[test]
    fn 两层_olt_的分光器台数按分摊点位算_100加600() {
        let mk = |cls: &str, qty: u32, at_least: Option<f64>| LineSpec {
           auto_added: false,
            label: cls.into(),
            class: Some(cls.into()),
            qty,
            hard: match at_least {
                Some(v) => vec![Requirement { slot: "onu_access_max".into(), kind: Kind::AtLeast(v) }],
                None => Vec::new(),
            },
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: false,
            layer: None,
        };
        let mut d = Demand {
            title: "t".into(),
            rules: Vec::new(),
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: true,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
            lines: vec![mk("ap", 600, None), mk("olt", 1, Some(600.0)), mk("olt", 1, Some(100.0))],
        };
        expand_optical(&mut d, &[cand("splitter", "SPL", &[("splitter_downlink_ports", 32.0)])])
            .expect("该补分光器");
        // 600 个点位按 600/100 分到 514/86，各层 17 + 3 = 20 台。
        // review 260 其余①：多层改成按层拆行，所以这里核「行数 + 合计 + 每行台数」，
        // 不再假设只有一行（拆了行但合计变了，一样是买错）。
        let sps: Vec<u32> = d
            .lines
            .iter()
            .filter(|l| l.class.as_deref() == Some("splitter"))
            .map(|l| l.qty)
            .collect();
        assert_eq!(sps.iter().sum::<u32>(), 20, "两层按分摊点位应 17+3=20 台，实得 {sps:?}");
        assert_eq!(sps.len(), 2, "多层要按层拆行，实得 {sps:?}");
        assert!(sps.contains(&17) && sps.contains(&3), "分光器台数应逐层 17 / 3，实得 {sps:?}");
    }

    // round 337（收 review ROUND 335–336 必修 1）：336 把「PoE 摊哪几行」抄了一份到选型期，
    // 240 条探针上零差异，改回去也没有任何单会失败——等于这条修复只能靠读代码相信。
    // 这条单测直接钉住语义：同层两行必须都返回（老的单行实现只会返回 1 行）。
    #[test]
    fn 同层两行接入_poe_层要返回两行而不是一行() {
        let mk = |label: &str, layer: Option<&str>| LineSpec {
            auto_added: false,
            label: label.into(),
            class: Some("switch".into()),
            qty: 2,
            hard: Vec::new(),
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: false,
            layer: layer.map(str::to_string),
        };
        let d = Demand {
            title: "t".into(),
            rules: Vec::new(),
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: false,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
            lines: vec![
                mk("接入交换机1", Some("access")),
                mk("接入交换机2", Some("access")),
                LineSpec {
                   auto_added: false,
                    label: "无线覆盖".into(),
                    class: Some("ap".into()),
                    qty: 40,
                    hard: Vec::new(),
                    expect: Vec::new(),
                    models: Vec::new(),
                    need_poe_budget: false,
                    layer: None,
                },
            ],
        };
        let rows = poe_layer_rows(&d);
        assert_eq!(rows, vec![0, 1], "同层两行都要摊 PoE，实得 {rows:?}");
    }

    // round 340（用户 2026-12-12 拍板「先按台均、但必须说清主备风险」）：
    // 台均是假设，主备单按台均配一台都扛不住全量——这句话必须上屏，且不能被删成沉默。
    #[test]
    fn 多台OLT_台均假设必须写明主备要重核() {
        assert!(multi_unit_olt_note(&[]).is_empty(), "没有多台 OLT 的行，不该多一句");
        let s = multi_unit_olt_note(&["「OLT」一行写了 2 台，本层分到 700 个点位".to_string()]);
        assert!(s.contains("OLT") && s.contains("按台均摊"), "要点出是哪一行、按什么算：{s}");
        assert!(s.contains("主备") && s.contains("重核"), "主备的路必须给出：{s}");
        assert!(s.contains("一台都扛不住"), "要说清后果，不能只说「请确认」：{s}");
    }

    // round 342（收 review ROUND 339 P3-339-2）：盒式层走框式装配的原因有两种，
    // 文案必须分开——「点名与硬约束打架」不是「库里缺盒式机」。
    #[test]
    fn 点名与硬约束冲突_必须说清库里另有盒式机() {
        let s = pin_clash_note("接入交换机1", "某 24 口机 达不到这行的硬约束", 11);
        assert!(s.contains("这不是库里缺盒式机"), "不许把点名冲突说成库缺：{s}");
        assert!(s.contains("11 台盒式机满足"), "要给出库里有货的反证：{s}");
        assert!(s.contains("撤掉点名") && s.contains("改到它做得到的数"), "两条出路都要给：{s}");
    }

    // round 343（收 review ROUND 342 P3-342-1）：点名机型退市、替代表换的那台装不下时，
    // 不许再说「点名的 X 达不到硬约束」——X 可能口数完全够，只是买不到了。
    #[test]
    fn 点名型号已退市_不许说它达不到硬约束() {
        let s = pin_retired_note("接入交换机1", "某 26 口机", "某 24 口机", 11);
        assert!(s.contains("已停售"), "要把停售说出来：{s}");
        assert!(s.contains("某 24 口机") && s.contains("过不了这一行的硬约束"), "要说清是替代表那台装不下：{s}");
        assert!(!s.contains("点名的 某 26 口机 达不到"), "点名那台够口数，不能赖它：{s}");
        assert!(s.contains("11 台盒式机满足"), "要给出库里另有货：{s}");
        assert!(s.contains("按某 24 口机") || s.contains("按 某 24 口机"), "出路要指向替代表那台：{s}");
    }

    #[test]
    fn 形态参考_点名冲突时不许说库里没有盒式机() {
        let clash = form_ref_note("接入交换机1", PinRefCause::Clash);
        assert!(!clash.contains("库里没有能配的盒式机"), "点名冲突时这是假话：{clash}");
        assert!(clash.contains("点名与硬约束冲突"), "要把原因指向冲突那条：{clash}");
        let retired = form_ref_note("接入交换机1", PinRefCause::Retired);
        assert!(!retired.contains("库里没有能配的盒式机"), "退市时也是假话：{retired}");
        assert!(retired.contains("已停售"), "要指向停售那条：{retired}");
        let gap = form_ref_note("接入交换机1", PinRefCause::Gap);
        assert!(gap.contains("库里没有能配的盒式机"), "真缺的时候照旧说库缺：{gap}");
        assert!(!gap.contains("点名与硬约束冲突"), "没有点名冲突就不许乱指：{gap}");
    }

    #[test]
    fn 装配没过校验_不许说下面这台() {
        let s = assembly_failed_note("接入交换机");
        assert!(!s.contains("下面这台"), "这一层最后不可交付，下面没有那台：{s}");
        assert!(s.contains("不作为参考方案"), "要说清它不算方案：{s}");
    }

    // round 339（收 review ROUND 337–338 P3-338-2）：判「带不带 PoE」必须看数值。
    // 库里明确不带 PoE 的机型会把 `poe` 写成 0，用 contains_key 会把它们当成带 PoE，
    // 「点名行取不到电」的提示正好在最该响的那类机型上哑掉。
    #[test]
    fn poe_写0不算带poe_要按数值判() {
        // 键在、值是 0：明确不带
        assert!(!has_poe_supply(&cand("switch", "A", &[("poe", 0.0), ("copper_ports", 24.0)])));
        // 有 poe 但没写总功率：算带 PoE（预算算不出来由淘汰判据另行处理）
        assert!(has_poe_supply(&cand("switch", "B", &[("poe", 1.0)])));
        // 只写了预算：算带
        assert!(has_poe_supply(&cand("switch", "C", &[("poe_budget_w", 180.0)])));
        // 两个键都没有：不带
        assert!(!has_poe_supply(&cand("switch", "D", &[("copper_ports", 24.0)])));
    }

    // round 339（收 review ROUND 337–338 P3-338-1）：点名机型被替代表自动换过时，
    // 提示只报换后型号等于替客户改口——「点名了 B」，而客户从没写过 B。
    #[test]
    fn 点名机型被替代表换过_提示必须同时写出原名与换后名() {
        let named = vec!["A-旧型号".to_string()];
        // 真的走了替代表（由调用方按 `[替代]` 事件传进来）
        let s = pinned_no_poe_note("接入1", &named, "B-替代型号", true);
        assert!(
            s.contains("A-旧型号") && s.contains("B-替代型号") && s.contains("已按替代表换成"),
            "换过型号必须两头都写清：{s}"
        );
        // 没换过（点名就是实选，大小写不同也算同一台）：只报一个型号，不许多一句「换成」
        let same = vec!["c-型号".to_string()];
        let s2 = pinned_no_poe_note("接入1", &same, "C-型号", false);
        assert!(!s2.contains("换成"), "没换过就不该出现「换成」：{s2}");
        assert!(s2.contains("C-型号"), "要点出实选型号：{s2}");
    }

    // round 341（收 review 339 P3-339-1）：点名被换掉不止替代表一条路——
    // 点名自己满足不了硬约束时，引擎按规则另选一台，输出里连 `[替代]` 都没有。
    // 这种单把账算在替代表头上，客户拿这句话去查替代表会查不到。
    #[test]
    fn 点名被规则换掉而不是替代_不许说成按替代表换过() {
        let named = vec!["A-24口机".to_string()];
        let s = pinned_no_poe_note("接入1", &named, "B-26口机", false);
        assert!(!s.contains("按替代表"), "没走替代表就不许提替代表：{s}");
        assert!(
            s.contains("A-24口机") && s.contains("实际配的是") && s.contains("B-26口机"),
            "要写清「你点的」与「实际配的」两台：{s}"
        );
    }

    // round 344（收 review 341 P3-341-1）：替换判据从「note 里那几个中文字」搬到结构化事件。
    // 可证伪点写死在这三条里：文案改成什么都行，判断只认 `sub_to` 与实选型号是否同一台。
    fn prow(sku: &str, sub_to: Option<&str>, note: Option<&str>) -> PlanRow {
        PlanRow {
            label: "接入1".into(),
            layer: None,
            qty: 1,
            cand: cand("switch", sku, &[]),
            score: 1.0,
            headroom: None,
            note: note.map(|s| s.to_string()),
            sub_to: sub_to.map(|s| s.to_string()),
            auto_added: false,
        }
    }

    #[test]
    fn 替换判据只看结构化事件_不看备注里的中文字() {
        // 真替换：事件目标就是实选那台（大小写不同也算同一台），文案随便写
        assert!(row_substituted(&prow(
            "B-替代",
            Some("b-替代"),
            Some("这段文案改成什么都不影响判断")
        )));
        // 反向陷阱：文案里还留着旧说法，但事件为空——不许判成「按替代表换过」
        assert!(!row_substituted(&prow(
            "B-型号",
            None,
            Some("A 按替代表换为 B（退市）")
        )));
        // 装配产物：事件目标是替代表，实选是机框——不是同一台，不许说成官方替代
        assert!(!row_substituted(&prow("装配机框", Some("B-24口"), None)));
    }

    // round 345（收 review 344 建议②）：自替换记录（目标=原名）不产生「换过」事件。
    // 今天库里 0 条，先把语义钉死：将来有人录进这种数据，文案也不许说「换成了自己」。
    #[test]
    fn 自替换记录不算换过() {
        let mut subs: BTreeMap<String, Vec<Sub>> = BTreeMap::new();
        subs.insert(
            "C-同款".into(),
            vec![Sub {
                from: "C-同款".into(),
                to: "c-同款".into(),
                relation: "successor".into(),
                scope: "auto".into(),
                note: None,
            }],
        );
        let line = LineSpec {
            auto_added: false,
            label: "接入1".into(),
            class: Some("switch".into()),
            qty: 1,
            hard: vec![],
            expect: vec![],
            models: vec!["C-同款".into()],
            need_poe_budget: false,
            layer: None,
        };
        assert!(
            substitution_event(&line, &subs).is_none(),
            "目标与原名是同一台（只差大小写）就不算替换"
        );
    }

    #[test]
    fn 替代事件只认自动替换_可替代记录不算换过() {
        let mut subs: BTreeMap<String, Vec<Sub>> = BTreeMap::new();
        subs.insert(
            "A-旧".into(),
            vec![Sub {
                from: "A-旧".into(),
                to: "B-新".into(),
                relation: "successor".into(),
                scope: "suggest".into(),
                note: None,
            }],
        );
        let line = LineSpec {
            auto_added: false,
            label: "接入1".into(),
            class: Some("switch".into()),
            qty: 1,
            hard: vec![],
            expect: vec![],
            models: vec!["A-旧".into()],
            need_poe_budget: false,
            layer: None,
        };
        assert!(
            substitution_event(&line, &subs).is_none(),
            "只是「可替代」的记录不能算自动替换事件"
        );
        subs.get_mut("A-旧").unwrap()[0].scope = "auto".into();
        let ev = substitution_event(&line, &subs).expect("auto 记录必须产生事件");
        assert_eq!(ev.0, "A-旧");
        assert_eq!(ev.1, "B-新");
    }

    // round 336（收 review ROUND 329–334 必修）：331 的夹取解决了「整单判死」，
    // 但同一句里写「按客户给的 1 台倒算补上每台 ≥32 口（本单 700 个点位）」——
    // 32 与 700 同屏、不解释，客户会算「700 ÷ 1 怎么是 32」。夹取必须自称「封顶」。
    #[test]
    fn 夹取后的口数要自称库里最宽封顶_不许与整单点位同句() {
        let mk = |cls: &str, qty: u32, at_least: Option<f64>| LineSpec {
            auto_added: false,
            label: cls.into(),
            class: Some(cls.into()),
            qty,
            hard: match at_least {
                Some(v) => vec![Requirement {
                    slot: "onu_access_max".into(),
                    kind: Kind::AtLeast(v),
                }],
                None => Vec::new(),
            },
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: false,
            layer: None,
        };
        let mut d = Demand {
            title: "t".into(),
            rules: Vec::new(),
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: true,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
            // q1a 形状：2 层 OLT（400 / 300）+ 3 行分光器（20 / 6 / 6 台，都没点名）→
            // 行数≠层数，第 3 行归不到层，分母退回整单 700 → 倒算 700 ÷ 20 = 35 口，超库里最宽 32。
            lines: vec![
                mk("ap", 700, None),
                mk("olt", 1, Some(400.0)),
                mk("olt", 1, Some(300.0)),
                mk("splitter", 20, None),
                mk("splitter", 6, None),
                mk("splitter", 6, None),
            ],
        };
        let msg = expand_optical(&mut d, &[cand("splitter", "SPL", &[("splitter_downlink_ports", 32.0)])])
            .expect("该补分光器");
        let need = d
            .lines
            .iter()
            .filter(|l| l.class.as_deref() == Some("splitter"))
            .flat_map(|l| l.hard.iter())
            .filter(|r| r.slot == "splitter_downlink_ports")
            .filter_map(|r| match r.kind {
                Kind::AtLeast(v) => Some(v),
                _ => None,
            })
            .fold(0.0f64, f64::max);
        assert!(need <= 32.0 + 1e-9, "行归错层时口数不得超过库里最宽 32 口，实得 {need}");
        assert!(msg.contains("封顶"), "夹取要自称封顶，实得：{msg}");
        assert!(msg.contains("超过库里最宽的"), "要写清为什么是 32，实得：{msg}");
    }

    // round 257（review 256 的 P2①）：客户只写「分光器 N 台」没写口数时，
    // 这层原来没任何口数要求，会挑中 16 口机型——15×16=240 < 450，
    // 提示说「15 台够」、选型却挂不下。台数照客户的，口数要倒算出来补上。
    #[test]
    fn 客户写分光器没写口数_按台数倒算补上() {
        let mut d = Demand {
            title: "t".into(),
            rules: Vec::new(),
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: true,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
            lines: vec![
                LineSpec {
                   auto_added: false,
                    label: "OLT".into(),
                    class: Some("olt".into()),
                    qty: 1,
                    hard: vec![Requirement { slot: "onu_access_max".into(), kind: Kind::AtLeast(450.0) }],
                    expect: Vec::new(),
                    models: Vec::new(),
                    need_poe_budget: false,
                    layer: None,
                },
                LineSpec {
                   auto_added: false,
                    label: "分光器".into(),
                    class: Some("splitter".into()),
                    qty: 15,
                    hard: Vec::new(),
                    expect: Vec::new(),
                    models: Vec::new(),
                    need_poe_budget: false,
                    layer: None,
                },
                LineSpec {
                   auto_added: false,
                    label: "无线覆盖".into(),
                    class: Some("ap".into()),
                    qty: 450,
                    hard: Vec::new(),
                    expect: Vec::new(),
                    models: Vec::new(),
                    need_poe_budget: false,
                    layer: None,
                },
            ],
        };
        expand_optical(&mut d, &[cand("splitter", "SPL", &[("splitter_downlink_ports", 32.0)])])
            .expect("该补条件");
        assert_eq!(
            d.lines.iter().find(|l| l.class.as_deref() == Some("splitter")).unwrap().qty,
            15,
            "客户写了几台就是几台，不替他改数量"
        );
        let need = d
            .lines
            .iter()
            .filter(|l| l.class.as_deref() == Some("splitter"))
            .flat_map(|l| l.hard.iter())
            .find(|r| r.slot == "splitter_downlink_ports")
            .and_then(|r| match r.kind { Kind::AtLeast(v) => Some(v), _ => None })
            .expect("必须补出下联口要求，否则会选到 16 口机型");
        assert!((need - 30.0).abs() < 1e-9, "450 点位 / 15 台 = 每台 ≥30 口，实际 {need}");
    }

    // round 314：客户点名了 16 口分光器、写 22 台、700 点位。
    // 原来一律按「库里最宽 32 口」倒算 → 补出「每台 ≥32 口」→ 客户自己点的那台 16 口机
    // 反而被判「差 16 口」，整层 0 台可选（实测 r261_pinsplit）。
    // 点名了型号就必须按点名型号的口数算账：台数要 44、OLT 分光口要 44。
    #[test]
    fn 点名16口分光器_按点名型号口数算账不打回它自己() {
        let mk = || Demand {
            title: "t".into(),
            rules: Vec::new(),
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: true,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
            lines: vec![
                LineSpec {
                    auto_added: false,
                    label: "OLT".into(),
                    class: Some("olt".into()),
                    qty: 1,
                    hard: vec![Requirement { slot: "onu_access_max".into(), kind: Kind::AtLeast(700.0) }],
                    expect: Vec::new(),
                    models: Vec::new(),
                    need_poe_budget: false,
                    layer: None,
                },
                LineSpec {
                    auto_added: false,
                    label: "分光器".into(),
                    class: Some("splitter".into()),
                    qty: 22,
                    hard: Vec::new(),
                    expect: Vec::new(),
                    models: vec!["SPL16".into()],
                    need_poe_budget: false,
                    layer: None,
                },
                LineSpec {
                    auto_added: false,
                    label: "无线覆盖".into(),
                    class: Some("ap".into()),
                    qty: 700,
                    hard: Vec::new(),
                    expect: Vec::new(),
                    models: Vec::new(),
                    need_poe_budget: false,
                    layer: None,
                },
            ],
        };
        let cs = vec![
            cand("splitter", "SPL16", &[("splitter_downlink_ports", 16.0)]),
            cand("splitter", "SPL32", &[("splitter_downlink_ports", 32.0)]),
        ];
        let mut d = mk();
        let note = expand_optical(&mut d, &cs).expect("该补条件");
        let sp = d.lines.iter().find(|l| l.class.as_deref() == Some("splitter")).unwrap();
        assert_eq!(sp.models, vec!["SPL16".to_string()], "点名的型号不许被补出来的口数要求打回");
        let need = sp
            .hard
            .iter()
            .find(|r| r.slot == "splitter_downlink_ports")
            .and_then(|r| match r.kind { Kind::AtLeast(v) => Some(v), _ => None })
            .expect("要补下联口要求");
        assert!((need - 16.0).abs() < 1e-9, "点名 16 口机就按 16 口写要求，实际 {need}");
        let olt_need = d
            .lines
            .iter()
            .find(|l| l.class.as_deref() == Some("olt"))
            .and_then(|l| l.hard.iter().find(|r| r.slot == "pon_split_ports"))
            .and_then(|r| match r.kind { Kind::AtLeast(v) => Some(v), _ => None })
            .expect("OLT 要补分光口要求");
        assert!((olt_need - 44.0).abs() < 1e-9, "700 点位 / 16 口 = 44 台，OLT 要 44 个分光口，实际 {olt_need}");
        assert!(note.contains("至少要 44 台"), "台数不够要说清要 44 台，实际：{note}");
        assert!(note.contains("点名型号每台 16 个下联口"), "要说清是点名型号的口数，实际：{note}");
    }

    // review 257 必修①（本轮最硬的洞）：客户写死台数 + 多层 OLT，
    // 整单口径 22×32=704 ≥ 700 照样通过，可按层分 2+8+12、C 层 392 个点位只 384 口。
    #[test]
    fn 多层_客户写死分光器台数不足要判不可交付并点名缺哪层() {
        let sp_cand = || cand("splitter", "SPL", &[("splitter_downlink_ports", 32.0)]);
        let mk_olt = |label: &str, at_least: f64| LineSpec {
           auto_added: false,
            label: label.into(),
            class: Some("olt".into()),
            qty: 1,
            hard: vec![Requirement { slot: "onu_access_max".into(), kind: Kind::AtLeast(at_least) }],
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: false,
            layer: None,
        };
        let d = Demand {
            title: "t".into(),
            rules: Vec::new(),
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: true,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
            lines: vec![
                LineSpec {
                   auto_added: false,
                    label: "无线覆盖".into(),
                    class: Some("ap".into()),
                    qty: 700,
                    hard: Vec::new(),
                    expect: Vec::new(),
                    models: Vec::new(),
                    need_poe_budget: false,
                    layer: None,
                },
                mk_olt("OLT C", 700.0),
                mk_olt("OLT B", 450.0),
                mk_olt("OLT A", 100.0),
                LineSpec {
                   auto_added: false,
                    label: "分光器".into(),
                    class: Some("splitter".into()),
                    qty: 22,
                    hard: Vec::new(),
                    expect: Vec::new(),
                    models: Vec::new(),
                    need_poe_budget: false,
                    layer: None,
                },
            ],
        };
        let cands = vec![sp_cand()];
        let msgs = check_splitter_layer_need(&d, &cands, &set(vec![(sp_cand(), 22)]));
        assert_eq!(msgs.len(), 1, "22 台按层不够，必须报：{msgs:?}");
        let m = &msgs[0];
        assert!(m.contains("要 23 台") && m.contains("只买了 22 台"), "台数要写清：{m}");
        assert!(m.contains("OLT C"), "要点名缺口最大的那层：{m}");
        assert!(m.contains("32 个口"), "缺 1 台≈32 口要写出来：{m}");
        // 买够 23 台就闭嘴——闸只报不够，不干涉选型。
        assert!(check_splitter_layer_need(&d, &cands, &set(vec![(sp_cand(), 23)])).is_empty());
        // 单层由整单口径（check_optical_topo）管，这条闸不重复说话。
        let single = Demand {
            lines: vec![
                LineSpec {
                   auto_added: false,
                    label: "无线覆盖".into(),
                    class: Some("ap".into()),
                    qty: 450,
                    hard: Vec::new(),
                    expect: Vec::new(),
                    models: Vec::new(),
                    need_poe_budget: false,
                    layer: None,
                },
                mk_olt("OLT A", 500.0),
                LineSpec {
                   auto_added: false,
                    label: "分光器".into(),
                    class: Some("splitter".into()),
                    qty: 15,
                    hard: Vec::new(),
                    expect: Vec::new(),
                    models: Vec::new(),
                    need_poe_budget: false,
                    layer: None,
                },
            ],
            ..d.clone()
        };
        assert!(check_splitter_layer_need(&single, &cands, &set(vec![(sp_cand(), 15)])).is_empty());
    }

    // review 258 必修 / 建议①的两个反例，都做成用例：
    // ① 三层 700/700/微型 1 + 客户写 22 台：分摊 350/350/0，0 点位那层不许配分光器；
    // ② 单层申报 ≥100 + 700 台 AP：申报只是门槛，按整单 700 配，并把「申报写小了」说出来。
    #[test]
    fn 分到0点位的层不配分光器_客户写22台不许被判死() {
        let sp = || cand("splitter", "SPL", &[("splitter_downlink_ports", 32.0)]);
        let olt = |label: &str, at_least: f64| LineSpec {
           auto_added: false,
            label: label.into(),
            class: Some("olt".into()),
            qty: 1,
            hard: vec![Requirement { slot: "onu_access_max".into(), kind: Kind::AtLeast(at_least) }],
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: false,
            layer: None,
        };
        let d = Demand {
            title: "t".into(),
            rules: Vec::new(),
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: true,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
            lines: vec![
                olt("OLT 大1", 700.0),
                olt("OLT 大2", 700.0),
                olt("OLT 微型", 1.0),
                LineSpec {
                   auto_added: false,
                    label: "分光器".into(),
                    class: Some("splitter".into()),
                    qty: 22,
                    hard: Vec::new(),
                    expect: Vec::new(),
                    models: Vec::new(),
                    need_poe_budget: false,
                    layer: None,
                },
                LineSpec {
                   auto_added: false,
                    label: "无线覆盖".into(),
                    class: Some("ap".into()),
                    qty: 700,
                    hard: Vec::new(),
                    expect: Vec::new(),
                    models: Vec::new(),
                    need_poe_budget: false,
                    layer: None,
                },
            ],
        };
        let cands = vec![sp()];
        let layers = optical_layers(&d, &cands).expect("该算得出层");
        let ns: Vec<u32> = layers.layers.iter().map(|(_, _, _, n)| *n).collect();
        assert_eq!(ns, vec![11, 11, 0], "0 点位层不许被 max(1) 抬成 1 台：{ns:?}");
        assert_eq!(layers.splitter_n, 22, "合计就是 22 台，客户写的够用");
        let set22 = set(vec![(sp(), 22)]);
        assert!(
            check_splitter_layer_need(&d, &cands, &set22).is_empty(),
            "客户的 22 台本来就够，不许判不可交付"
        );
    }

    #[test]
    fn 单层申报容量小于整单点位_按点位配并说明申报写小了() {
        let d0 = Demand {
            title: "t".into(),
            rules: Vec::new(),
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: true,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
            lines: vec![
                LineSpec {
                   auto_added: false,
                    label: "OLT 小".into(),
                    class: Some("olt".into()),
                    qty: 1,
                    hard: vec![Requirement { slot: "onu_access_max".into(), kind: Kind::AtLeast(100.0) }],
                    expect: Vec::new(),
                    models: Vec::new(),
                    need_poe_budget: false,
                    layer: None,
                },
                LineSpec {
                   auto_added: false,
                    label: "无线覆盖".into(),
                    class: Some("ap".into()),
                    qty: 700,
                    hard: Vec::new(),
                    expect: Vec::new(),
                    models: Vec::new(),
                    need_poe_budget: false,
                    layer: None,
                },
            ],
        };
        let mut d = d0.clone();
        let note = expand_optical(&mut d, &[cand("splitter", "SPL", &[("splitter_downlink_ports", 32.0)])])
            .expect("该补分光器");
        let need = d
            .lines
            .iter()
            .find(|l| l.class.as_deref() == Some("olt"))
            .and_then(|l| l.hard.iter().find(|r| r.slot == "onu_access_max"))
            .and_then(|r| match r.kind { Kind::AtLeast(v) => Some(v), _ => None })
            .expect("OLT 必须有带机量约束");
        assert!(
            (need - 700.0).abs() < 1e-9,
            "单层整单点位全落这层，申报 100 只是门槛，应按 700 配，实际 {need}"
        );
        assert!(
            note.contains("申报写小了") && note.contains("已按 700 台配"),
            "必须说清「按本单点位配、申报可能写小了」：{note}"
        );
    }

    // round 315：一行写 2 台 OLT 时，容量与分光口按**台均**摊。
    // 原来逐台按「整层 700 点位」判，两台都得 800 台机型——实测 285,817 的成本里近一半是白买的容量。
    #[test]
    fn 一行写两台OLT_容量与分光口按台均摊() {
        let mut d = Demand {
            title: "t".into(),
            rules: Vec::new(),
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: true,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
            lines: vec![
                LineSpec {
                    auto_added: false,
                    label: "OLT".into(),
                    class: Some("olt".into()),
                    qty: 2,
                    hard: Vec::new(),
                    expect: Vec::new(),
                    models: Vec::new(),
                    need_poe_budget: false,
                    layer: None,
                },
                LineSpec {
                    auto_added: false,
                    label: "无线覆盖".into(),
                    class: Some("ap".into()),
                    qty: 700,
                    hard: Vec::new(),
                    expect: Vec::new(),
                    models: Vec::new(),
                    need_poe_budget: false,
                    layer: None,
                },
            ],
        };
        let note = expand_optical(&mut d, &[cand("splitter", "SPL", &[("splitter_downlink_ports", 32.0)])])
            .expect("该补条件");
        let olt = d.lines.iter().find(|l| l.class.as_deref() == Some("olt")).unwrap();
        assert_eq!(olt.qty, 2, "客户写了几台就是几台");
        let cap = olt
            .hard
            .iter()
            .find(|r| r.slot == "onu_access_max")
            .and_then(|r| match r.kind { Kind::AtLeast(v) => Some(v), _ => None })
            .expect("要补带机量");
        assert!((cap - 350.0).abs() < 1e-9, "700 点位 ÷ 2 台 = 每台 350，实际 {cap}");
        let split = olt
            .hard
            .iter()
            .find(|r| r.slot == "pon_split_ports")
            .and_then(|r| match r.kind { Kind::AtLeast(v) => Some(v), _ => None })
            .expect("要补分光口");
        assert!((split - 11.0).abs() < 1e-9, "22 台分光器 ÷ 2 台 = 每台 11 个分光口，实际 {split}");
        assert!(note.contains("按台均算"), "台均摊法必须写在提示里：{note}");
    }

    // round 316（review 314 P2）：两层各点一台分光器（16 口 / 32 口）。
    // 原来拿「整单点名最大口数 32」逐行写要求，16 口那行被判「差 16 口」整层 0 台可选。
    // 现在逐行看自己点的那台，且每层按自己那行的口数算台数（400/16=25、300/32=10）。
    #[test]
    fn 两层各点名不同口数分光器_各按各的行算() {
        let mut d = Demand {
            title: "t".into(),
            rules: Vec::new(),
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: true,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
            lines: vec![
                LineSpec {
                    auto_added: false,
                    label: "OLT-A".into(),
                    class: Some("olt".into()),
                    qty: 1,
                    hard: vec![Requirement { slot: "onu_access_max".into(), kind: Kind::AtLeast(400.0) }],
                    expect: Vec::new(),
                    models: Vec::new(),
                    need_poe_budget: false,
                    layer: None,
                },
                LineSpec {
                    auto_added: false,
                    label: "分光器A".into(),
                    class: Some("splitter".into()),
                    qty: 25,
                    hard: Vec::new(),
                    expect: Vec::new(),
                    models: vec!["SPL16".into()],
                    need_poe_budget: false,
                    layer: None,
                },
                LineSpec {
                    auto_added: false,
                    label: "OLT-B".into(),
                    class: Some("olt".into()),
                    qty: 1,
                    hard: vec![Requirement { slot: "onu_access_max".into(), kind: Kind::AtLeast(300.0) }],
                    expect: Vec::new(),
                    models: Vec::new(),
                    need_poe_budget: false,
                    layer: None,
                },
                LineSpec {
                    auto_added: false,
                    label: "分光器B".into(),
                    class: Some("splitter".into()),
                    qty: 10,
                    hard: Vec::new(),
                    expect: Vec::new(),
                    models: vec!["SPL32".into()],
                    need_poe_budget: false,
                    layer: None,
                },
                LineSpec {
                    auto_added: false,
                    label: "无线覆盖".into(),
                    class: Some("ap".into()),
                    qty: 700,
                    hard: Vec::new(),
                    expect: Vec::new(),
                    models: Vec::new(),
                    need_poe_budget: false,
                    layer: None,
                },
            ],
        };
        let cs = vec![
            cand("splitter", "SPL16", &[("splitter_downlink_ports", 16.0)]),
            cand("splitter", "SPL32", &[("splitter_downlink_ports", 32.0)]),
        ];
        let note = expand_optical(&mut d, &cs).expect("该补条件");
        let splitter_rows: Vec<&LineSpec> = d
            .lines
            .iter()
            .filter(|l| l.class.as_deref() == Some("splitter"))
            .collect();
        let need_of = |l: &LineSpec| {
            l.hard
                .iter()
                .find(|r| r.slot == "splitter_downlink_ports")
                .and_then(|r| match r.kind { Kind::AtLeast(v) => Some(v), _ => None })
                .expect("每行都要有下联口要求")
        };
        assert!(
            (need_of(splitter_rows[0]) - 16.0).abs() < 1e-9,
            "16 口那行只能按 16 口要求，实际 {}",
            need_of(splitter_rows[0])
        );
        assert!(
            (need_of(splitter_rows[1]) - 32.0).abs() < 1e-9,
            "32 口那行按 32 口要求，实际 {}",
            need_of(splitter_rows[1])
        );
        let olt_split: Vec<f64> = d
            .lines
            .iter()
            .filter(|l| l.class.as_deref() == Some("olt"))
            .filter_map(|l| l.hard.iter().find(|r| r.slot == "pon_split_ports"))
            .filter_map(|r| match r.kind { Kind::AtLeast(v) => Some(v), _ => None })
            .collect();
        assert_eq!(olt_split, vec![25.0, 10.0], "每层按自己那行口数算：400/16=25、300/32=10");
        assert!(note.contains("OLT-A 25 台") && note.contains("OLT-B 10 台"), "按层台数要说对：{note}");
    }

    // round 326（review 316 P3①）：客户写「一行 2 台、每台 ≥400」，两个数必须拆开写。
    // 原来写成「申报 ≥800 台……还得再补 13 台」：客户没写过 800（那是引擎自己乘出来的合计），
    // 本层也只有一个分摊值 373，照这句话会去多买 13 台分光器——而那些设备根本不在本单里。
    #[test]
    fn 一行写多台时报的是单台申报与合计两个数_不喊补分光器() {
        let mk = |label: &str, class: &str, qty: u32, hard: Vec<Requirement>| LineSpec {
            auto_added: false,
            label: label.into(),
            class: Some(class.into()),
            qty,
            hard,
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: false,
            layer: None,
        };
        let mut d = Demand {
            title: "t".into(),
            rules: Vec::new(),
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: true,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
            lines: vec![
                mk(
                    "OLT-A",
                    "olt",
                    2,
                    vec![Requirement { slot: "onu_access_max".into(), kind: Kind::AtLeast(400.0) }],
                ),
                mk(
                    "OLT-B",
                    "olt",
                    1,
                    vec![Requirement { slot: "onu_access_max".into(), kind: Kind::AtLeast(700.0) }],
                ),
                mk("无线覆盖", "ap", 700, Vec::new()),
            ],
        };
        let cs = vec![cand("splitter", "SPL32", &[("splitter_downlink_ports", 32.0)])];
        let note = expand_optical(&mut d, &cs).expect("该补条件");
        assert!(
            note.contains("申报 ≥400 台/台 × 2 台 = 合计 800 台"),
            "单台申报与合计要分别写出来：{note}"
        );
        assert!(note.contains("只分到 373 台"), "本层分摊值要写出来：{note}");
        assert!(
            !note.contains("还得再补"),
            "不能喊「再补分光器」——差的是本单没算进来的设备，不是分光器：{note}"
        );
        assert!(note.contains("先把差的那 427 台设备算进本单点位"), "要说清先补什么：{note}");
        // round 332（review 326 P3-326-1）：不许承诺「那时才要 N 台」——分摊规则会跟着变，
    // 实测同单把 427 台加进去，这层只分到 601 台、要 19 台（不是 25 台）。
    assert!(
        note.contains("重新分摊") && !note.contains("才要"),
        "不许给一个按「独吞申报」算出来的台数：{note}"
    );
    }
    // 原来一律取整单：两层单 B 行 10 台被要求「每台 ≥70 口」（700 ÷ 10），库里最宽 32 口，
    // B 层 0 台可选 → 整单判「不可交付」；而 25×16 + 10×32 = 720 ≥ 700，物理上装得下。
    // 同一份单只把 B 行点名成 32 口机就能交付（234,593）——同一份物理配置，两种写法两种判法。
    #[test]
    fn 没点名的分光器行按本层分到的点位倒算口数() {
        let mk = |label: &str, class: &str, qty: u32, hard: Vec<Requirement>, models: Vec<&str>| LineSpec {
            auto_added: false,
            label: label.into(),
            class: Some(class.into()),
            qty,
            hard,
            expect: Vec::new(),
            models: models.into_iter().map(|s| s.to_string()).collect(),
            need_poe_budget: false,
            layer: None,
        };
        let mut d = Demand {
            title: "t".into(),
            rules: Vec::new(),
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: true,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
            lines: vec![
                mk(
                    "OLT-A",
                    "olt",
                    1,
                    vec![Requirement { slot: "onu_access_max".into(), kind: Kind::AtLeast(400.0) }],
                    vec![],
                ),
                mk("分光器A", "splitter", 25, Vec::new(), vec!["SPL16"]),
                mk(
                    "OLT-B",
                    "olt",
                    1,
                    vec![Requirement { slot: "onu_access_max".into(), kind: Kind::AtLeast(300.0) }],
                    vec![],
                ),
                // 这一行没点名型号
                mk("分光器B", "splitter", 10, Vec::new(), vec![]),
                mk("无线覆盖", "ap", 700, Vec::new(), vec![]),
            ],
        };
        let cs = vec![
            cand("splitter", "SPL16", &[("splitter_downlink_ports", 16.0)]),
            cand("splitter", "SPL32", &[("splitter_downlink_ports", 32.0)]),
        ];
        let note = expand_optical(&mut d, &cs).expect("该补条件");
        let rows: Vec<&LineSpec> = d
            .lines
            .iter()
            .filter(|l| l.class.as_deref() == Some("splitter"))
            .collect();
        let need_of = |l: &LineSpec| {
            l.hard
                .iter()
                .find(|r| r.slot == "splitter_downlink_ports")
                .and_then(|r| match r.kind {
                    Kind::AtLeast(v) => Some(v),
                    _ => None,
                })
                .expect("每行都要有下联口要求")
        };
        assert!((need_of(rows[0]) - 16.0).abs() < 1e-9, "点名那行按点名口数");
        assert!(
            (need_of(rows[1]) - 30.0).abs() < 1e-9,
            "没点名那行按本层 300 点位 ÷ 10 台 = 30 口，实际 {}",
            need_of(rows[1])
        );
        let olt_split: Vec<f64> = d
            .lines
            .iter()
            .filter(|l| l.class.as_deref() == Some("olt"))
            .filter_map(|l| l.hard.iter().find(|r| r.slot == "pon_split_ports"))
            .filter_map(|r| match r.kind {
                Kind::AtLeast(v) => Some(v),
                _ => None,
            })
            .collect();
        assert_eq!(olt_split, vec![25.0, 10.0], "台数账：400/16=25、300/32=10，与客户写的 25/10 对得上");
        assert!(
            !note.contains("不够"),
            "25×16 + 10×30 = 700 已够本单 700 点位，不许再说「不够」：{note}"
        );
        assert!(note.contains("按书写顺序逐行对应"), "多行时要声明哪行配哪层：{note}");
    }

    // review 259 必修：点名机型带不动本单点位时，抬门槛会把它静默换成机框装配，
    // 同屏末行还宣称「只能按你点的出」。现在必须当场说清并放开点名。
    #[test]
    fn 点名机型装不下本单点位_要说明并放开点名不许静默换掉() {
        let mut d = Demand {
            title: "t".into(),
            rules: Vec::new(),
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: true,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
            lines: vec![
                LineSpec {
                   auto_added: false,
                    label: "OLT 小".into(),
                    class: Some("olt".into()),
                    qty: 1,
                    hard: vec![Requirement { slot: "onu_access_max".into(), kind: Kind::AtLeast(100.0) }],
                    expect: Vec::new(),
                    models: vec!["SMALL-128".into()],
                    need_poe_budget: false,
                    layer: None,
                },
                LineSpec {
                   auto_added: false,
                    label: "无线覆盖".into(),
                    class: Some("ap".into()),
                    qty: 700,
                    hard: Vec::new(),
                    expect: Vec::new(),
                    models: Vec::new(),
                    need_poe_budget: false,
                    layer: None,
                },
            ],
        };
        let cands = vec![
            cand("olt", "SMALL-128", &[("onu_access_max", 128.0)]),
            cand("splitter", "SPL", &[("splitter_downlink_ports", 32.0)]),
        ];
        let note = expand_optical(&mut d, &cands).expect("该补分光器");
        assert!(
            note.contains("SMALL-128") && note.contains("最多 128 台") && note.contains("带不动"),
            "点名机型带不动时必须当场说明：{note}"
        );
        let olt = d.lines.iter().find(|l| l.class.as_deref() == Some("olt")).unwrap();
        assert!(olt.models.is_empty(), "说清之后要放开点名，否则选型会死在点名约束上");
        let need = olt
            .hard
            .iter()
            .find(|r| r.slot == "onu_access_max")
            .and_then(|r| match r.kind { Kind::AtLeast(v) => Some(v), _ => None })
            .unwrap();
        assert!((need - 700.0).abs() < 1e-9, "门槛仍按整单点位 700，实际 {need}");
    }

    // review 260 必修①：点名「A 或 B」时只看第一台会误判装不下。
    #[test]
    fn 点名多台只要有一台够_不许说装不下也不许放开点名() {
        let mut d = Demand {
            title: "t".into(),
            rules: Vec::new(),
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: true,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
            lines: vec![
                LineSpec {
                   auto_added: false,
                    label: "OLT 小".into(),
                    class: Some("olt".into()),
                    qty: 1,
                    hard: vec![Requirement { slot: "onu_access_max".into(), kind: Kind::AtLeast(100.0) }],
                    expect: Vec::new(),
                    models: vec!["SMALL-128".into(), "BIG-800".into()],
                    need_poe_budget: false,
                    layer: None,
                },
                LineSpec {
                   auto_added: false,
                    label: "无线覆盖".into(),
                    class: Some("ap".into()),
                    qty: 700,
                    hard: Vec::new(),
                    expect: Vec::new(),
                    models: Vec::new(),
                    need_poe_budget: false,
                    layer: None,
                },
            ],
        };
        let cands = vec![
            cand("olt", "SMALL-128", &[("onu_access_max", 128.0)]),
            cand("olt", "BIG-800", &[("onu_access_max", 800.0)]),
            cand("splitter", "SPL", &[("splitter_downlink_ports", 32.0)]),
        ];
        let note = expand_optical(&mut d, &cands).expect("该补分光器");
        assert!(!note.contains("带不动"), "有一台够就不许说装不下：{note}");
        let olt = d.lines.iter().find(|l| l.class.as_deref() == Some("olt")).unwrap();
        assert_eq!(olt.models.len(), 2, "不许放开点名");
    }

    // review 261 必修②：点名机型带机量够、但**分光口**不够时也不许静默换机箱。
    // 这类单子装配兜底会把 4 口机型换成 24 口机型，客户看到的是一个没点过的型号。
    #[test]
    fn 点名机型卡在分光口上_要说明并放开点名() {
        let mut d = Demand {
            title: "t".into(),
            rules: Vec::new(),
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: true,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
            lines: vec![
                LineSpec {
                   auto_added: false,
                    label: "OLT 小".into(),
                    class: Some("olt".into()),
                    qty: 1,
                    hard: vec![Requirement { slot: "onu_access_max".into(), kind: Kind::AtLeast(100.0) }],
                    expect: Vec::new(),
                    models: vec!["BIG-4PON".into()],
                    need_poe_budget: false,
                    layer: None,
                },
                LineSpec {
                   auto_added: false,
                    label: "无线覆盖".into(),
                    class: Some("ap".into()),
                    qty: 700,
                    hard: Vec::new(),
                    expect: Vec::new(),
                    models: Vec::new(),
                    need_poe_budget: false,
                    layer: None,
                },
            ],
        };
        // 带机量 1000 够、分光口只有 4 个：要 22 个才够。
        let cands = vec![
            cand("olt", "BIG-4PON", &[("onu_access_max", 1000.0), ("pon_split_ports", 4.0)]),
            cand("splitter", "SPL", &[("splitter_downlink_ports", 32.0)]),
        ];
        let note = expand_optical(&mut d, &cands).expect("该补分光器");
        assert!(note.contains("分光口"), "要说清卡在分光口：{note}");
        assert!(note.contains("BIG-4PON 只有 4 个分光口"), "要点名与实配口数：{note}");
        assert!(note.contains("【点名被放开：OLT 小|BIG-4PON】"), "要给 CLI 留结构化标记");
        // 标记必须能从客户可见文本里剥掉，且剥完不多不少。
        let shown = strip_internal_marks(&note);
        assert!(!shown.contains("点名被放开"), "客户屏幕不许出现内部标记：{shown}");
        assert!(shown.contains("分光口"), "剥标记不许把正文一起剥掉");
        let olt = d.lines.iter().find(|l| l.class.as_deref() == Some("olt")).unwrap();
        assert!(olt.models.is_empty(), "带不动就放开点名，别嘴上说放开、模型里还挂着");
    }

    #[test]
    fn 配套网关型号只从官网原文抽_没有型号就空着不猜() {
        assert_eq!(
            gateway_model_in("500（配套GW-X使用） | 400（产品自身能力）").as_deref(),
            Some("GW-X")
        );
        assert_eq!(gateway_model_in("400（产品自身能力）"), None);
        assert_eq!(gateway_model_in("配套专用网关可到 500 台"), None, "没写型号不许猜：{:?}", gateway_model_in("配套专用网关可到 500 台"));
    }

    #[test]
    fn 自身容量够就不锁网关_哪怕还差得远才有别的路() {
        let cands = vec![
            olt_cand("OLT-500", 2000.0, 500.0, None, None),
            olt_cand("OLT-400", 900.0, 400.0, Some(500.0), Some("GW-A")),
            plain_cand("GW-A", "gateway"),
        ];
        assert!(resolve_gateway_lock(&[olt_line(450.0)], &cands).is_none(), "自身够就别去锁更贵的网关");
    }

    #[test]
    fn 自身不够但官网写明配网关够_锁那台网关() {
        let cands = vec![
            olt_cand("OLT-400", 900.0, 400.0, Some(500.0), Some("GW-A")),
            plain_cand("GW-A", "gateway"),
        ];
        let got = resolve_gateway_lock(&[olt_line(450.0)], &cands).expect("应锁网关");
        assert_eq!(got, (0usize, "GW-A".to_string(), 450.0));
    }

    #[test]
    fn 配套那台网关不在报价单里_不许锁() {
        let cands = vec![olt_cand("OLT-400", 900.0, 400.0, Some(500.0), Some("GW-A"))];
        assert!(resolve_gateway_lock(&[olt_line(450.0)], &cands).is_none(), "锁一台买不到的网关等于没方案");
    }

    #[test]
    fn 回填容量必须同时改判定依据_只改supply会让门禁按旧值继续拦() {
        let mut cands = vec![olt_cand("OLT-400", 900.0, 400.0, Some(800.0), Some("GW-A"))];
        let n = apply_gateway_capacity(&mut cands, "GW-A", 500.0);
        assert_eq!(n, 1);
        assert_eq!(cands[0].supply.get("onu_access_max").copied(), Some(800.0));
        let fact = cands[0].facts.iter().find(|f| f.slot == "onu_access_max").unwrap();
        assert_eq!(fact.value, Some(800.0), "门禁看 facts，不同步就是假放行");
        assert_eq!(cands[0].gateway_lock.as_deref(), Some("GW-A"));
        // 回填后必须真的过得了硬约束
        let j = ictwb_match::judge_all(&[Requirement { slot: "onu_access_max".into(), kind: Kind::AtLeast(500.0) }], &cands[0].facts);
        assert!(j.blocked.is_empty(), "回填后仍被拦：{:?}", j.blocked);
    }

    #[test]
    fn 锁不成也要说清三要素_配套网关不在报价单() {
        let cands = vec![olt_cand("OLT-400", 900.0, 400.0, Some(500.0), Some("GW-A"))];
        match decide_gateway(&[olt_line(450.0)], &cands) {
            GatewayNeed::Blocked { need, own_best, model, cap, why } => {
                assert_eq!(need, 450.0);
                assert_eq!(own_best, 400.0);
                assert_eq!(model.as_deref(), Some("GW-A"));
                assert_eq!(cap, Some(500.0));
                assert!(why.contains("报价单"), "要说清差在哪：{why}");
            }
            other => panic!("应判 Blocked，实际 {other:?}"),
        }
    }

    #[test]
    fn 锁不成也要说清三要素_库里没有任何机型写明可扩到该容量() {
        let cands = vec![
            olt_cand("OLT-400", 900.0, 400.0, None, None),
            olt_cand("OLT-300", 700.0, 300.0, Some(400.0), Some("GW-A")),
        ];
        match decide_gateway(&[olt_line(450.0)], &cands) {
            GatewayNeed::Blocked { model, cap, why, .. } => {
                assert!(model.is_none(), "没有能扩到 450 的型号，就不许点名一个");
                assert!(cap.is_none());
                assert!(why.contains("官网"), "要说清是官网口径不支持：{why}");
            }
            other => panic!("应判 Blocked，实际 {other:?}"),
        }
    }

    #[test]
    fn 锁定结论只带型号与需求_容量由真正选中的那台给() {
        // round 248 Q1①：这里带 cap 就会「拿最便宜空壳机箱的 500 当整机口径」，
        // 而真正选中装配件时是 800——同一屏两个数。所以 Locked 只带 need。
        let cands = vec![
            olt_cand("OLT-400", 900.0, 400.0, Some(500.0), Some("GW-A")),
            plain_cand("GW-A", "gateway"),
        ];
        match decide_gateway(&[olt_line(450.0)], &cands) {
            GatewayNeed::Locked { model, need, .. } => {
                assert_eq!(model, "GW-A");
                assert_eq!(need, 450.0, "需求是 450，不能拿容量冒充需求");
            }
            other => panic!("应判 Locked，实际 {other:?}"),
        }
    }

    #[test]
    fn 自身够但本单选不出来_仍要锁网关() {
        // round 248 Q2 的可证伪构造：库里有台自身 500，但只有 2 个分光口，接不下本单 15 台分光器。
        // 旧判据「库里有谁够」会判 NotNeeded，整条配网关的路被静默关掉。
        let mut enough_but_unusable = olt_cand("OLT-500-TINY", 5000.0, 500.0, None, None);
        enough_but_unusable
            .supply
            .insert("pon_split_ports".into(), 2.0);
        // 供给与证据一起改：只改 supply 不改 facts，triage 仍按旧证据判「够」——这正是 D-554 那个坑
        if let Some(f) = enough_but_unusable
            .facts
            .iter_mut()
            .find(|f| f.slot == "pon_split_ports")
        {
            f.value = Some(2.0);
        }
        let cands = vec![
            enough_but_unusable,
            olt_cand("OLT-400", 900.0, 400.0, Some(500.0), Some("GW-A")),
            plain_cand("GW-A", "gateway"),
        ];
        match decide_gateway(&[olt_line(450.0)], &cands) {
            GatewayNeed::Locked { model, .. } => assert_eq!(model, "GW-A"),
            other => panic!("自身够但选不出来时必须仍走配网关，实际 {other:?}"),
        }
    }

    #[test]
    fn 网关在库里但品类未定_不许锁并要说清() {
        // round 248 Q1③：原来只判「cands 里有这个 sku」，而 cands 含品类未定的候选，
        // 于是「上一行说已锁定、下一行说这层可选 0」。
        let mut gw = plain_cand("GW-A", "gateway");
        gw.cls = None;
        let cands = vec![olt_cand("OLT-400", 900.0, 400.0, Some(500.0), Some("GW-A")), gw];
        match decide_gateway(&[olt_line(450.0)], &cands) {
            GatewayNeed::Blocked { model, why, .. } => {
                assert_eq!(model.as_deref(), Some("GW-A"));
                assert!(why.contains("选不出成品"), "要说清是选不出来，不是没买：{why}");
            }
            other => panic!("应判 Blocked，实际 {other:?}"),
        }
    }

    #[test]
    fn 回填不得低于本单需求_低容量机不许被放过() {
        // 页脚承诺「行注有效值 < 需求时本档不出价」——靠的不是渲染，是回填这一步就 continue。
        // 若哪天有人把 `if cap < points { continue; }` 删掉，这条会红。
        let mut cands = vec![olt_cand("OLT-400", 900.0, 400.0, Some(440.0), Some("GW-A"))];
        let n = apply_gateway_capacity(&mut cands, "GW-A", 450.0);
        assert_eq!(n, 0, "配套容量 440 不够 450，不许回填");
        assert_eq!(cands[0].supply.get("onu_access_max").copied(), Some(400.0));
        assert!(cands[0].gateway_lock.is_none());
        let j = ictwb_match::judge_all(
            &[Requirement { slot: "onu_access_max".into(), kind: Kind::AtLeast(450.0) }],
            &cands[0].facts,
        );
        assert!(!j.blocked.is_empty(), "没回填就必须被硬约束挡住，不能静默放行");
    }

    #[test]
    fn 只回填被锁定的那台网关_别的型号一台都不许动() {
        let mut cands = vec![
            olt_cand("OLT-400A", 900.0, 400.0, Some(800.0), Some("GW-A")),
            olt_cand("OLT-400B", 800.0, 400.0, Some(900.0), Some("GW-B")),
        ];
        apply_gateway_capacity(&mut cands, "GW-A", 500.0);
        assert_eq!(cands[0].supply.get("onu_access_max").copied(), Some(800.0));
        assert_eq!(cands[1].supply.get("onu_access_max").copied(), Some(400.0), "锁 A 不许顺手抬 B");
        assert!(cands[1].gateway_lock.is_none());
    }

    // round 299（review 297 必修③）：这两句话原来是写死在 bin 里的，没有任何回归能锁住。
    // 现在按「全库台数」分两句，两个分支各锁一条，措辞改了单测就红。
    #[test]
    fn 零台可选_库里同品类还有货时说不是品类没货() {
        // review 298 P3 之后品类名走中文：原来是「库里 217 台 gateway 成品」，客户看不懂。
        let s = empty_layer_sentence(Some("gateway"), 217);
        assert!(s.contains("库里 217 台网关成品"), "{s}");
        assert!(!s.contains("gateway"), "不许把英文品类名甩给客户：{s}");
        assert!(s.contains("不是品类没货"), "{s}");
        assert!(!s.contains("库里**没有"), "库里明明有 217 台，不能说没有：{s}");
    }

    #[test]
    fn 零台可选_库里真没这个品类时才说品类没货() {
        // `camera` 是库外物料、品类表里没有中文名，这时原样露出比瞎翻译安全。
        let s = empty_layer_sentence(Some("camera"), 0);
        assert!(s.contains("库里**没有camera品类的成品**"), "{s}");
        assert!(!s.contains("不是品类没货"), "{s}");
    }

    // 台数口径：必须能区分「同品类台数」与「淘汰台数」。217 与 88 是 review 297 实测到的
    // 两个数（同一份数据下 blocked 会因品类不符涨到 88，全库 gateway 是 217），句子挡住的是
    // 「把 88 写成同品类」这一类错误。
    #[test]
    fn 零台可选_台数取全库不取淘汰数() {
        let many = empty_layer_sentence(Some("switch"), 212);
        let few = empty_layer_sentence(Some("switch"), 3);
        assert!(many.contains("212 台"), "{many}");
        assert!(!many.contains("212 台 switch 成品全被硬约束淘汰"), "不能把台数说成「全被硬约束淘汰」：{many}");
        assert!(few.contains("3 台"), "{few}");
    }

    // round 300：clamp 的口径必须与被它改写的门槛同口径（都数 `copper_ports`）。
    // 反例就是「8 电 + 4 光」的网关：旧实现认为最宽 12 口，把门槛压到 12，
    // 可没有一台网关有 12 个电口 → 整层 0 候选、整单不可交付。
    fn gw(sku: &str, cls: &str, cu: f64, fib: f64, f10: f64) -> Cand {
        let mut supply = Supply::new();
        supply.insert("copper_ports".into(), cu);
        if fib > 0.0 {
            supply.insert("fiber_ports".into(), fib);
        }
        if f10 > 0.0 {
            supply.insert("fiber_10g_ports".into(), f10);
        }
        Cand {
            sku: sku.into(),
            series: None,
            cls: Some(cls.into()),
            price: 1.0,
            cost: 1.0,
            grade: ictwb_schema::Grade::E1,
            supply,
            facts: vec![],
            assembly: None,
            over: Vec::new(),
            no_engine: false,
            gateway_model: None,
            gateway_lock: None,
        }
    }

    #[test]
    fn 网关最宽口数_压门槛只用下联电口_不把光口算进门槛() {
        let a = gw("GW-FIBER-RICH", "gateway", 8.0, 2.0, 2.0);
        let b = gw("GW-COPPER-WIDE", "gateway", 10.0, 0.0, 0.0);
        let (copper, total) = gateway_widest_ports(&[a, b]);
        assert_eq!(copper, 10.0, "压门槛的数只能来自真实存在的电口数");
        assert_eq!(total, 12.0, "总口数（含光口）另算，只用于措辞");
    }

    #[test]
    fn 网关最宽口数_非网关候选不算进来() {
        let sw = gw("SW-48", "switch", 48.0, 0.0, 0.0);
        let g = gw("GW-1", "gateway", 9.0, 0.0, 0.0);
        assert_eq!(gateway_widest_ports(&[sw, g]), (9.0, 9.0));
    }

    #[test]
    fn 库里品类台数_数品类表不数候选池() {
        let mut m = std::collections::BTreeMap::new();
        m.insert("A".to_string(), "switch".to_string());
        m.insert("B".to_string(), "switch".to_string());
        m.insert("C".to_string(), "onu".to_string());
        assert_eq!(count_class(&m, "switch"), 2);
        assert_eq!(count_class(&m, "onu"), 1);
        assert_eq!(count_class(&m, "camera"), 0);
    }

    // review 303 P3①：两条路（百兆说明 / 零台可选）共用同一句，漂移 0 时不许出声。
    #[test]
    fn 品类表漂移提醒_零台不出声_有漂移说清按库算() {
        assert_eq!(drift_notice("gateway", 0), None);
        let s = drift_notice("fe_switch", 3).expect("有漂移就该出声");
        assert!(s.contains("表里有 3 台百兆交换机在库里不是成品"), "{s}");
        assert!(s.contains("台数按库算"), "{s}");
        assert!(s.contains("该重跑品类生成脚本"), "{s}");
        assert!(!s.contains("fe_switch"), "不许把英文品类名甩给客户：{s}");
    }

    // review 299 P3①：没有品类时不许拼出「库里 N 台 这个 成品」。
    #[test]
    fn 零台可选_没指定品类时措辞不说这个() {
        let s = empty_layer_sentence(None, 5);
        assert!(s.contains("库里 5 台该品类成品"), "{s}");
        assert!(!s.contains("台 这个"), "{s}");
        let s0 = empty_layer_sentence(None, 0);
        assert!(s0.contains("库里**没有该品类的成品**"), "{s0}");
        // 句中「这个品类没货」是正常措辞；不许出现的是「没有 这个 品类的成品」这种拼接。
        assert!(!s0.contains("没有 这个"), "{s0}");
    }

    #[test]
    fn port_ledger_line_shows_physical_ports_for_selected_machine() {
        // round 444（P3-427-3）：被**选中**的机器也要说清物理口，不能只在淘汰时提复用。
        let s = crate::plan::port_ledger_line(8.0, 24.0, 8.0, 0.0).expect("有复用口就必须出声");
        assert!(s.contains("物理口 24"), "{s}");
        assert!(s.contains("二选一"), "要说清复用口只能当电口或光口之一：{s}");
        // 没复用口：不掺这句
        assert!(crate::plan::port_ledger_line(24.0, 4.0, 0.0, 0.0).is_none());
        // 复用口比两边都多（脏数据）：不许算出负数物理口
        let dirty = crate::plan::port_ledger_line(2.0, 2.0, 9.0, 0.0).expect("仍要出声");
        assert!(dirty.contains("物理口 0"), "{dirty}");
    }

    #[test]
    fn port_ledger_line_splits_gigabit_and_ten_gig_combo_in_one_line() {
        // round 446（P3-445-3）：万兆复用**不许**混进千兆那笔减法，但也**不许**另起一行。
        // 一台「8 电 + 24 千兆光（含 8 复用）+ 4 万兆复用」真实物理口是 24（千兆侧）+ 万兆侧另算。
        let s = crate::plan::port_ledger_line(8.0, 24.0, 8.0, 4.0).expect("两侧都有复用就必须出声");
        assert!(s.contains("物理口 24"), "千兆账只减千兆复用，不许被万兆影响：{s}");
        assert!(s.contains("4 个万兆光电复用口"), "万兆那一段必须单独写出来：{s}");
        assert_eq!(s.matches('；').count(), 1, "两段之间只用一个分号，仍是一行：{s}");
        // 只有万兆复用：千兆那段不出现（不许打「电口 0 + 千兆光口 0 − …」这种空账）
        let only10 = crate::plan::port_ledger_line(0.0, 0.0, 0.0, 4.0).expect("只有万兆复用也要出声");
        assert!(!only10.contains("物理口"), "{only10}");
        assert!(only10.contains("4 个万兆光电复用口"), "{only10}");
    }

    #[test]
    fn port_budget_note_names_combo_when_ports_run_out() {
        // round 442（P3-441-2）：24 千兆 SFP（含 8 复用）+ 8 电口，客户要 24 光 + 4 电。
        // 判据吃槽位 id：文案怎么改都不影响（这正是 P2-442-1 要的）。
        let slots = vec!["port_budget".to_string()];
        let note = crate::plan::port_budget_note(&slots, 8.0, 24.0, 8.0).expect("必须出声");
        assert!(note.contains("光电复用口"), "要说清复用关系：{note}");
        assert!(note.contains("共用物理口"), "要说清共用：{note}");
        assert!(note.contains("物理口只有 24 个"), "要给出真实物理口数：{note}");

        // 没有复用口：不许编理由
        assert!(crate::plan::port_budget_note(&slots, 8.0, 24.0, 0.0).is_none());
        // 不是因为端口合计被判死：不掺这一句（旧写法按文案「端口合计」认槽位，这里会误触发）
        assert!(crate::plan::port_budget_note(&["copper_ports".to_string()], 8.0, 24.0, 8.0).is_none());
        // 槽位列表里既有别的、又含 port_budget：仍要出声
        let mixed = vec!["copper_ports".to_string(), "port_budget".to_string()];
        assert!(crate::plan::port_budget_note(&mixed, 8.0, 24.0, 8.0).is_some());
    }

}

/// round 564（D-721）：需求写「N 个电口」时，这 N 个口必须能跑千兆。
/// 单独成模块：构造器要「指定端口构成」的候选，与 `mod tests` 里按价格造的候选不是一路。
#[cfg(test)]
mod copper_gig_tests {
    use super::*;

    fn sw(sku: &str, facts: &[(&str, f64)]) -> Cand {
        let mut supply = Supply::new();
        let mut fs = Vec::new();
        for (k, v) in facts {
            supply.insert((*k).to_string(), *v);
            fs.push(ictwb_match::Fact {
                slot: (*k).to_string(),
                value: Some(*v),
                tier: None,
                grade: ictwb_evidence::Grade::E1,
                manual_entry: false,
                verified: true,
            });
        }
        Cand {
            sku: sku.into(),
            series: None,
            cls: Some("switch".into()),
            price: 100.0,
            cost: 80.0,
            grade: ictwb_schema::Grade::E1,
            supply,
            facts: fs,
            assembly: None,
            over: Vec::new(),
            no_engine: false,
            gateway_model: None,
            gateway_lock: None,
        }
    }

    fn line(need: f64, pinned: Vec<String>) -> LineSpec {
        LineSpec {
            auto_added: false,
            label: "接入".into(),
            class: Some("switch".into()),
            qty: 1,
            hard: vec![Requirement { slot: "copper_ports".into(), kind: Kind::AtLeast(need) }],
            expect: vec![],
            models: pinned,
            need_poe_budget: false,
            layer: Some("access".into()),
        }
    }

    // 案例5 的真值：26 口里 25 个百兆，只有 1 个千兆 + 1 个复用口——接 24 口千兆需求必须被拦住。
    #[test]
    fn a_26_port_switch_with_one_gigabit_port_cannot_serve_24_gigabit_demand() {
        let c = sw("百兆26口", &[("copper_ports", 26.0), ("copper_gige_ports", 1.0), ("combo_ports", 1.0)]);
        let t = triage(&line(24.0, vec![]), std::slice::from_ref(&c));
        assert_eq!(t.ok.len(), 0, "只有 2 个千兆口，接不了 24 口：{:?}", t.ok.len());
        assert_eq!(t.blocked, 1);
    }

    // 反例①：2.5G 电口 + 千兆电口凑够口数必须放行（D-514 的注释就是为这条写的，取窄会误杀）。
    #[test]
    fn a_2_5g_model_with_few_gigabit_ports_still_passes() {
        let c = sw("2.5G 六口", &[("copper_ports", 6.0), ("copper_gige_ports", 1.0), ("copper_2_5g_ports", 5.0)]);
        let t = triage(&line(6.0, vec![]), std::slice::from_ref(&c));
        assert_eq!(t.ok.len(), 1, "1 千兆 + 5 个 2.5G 口够 6 口：blocked={}", t.blocked);
    }

    // 反例②：客户自己点名要百兆机 → 不判（他有意要百兆）。
    #[test]
    fn a_named_fe_switch_line_is_not_judged() {
        let mut c = sw("百兆26口", &[("copper_ports", 26.0), ("copper_gige_ports", 1.0)]);
        c.cls = Some("fe_switch".into());
        let mut l = line(24.0, vec![]);
        l.class = Some("fe_switch".into());
        let t = triage(&l, std::slice::from_ref(&c));
        assert_eq!(t.blocked, 0, "点名百兆的单不许被这条拦住");
    }

    // 反例③：点名了这台机器（停售替换、老单复现）→ 不判，客户的选择优先。
    #[test]
    fn a_pinned_model_is_not_judged() {
        let c = sw("百兆26口", &[("copper_ports", 26.0), ("copper_gige_ports", 1.0)]);
        let t = triage(&line(24.0, vec!["百兆26口".into()]), std::slice::from_ref(&c));
        assert_eq!(t.blocked, 0, "点名层不许被这条拦住");
    }

    // 反例④：三个速率列都缺值 → 不判（缺值不制造假淘汰，R-11）。
    #[test]
    fn missing_speed_columns_are_not_judged() {
        let c = sw("只有总口数", &[("copper_ports", 26.0)]);
        let t = triage(&line(24.0, vec![]), std::slice::from_ref(&c));
        assert_eq!(t.blocked, 0, "速率列缺值不许当百兆处理：blocked={}", t.blocked);
    }
}


#[cfg(test)]
mod remediation_policy_tests {
    use super::*;

    fn c(sku: &str, poe_ports: f64, budget: Option<f64>) -> Cand {
        let mut supply = Supply::new();
        if poe_ports > 0.0 {
            supply.insert("poe".into(), poe_ports);
        }
        if let Some(b) = budget {
            supply.insert("poe_budget_w".into(), b);
        }
        Cand {
            sku: sku.into(),
            series: None,
            cls: Some("switch".into()),
            price: 1.0,
            cost: 1.0,
            grade: ictwb_schema::Grade::E1,
            supply,
            facts: vec![],
            assembly: None,
            over: Vec::new(),
            no_engine: false,
            gateway_model: None,
            gateway_lock: None,
        }
    }

    #[test]
    fn low_power_poe_is_filtered_by_lp_marking_only() {
        // D-810：低功率只认型号命名里的 `-LP` 标记（低功率 PoE 系列），-P 是全功率 PoE。
        assert!(is_low_power_poe(&c("ACME-SW-24-LP", 24.0, Some(370.0))));
        assert!(is_low_power_poe(&c("ACME-SW-8-LP", 8.0, Some(90.0))));
        // 全功率 -P：整机总预算低于「口数×15.4W×0.9」不是低功率，只是总预算约束。
        assert!(!is_low_power_poe(&c("ACME-SW-24-P", 24.0, Some(230.0))));
        assert!(!is_low_power_poe(&c("ACME-SW-24-P", 24.0, Some(180.0))));
        assert!(!is_low_power_poe(&c("ACME-SW-48-P", 48.0, Some(370.0))));
        assert!(!is_low_power_poe(&c("ACME-SW-8-P", 8.0, Some(80.0))));
        // 非 LP 型号也同样不按总预算推断低功率。
        assert!(!is_low_power_poe(&c("ACME-SW-24", 24.0, Some(180.0))));
    }

    #[test]
    fn industrial_and_monitoring_keywords_are_recognised() {
        let demand = Demand {
            title: "8口千兆交换机 支持宽温".into(),
            lines: vec![],
            rules: vec![],
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: false,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
        };
        assert!(demand_requests_industrial(&demand));
        let demand = Demand {
            title: "24口PoE交换机".into(),
            lines: vec![],
            rules: vec![],
            ctx: Default::default(),
            poe_load_w: None,
            optical_ok: false,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
        };
        assert!(!demand_requests_industrial(&demand));
        assert!(!demand_is_monitoring(&demand));
        let demand = Demand { title: "24口PoE交换机 接摄像头".into(), ..demand };
        assert!(demand_is_monitoring(&demand));
    }
}


#[cfg(test)]
mod title_fallback_tests {
    use super::parse_demand;

    #[test]
    fn filename_title_does_not_lock_managed_pool() {
        for title in ["plan_vlan.csv", "plan_acl.csv", "三层.csv"] {
            let j = format!(
                r#"{{"title":"{}","lines":[{{"label":"接入","class":"switch","qty":1,"hard":[{{"slot":"copper_ports","at_least":24}}]}}]}}"#,
                title
            );
            let d = parse_demand(&j).expect("中性 JSON 要能解析");
            assert!(
                !d.ctx.contains_key("managed_lines"),
                "文件名/标题里的 vlan 不许把整单锁成网管：{title}"
            );
        }
        let j = r#"{"title":"24口交换机 支持VLAN ACL","lines":[{"label":"接入","class":"switch","qty":1,"managed_only":true,"hard":[{"slot":"copper_ports","at_least":24}]}]}"#;
        let d = parse_demand(j).expect("行级 managed_only 的 JSON 要能解析");
        assert!(d.ctx.contains_key("managed_lines"), "行级 VLAN/ACL 仍要锁网管");
    }
}

#[cfg(test)]
mod d786_verified_filter_tests {
    use super::*;
    use std::collections::BTreeMap;

    fn mem_db() -> ictwb_db::Db {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let reg = ictwb_registry::Registry::load(root.join("core/registry/slot-registry.yaml"))
            .expect("槽位表");
        let db = ictwb_db::Db::open_in_memory(&reg.to_schema()).expect("开内存库");
        db.connection()
            .execute(
                "INSERT INTO quote_file (quote_file_id, brand, file_sha256, column_map_json) \
                 VALUES ('qf','XX','x','{}')",
                [],
            )
            .expect("quote_file");
        db
    }

    fn add_sku(db: &ictwb_db::Db, id: &str, note: &str) {
        db.connection()
            .execute(
                "INSERT INTO sku (sku_id, brand, role, price, cost, quote_file_id, note) \
                 VALUES (?1,'XX','finished',100.0,50.0,'qf',?2)",
                rusqlite::params![id, note],
            )
            .expect("sku");
    }

    fn add_param(db: &ictwb_db::Db, id: &str, slot: &str, raw: &str, verified: i64, manual: i64) {
        db.connection()
            .execute(
                "INSERT INTO sku_param (sku_model, slot_id, normalization_target_version, \
                 param_value_raw, norm_value, source_url, fetched_at, source_type, \
                 verified, manual_entry, evidence_grade) \
                 VALUES (?1,?2,1,?3,?3,'','2026-12-18','official_field',?4,?5,'E1')",
                rusqlite::params![id, slot, raw, verified, manual],
            )
            .expect("sku_param");
    }

    #[test]
    fn 产品描述不再决定网管与工业标记() {
        let db = mem_db();
        add_sku(&db, "NOTE-ONLY", "工业级 宽温 IP40 三冗余 导轨 网管 三层");
        let cs = load_candidates(&db, &BTreeMap::new(), true);
        let c = cs.iter().find(|c| c.sku == "NOTE-ONLY").expect("候选");
        assert!(c.supply.get("__managed").is_none(), "产品描述里的网管不能当依据（R-04）");
        assert!(c.supply.get("__industrial").is_none(), "产品描述里的工业级不能当依据（R-04）");
    }

    #[test]
    fn 已验证官网字段派生网管与工业标记() {
        let db = mem_db();
        add_sku(&db, "VERIFIED", "描述里一个字都没写");
        add_param(&db, "VERIFIED", "web_managed", "true", 1, 0);
        add_param(&db, "VERIFIED", "industrial_grade", "true", 1, 0);
        add_sku(&db, "UNVERIFIED", "描述里也没写");
        add_param(&db, "UNVERIFIED", "web_managed", "true", 0, 0);
        add_param(&db, "UNVERIFIED", "industrial_grade", "true", 1, 1);
        let cs = load_candidates(&db, &BTreeMap::new(), true);
        let v = cs.iter().find(|c| c.sku == "VERIFIED").expect("候选");
        assert_eq!(v.supply.get("__managed").copied(), Some(1.0));
        assert_eq!(v.supply.get("__industrial").copied(), Some(1.0));
        let u = cs.iter().find(|c| c.sku == "UNVERIFIED").expect("候选");
        assert!(u.supply.get("__managed").is_none(), "未验证行不得派生网管");
        assert!(u.supply.get("__industrial").is_none(), "人工未核验行不得派生工业");
    }
}


#[cfg(test)]
mod d823_wan_bandwidth_tests {
    use super::*;

    fn demand_with_gateway() -> Demand {
        parse_demand(
            r#"{"title":"外网宽带测试","lines":[
                {"label":"出口网关","class":"gateway","qty":1,"hard":[]},
                {"label":"接入交换机","class":"switch","qty":2,"hard":[{"slot":"copper_ports","at_least":24}]}
            ]}"#,
        )
        .expect("demand")
    }

    fn rates(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| s.to_string()).collect()
    }

    fn gateway(d: &Demand) -> &LineSpec {
        d.lines.iter().find(|l| l.class.as_deref() == Some("gateway")).expect("网关层")
    }

    fn at_least(line: &LineSpec, slot: &str) -> Option<f64> {
        line.hard.iter().find_map(|r| match &r.kind {
            Kind::AtLeast(v) if r.slot == slot => Some(*v),
            _ => None,
        })
    }

    #[test]
    fn two_gigabit_lines_need_two_gigabit_ports_not_25g() {
        let mut d = demand_with_gateway();
        let notes = set_wan_bandwidth(&mut d, &rates(&["1000", "1000"]), &[]);
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(d.ctx.get("wan_bandwidth_mbps").map(String::as_str), Some("2000"));
        assert_eq!(d.ctx.get("wan_line_rates_mbps").map(String::as_str), Some("1000,1000"));
        let msg = apply_wan_bandwidth(&mut d).expect("应给出外网宽带门槛说明");
        assert!(msg.contains("1000 / 1000") && msg.contains("2 个千兆电口"), "{msg}");
        let gw = gateway(&d);
        assert_eq!(at_least(gw, "copper_ports"), Some(2.0), "两路 1000M 各占一个千兆电口：{:?}", gw.hard);
        assert!(gw.hard.iter().all(|r| r.slot != "copper_2_5g_ports"), "两路 1000M 不该卡 2.5G：{:?}", gw.hard);
    }

    #[test]
    fn single_2000mbps_line_requires_one_25g_port() {
        let mut d = demand_with_gateway();
        set_wan_bandwidth(&mut d, &rates(&["2000"]), &[]);
        let msg = apply_wan_bandwidth(&mut d).expect("应给出外网宽带门槛说明");
        assert!(msg.contains("2000") && msg.contains("1 个 2.5G 电口"), "{msg}");
        let gw = gateway(&d);
        assert_eq!(at_least(gw, "copper_2_5g_ports"), Some(1.0), "{:?}", gw.hard);
        assert_eq!(at_least(gw, "copper_ports"), Some(1.0), "{:?}", gw.hard);
    }

    #[test]
    fn two_2000mbps_lines_require_two_25g_ports() {
        let mut d = demand_with_gateway();
        set_wan_bandwidth(&mut d, &rates(&["2000", "2000"]), &[]);
        let msg = apply_wan_bandwidth(&mut d).unwrap();
        assert!(msg.contains("2 个 2.5G 电口"), "{msg}");
        let gw = gateway(&d);
        assert_eq!(at_least(gw, "copper_2_5g_ports"), Some(2.0), "{:?}", gw.hard);
        assert_eq!(at_least(gw, "copper_ports"), Some(2.0), "{:?}", gw.hard);
    }

    #[test]
    fn broadband_and_leased_lines_are_counted_per_line_not_summed() {
        let mut d = demand_with_gateway();
        set_wan_bandwidth(&mut d, &rates(&["1000"]), &rates(&["1000"]));
        assert_eq!(d.ctx.get("wan_bandwidth_mbps").map(String::as_str), Some("2000"));
        assert_eq!(d.ctx.get("wan_line_rates_mbps").map(String::as_str), Some("1000,1000"));
        let msg = apply_wan_bandwidth(&mut d).unwrap();
        assert!(msg.contains("2 个千兆电口"), "{msg}");
        let gw = gateway(&d);
        assert_eq!(at_least(gw, "copper_ports"), Some(2.0));
        assert!(gw.hard.iter().all(|r| r.slot != "copper_2_5g_ports"));
        assert!(gw.hard.iter().all(|r| r.slot != "fiber_10g_ports"));
    }

    #[test]
    fn three_gigabit_lines_require_three_ports_not_10g() {
        let mut d = demand_with_gateway();
        set_wan_bandwidth(&mut d, &rates(&["1000", "1000", "1000"]), &[]);
        let msg = apply_wan_bandwidth(&mut d).unwrap();
        assert!(msg.contains("3 个千兆电口"), "{msg}");
        let gw = gateway(&d);
        assert_eq!(at_least(gw, "copper_ports"), Some(3.0));
        assert!(gw.hard.iter().all(|r| r.slot != "fiber_10g_ports"));
    }

    #[test]
    fn single_4000mbps_line_requires_10g_fiber() {
        let mut d = demand_with_gateway();
        set_wan_bandwidth(&mut d, &rates(&["4000"]), &[]);
        let msg = apply_wan_bandwidth(&mut d).unwrap();
        assert!(msg.contains("4000") && msg.contains("万兆光口"), "{msg}");
        let gw = gateway(&d);
        assert_eq!(at_least(gw, "fiber_10g_ports"), Some(1.0), "{:?}", gw.hard);
        assert!(gw.hard.iter().all(|r| r.slot != "copper_ports"));
    }

    #[test]
    fn single_12000mbps_line_requires_40g_fiber() {
        let mut d = demand_with_gateway();
        set_wan_bandwidth(&mut d, &rates(&["12000"]), &[]);
        let msg = apply_wan_bandwidth(&mut d).unwrap();
        assert!(msg.contains("40G"), "{msg}");
        let gw = gateway(&d);
        assert_eq!(at_least(gw, "fiber_40g_ports"), Some(1.0));
    }

    #[test]
    fn mixed_gigabit_and_25g_lines_count_each_port_tier() {
        let mut d = demand_with_gateway();
        set_wan_bandwidth(&mut d, &rates(&["1000", "2000"]), &[]);
        let msg = apply_wan_bandwidth(&mut d).unwrap();
        assert!(msg.contains("2 个电口（其中 1 个 2.5G 电口）"), "{msg}");
        let gw = gateway(&d);
        assert_eq!(at_least(gw, "copper_ports"), Some(2.0));
        assert_eq!(at_least(gw, "copper_2_5g_ports"), Some(1.0));
    }

    #[test]
    fn blank_lease_rate_is_skipped_and_announced() {
        let mut d = demand_with_gateway();
        let notes = set_wan_bandwidth(&mut d, &rates(&["1000"]), &rates(&["", "2000"]));
        assert!(notes.iter().any(|n| n.contains("专线第 1 条未填速率")), "{notes:?}");
        assert_eq!(d.ctx.get("wan_line_rates_mbps").map(String::as_str), Some("1000,2000"));
        assert_eq!(d.ctx.get("wan_bandwidth_mbps").map(String::as_str), Some("3000"));
    }

    #[test]
    fn blank_broadband_rate_defaults_to_1000() {
        let mut d = demand_with_gateway();
        set_wan_bandwidth(&mut d, &rates(&["1000", ""]), &[]);
        assert_eq!(d.ctx.get("wan_line_rates_mbps").map(String::as_str), Some("1000,1000"));
        apply_wan_bandwidth(&mut d).unwrap();
        let gw = gateway(&d);
        assert_eq!(at_least(gw, "copper_ports"), Some(2.0));
        assert!(gw.hard.iter().all(|r| r.slot != "copper_2_5g_ports"));
    }

    #[test]
    fn apply_without_gateway_line_says_it_was_not_used() {
        let mut d = parse_demand(
            r#"{"title":"单层","lines":[{"label":"接入交换机","class":"switch","qty":2,"hard":[{"slot":"copper_ports","at_least":24}]}]}"#,
        )
        .unwrap();
        set_wan_bandwidth(&mut d, &rates(&["1000", "1000"]), &[]);
        let msg = apply_wan_bandwidth(&mut d).unwrap();
        assert!(msg.contains("没有出口网关层"), "{msg}");
    }

    #[test]
    fn broadband_alone_adds_gateway_and_applies_per_line_ports() {
        let mut d = parse_demand(
            r#"{"title":"单层","lines":[{"label":"接入交换机","class":"switch","qty":2,"hard":[{"slot":"copper_ports","at_least":24}]}]}"#,
        )
        .unwrap();
        set_wan_bandwidth(&mut d, &rates(&["1000", "1000"]), &[]);
        let msg = ensure_gateway(&mut d, &[]).expect("有外网宽带应补出口网关");
        assert!(msg.contains("外网宽带"), "{msg}");
        let gw = d.lines.iter().find(|l| l.class.as_deref() == Some("gateway")).expect("网关层");
        assert!(gw.label.contains("按外网宽带补的"), "{}", gw.label);
        apply_wan_bandwidth(&mut d).unwrap();
        let gw = gateway(&d);
        assert!(at_least(gw, "copper_ports").unwrap_or(0.0) >= 2.0, "{:?}", gw.hard);
        assert!(gw.hard.iter().all(|r| r.slot != "copper_2_5g_ports"));
    }

    #[test]
    fn existing_lower_threshold_is_raised_to_line_count() {
        let mut d = parse_demand(
            r#"{"title":"外网宽带测试","lines":[
                {"label":"出口网关","class":"gateway","qty":1,"hard":[{"slot":"copper_2_5g_ports","at_least":1}]}
            ]}"#,
        )
        .unwrap();
        set_wan_bandwidth(&mut d, &rates(&["2000", "2000"]), &[]);
        let msg = apply_wan_bandwidth(&mut d).unwrap();
        assert!(msg.contains("2 个 2.5G 电口"), "{msg}");
        assert_eq!(at_least(gateway(&d), "copper_2_5g_ports"), Some(2.0));
    }

    #[test]
    fn legacy_total_only_ctx_is_treated_as_one_line() {
        let mut d = demand_with_gateway();
        d.ctx.insert("wan_bandwidth_mbps".into(), "2000".into());
        let msg = apply_wan_bandwidth(&mut d).unwrap();
        assert!(msg.contains("1 个 2.5G 电口"), "{msg}");
        assert_eq!(at_least(gateway(&d), "copper_2_5g_ports"), Some(1.0));
    }
}

#[cfg(test)]
mod tier_tradeoff_tests {
    use super::*;

    fn sw_cand(sku: &str, cost: f64, managed: bool, poe: bool, f10g: bool) -> Cand {
        let mut supply = Supply::new();
        supply.insert("copper_ports".into(), 24.0);
        if managed {
            supply.insert("__managed".into(), 1.0);
        }
        if poe {
            supply.insert("poe_budget_w".into(), 370.0);
        }
        if f10g {
            supply.insert("fiber_10g_ports".into(), 2.0);
        }
        Cand {
            sku: sku.into(),
            series: None,
            cls: Some("switch".into()),
            price: cost * 2.0,
            cost,
            grade: ictwb_schema::Grade::E1,
            supply,
            facts: vec![ictwb_match::Fact {
                slot: "copper_ports".into(),
                value: Some(24.0),
                tier: None,
                grade: ictwb_evidence::Grade::E1,
                manual_entry: false,
                verified: true,
            }],
            assembly: None,
            over: Vec::new(),
            no_engine: false,
            gateway_model: None,
            gateway_lock: None,
        }
    }

    fn gw_cand(
        sku: &str,
        cost: f64,
        capacity: f64,
        wireless: bool,
        sdwan_branches: f64,
        sdwan_cameras: f64,
    ) -> Cand {
        let mut supply = Supply::new();
        supply.insert("copper_ports".into(), 5.0);
        supply.insert("client_capacity".into(), capacity);
        supply.insert("sdwan".into(), 1.0);
        supply.insert("sdwan_branches".into(), sdwan_branches);
        supply.insert("sdwan_camera_endpoints".into(), sdwan_cameras);
        supply.insert("sdwan_throughput_mbps".into(), 300.0);
        if wireless {
            supply.insert("wifi_standard".into(), 6.0);
            supply.insert("wifi_rate_mbps".into(), 2976.0);
        }
        Cand {
            sku: sku.into(),
            series: None,
            cls: Some("gateway".into()),
            price: cost * 2.0,
            cost,
            grade: ictwb_schema::Grade::E1,
            facts: supply
                .iter()
                .map(|(slot, v)| ictwb_match::Fact {
                    slot: slot.clone(),
                    value: Some(*v),
                    tier: None,
                    grade: ictwb_evidence::Grade::E1,
                    manual_entry: false,
                    verified: true,
                })
                .collect(),
            supply,
            assembly: None,
            over: Vec::new(),
            no_engine: false,
            gateway_model: None,
            gateway_lock: None,
        }
    }

    fn one_gateway_demand(title: &str, extra_hard: Vec<Requirement>) -> Demand {
        let mut hard = vec![
            Requirement { slot: "sdwan".into(), kind: Kind::AtLeast(1.0) },
            Requirement { slot: "sdwan_camera_endpoints".into(), kind: Kind::AtLeast(6.0) },
            Requirement { slot: "copper_ports".into(), kind: Kind::AtLeast(2.0) },
        ];
        hard.extend(extra_hard);
        Demand {
            title: title.into(),
            lines: vec![LineSpec {
                label: "门店出口网关".into(),
                class: Some("gateway".into()),
                qty: 1,
                hard,
                expect: Vec::new(),
                models: Vec::new(),
                need_poe_budget: false,
                layer: None,
                auto_added: false,
            }],
            rules: Vec::new(),
            ctx: BTreeMap::new(),
            poe_load_w: None,
            optical_ok: false,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
        }
    }

    fn one_switch_demand(title: &str) -> Demand {
        Demand {
            title: title.into(),
            lines: vec![LineSpec {
                label: "有线接入".into(),
                class: Some("switch".into()),
                qty: 1,
                hard: vec![Requirement { slot: "copper_ports".into(), kind: Kind::AtLeast(24.0) }],
                expect: Vec::new(),
                models: Vec::new(),
                need_poe_budget: false,
                layer: None,
                auto_added: false,
            }],
            rules: Vec::new(),
            ctx: BTreeMap::new(),
            poe_load_w: None,
            optical_ok: false,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
        }
    }

    #[test]
    fn single_line_switch_balanced_is_managed_and_performance_is_fast() {
        let d = one_switch_demand("24口交换机");
        let cands = vec![
            sw_cand("A-NON", 349.0, false, false, false),
            sw_cand("B-MAN", 519.0, true, false, false),
            sw_cand("C-POE", 1210.0, true, true, false),
            sw_cand("Z-FAST", 881.0, true, false, true),
        ];
        let cfg = ictwb_scoring::Config::default();
        let known = ictwb_match::rule_text::Known { slots: &[], models: &[] };
        let (_, sets, _) = plan_all_tiers_full(&d, &cands, &cfg, &known, None, &[], &Rig::none());
        let pick = |t: Tier| sets.iter().find(|s| s.tier == t).and_then(|s| s.rows.first()).map(|r| r.cand.sku.clone());
        assert_eq!(pick(Tier::Economy).as_deref(), Some("A-NON"));
        assert_eq!(pick(Tier::Balanced).as_deref(), Some("B-MAN"), "均衡档不能还是非网管");
        assert_eq!(pick(Tier::Performance).as_deref(), Some("Z-FAST"), "性能档优先万兆上联、不带没要求的 PoE");
    }

    #[test]
    fn gateway_without_wireless_request_never_picks_wifi_router() {
        // D-875：只做 SD-WAN 出口、没要无线时，便宜 / 带机量更高的无线网关不能进来。
        let d = one_gateway_demand("异地组网门店出口网关", Vec::new());
        let cands = vec![
            gw_cand("GW-WIFI-CHEAP", 300.0, 160.0, true, 32.0, 60.0),
            gw_cand("GW-WIRED-A", 520.0, 100.0, false, 32.0, 60.0),
            gw_cand("GW-WIRED-B", 719.0, 200.0, false, 32.0, 60.0),
            gw_cand("GW-WIRED-C", 772.0, 200.0, false, 64.0, 150.0),
        ];
        let cfg = ictwb_scoring::Config::default();
        let known = ictwb_match::rule_text::Known { slots: &[], models: &[] };
        let (_, sets, _) = plan_all_tiers_full(&d, &cands, &cfg, &known, None, &[], &Rig::none());
        for set in &sets {
            let sku = set.rows[0].cand.sku.as_str();
            assert_ne!(sku, "GW-WIFI-CHEAP", "{}档不得配无需求的无线网关", set.tier.label());
            assert!(!set.rows[0].cand.supply.contains_key("wifi_standard"));
        }
    }

    #[test]
    fn gateway_with_explicit_wireless_request_can_pick_wifi_router() {
        // 明写无线路由 / 带无线时放开无线网关。
        let d = one_gateway_demand("无线路由器", Vec::new());
        let cands = vec![
            gw_cand("GW-WIFI-A", 300.0, 160.0, true, 32.0, 60.0),
            gw_cand("GW-WIRED-A", 520.0, 160.0, false, 32.0, 60.0),
        ];
        let cfg = ictwb_scoring::Config::default();
        let known = ictwb_match::rule_text::Known { slots: &[], models: &[] };
        let (_, sets, _) = plan_all_tiers_full(&d, &cands, &cfg, &known, None, &[], &Rig::none());
        let econ = sets
            .iter()
            .find(|s| s.tier == Tier::Economy)
            .map(|s| s.rows[0].cand.sku.clone());
        assert_eq!(econ.as_deref(), Some("GW-WIFI-A"), "明确要无线时应可选无线网关");
    }

    #[test]
    fn explicit_ac_below_tier_threshold_is_dropped_and_gateway_manages_aps() {
        let mut d = one_gateway_demand("17台AP + 2.5G路由器(AC管理)", Vec::new());
        d.lines.insert(
            0,
            LineSpec {
                label: "AP".into(),
                class: Some("ap".into()),
                qty: 17,
                hard: Vec::new(),
                expect: Vec::new(),
                models: Vec::new(),
                need_poe_budget: false,
                layer: None,
                auto_added: false,
            },
        );
        d.lines.push(LineSpec {
            label: "AC控制器".into(),
            class: Some("ac".into()),
            qty: 1,
            hard: Vec::new(),
            expect: Vec::new(),
            models: Vec::new(),
            need_poe_budget: false,
            layer: None,
            auto_added: false,
        });
        let mut ap = sw_cand("AP-1", 200.0, false, false, false);
        ap.cls = Some("ap".into());
        let mut ac = sw_cand("AC-BIG", 3000.0, false, false, false);
        ac.cls = Some("ac".into());
        ac.supply.insert("mesh_managed_devices".into(), 500.0);
        let mut gw = gw_cand("GW-2G5-AC", 500.0, 100.0, false, 32.0, 60.0);
        gw.supply.insert("ac_wall_aps".into(), 128.0);
        gw.supply.insert("ac_normal_aps".into(), 64.0);
        let cands = vec![ap, ac, gw];
        let cfg = ictwb_scoring::Config::default();
        let known = ictwb_match::rule_text::Known { slots: &[], models: &[] };
        let (_, sets, notices) = plan_all_tiers_full(&d, &cands, &cfg, &known, None, &[], &Rig::none());
        assert_eq!(sets.len(), 3);
        for set in &sets {
            assert!(
                !set.rows.iter().any(|r| r.cand.cls.as_deref() == Some("ac")),
                "{}档 17 台 AP 未达阈值，不应出现独立 AC",
                set.tier.label()
            );
            assert!(
                set.rows.iter().any(|r| r.cand.sku == "GW-2G5-AC"),
                "{}档应由网关内置 AC 管理 AP",
                set.tier.label()
            );
        }
        assert!(
            notices.iter().any(|n| n.contains("未达独立 AC 阈值") && n.contains("网关内置 AC")),
            "{notices:?}"
        );

        // 达到性能档阈值 100 台时，性能档允许保留显式 AC 行。
        let mut d100 = d.clone();
        d100.lines[0].qty = 100;
        let (_, sets100, _) = plan_all_tiers_full(
            &d100,
            &cands,
            &cfg,
            &known,
            None,
            &[],
            &Rig::none(),
        );
        let perf = sets100.iter().find(|s| s.tier == Tier::Performance).expect("性能档");
        assert!(
            perf.rows.iter().any(|r| r.cand.cls.as_deref() == Some("ac")),
            "100 台 AP 达到性能档阈值，应保留显式 AC"
        );
        let econ = sets100.iter().find(|s| s.tier == Tier::Economy).expect("经济档");
        assert!(
            !econ.rows.iter().any(|r| r.cand.cls.as_deref() == Some("ac")),
            "100 台 AP 未达经济档 200 阈值，经济档不应配独立 AC"
        );
    }

    #[test]
    fn explicit_non_managed_keeps_balanced_exception() {
        let d = one_switch_demand("24口非网管交换机");
        let cands = vec![
            sw_cand("A-NON", 349.0, false, false, false),
            sw_cand("B-MAN", 519.0, true, false, false),
        ];
        let cfg = ictwb_scoring::Config::default();
        let known = ictwb_match::rule_text::Known { slots: &[], models: &[] };
        let (_, sets, _) = plan_all_tiers_full(&d, &cands, &cfg, &known, None, &[], &Rig::none());
        let bal = sets.iter().find(|s| s.tier == Tier::Balanced).and_then(|s| s.rows.first()).map(|r| r.cand.sku.clone());
        assert_eq!(bal.as_deref(), Some("A-NON"), "客户明说非网管时不强制网管机型");
    }

    fn auto_sub(from: &str, to: &str, scope: &str) -> BTreeMap<String, Vec<Sub>> {
        let mut subs: BTreeMap<String, Vec<Sub>> = BTreeMap::new();
        subs.insert(
            from.to_ascii_uppercase(),
            vec![Sub {
                from: from.into(),
                to: to.into(),
                relation: "successor".into(),
                scope: scope.into(),
                note: None,
            }],
        );
        subs
    }

    #[test]
    fn global_auto_substitution_never_outputs_original_model() {
        // 单行无点名交换机：最便宜的原型号被设为「自动替换」后，经济档也不能再选它
        let d = one_switch_demand("24口交换机");
        let cands = vec![
            sw_cand("A-OLD", 349.0, false, false, false),
            sw_cand("B-NEW", 519.0, true, false, false),
            sw_cand("Z-FAST", 881.0, true, false, true),
        ];
        let subs = auto_sub("A-OLD", "B-NEW", "auto");
        let cfg = ictwb_scoring::Config::default();
        let known = ictwb_match::rule_text::Known { slots: &[], models: &[] };
        let (_, sets, _) = plan_all_tiers_full(&d, &cands, &cfg, &known, Some(&subs), &[], &Rig::none());
        for set in &sets {
            assert!(
                set.rows.iter().all(|r| !r.cand.sku.eq_ignore_ascii_case("A-OLD")),
                "{} 档不许输出被自动替换的原型号",
                set.tier.label()
            );
        }
        let econ = sets.iter().find(|s| s.tier == Tier::Economy).and_then(|s| s.rows.first()).map(|r| r.cand.sku.clone());
        assert_eq!(econ.as_deref(), Some("B-NEW"), "经济档应落到替代后的型号");
    }

    #[test]
    fn global_auto_substitution_only_applies_to_auto_scope_and_follows_chains() {
        let cands = vec![
            sw_cand("A-OLD", 349.0, false, false, false),
            sw_cand("B-MID", 519.0, true, false, false),
            sw_cand("C-FINAL", 881.0, true, false, true),
        ];
        // 仅「仅做提示」的 ask 不参与全局替换
        let ask = auto_sub("A-OLD", "B-MID", "ask");
        let kept = apply_auto_substitutions(&cands, &ask);
        assert!(kept.iter().any(|c| c.sku == "A-OLD"), "ask 只提示，不能强制替换");
        // 链式自动替换 A→B→C，只允许最终目标 C 出现
        let mut chain = auto_sub("A-OLD", "B-MID", "auto");
        chain.extend(auto_sub("B-MID", "C-FINAL", "auto"));
        let mapped = apply_auto_substitutions(&cands, &chain);
        assert!(mapped.iter().all(|c| c.sku == "C-FINAL"), "链式替换只保留最终目标：{:?}", mapped.iter().map(|c| &c.sku).collect::<Vec<_>>());
        // 循环 A→B→A：不输出任何一台
        let mut cycle = auto_sub("A-OLD", "B-MID", "auto");
        cycle.extend(auto_sub("B-MID", "A-OLD", "auto"));
        let cyc = apply_auto_substitutions(&cands, &cycle);
        assert!(cyc.iter().all(|c| c.sku == "C-FINAL"), "循环替代的原型号必须全部剔除");
    }
}

#[cfg(test)]
mod tolerance_policy_tests {
    use super::*;

    fn sw(sku: &str, cu: f64, fi: f64, poe_w: f64, cost: f64) -> Cand {
        let mut supply = Supply::new();
        supply.insert("copper_ports".into(), cu);
        supply.insert("fiber_ports".into(), fi);
        supply.insert("poe".into(), 8.0);
        supply.insert("poe_budget_w".into(), poe_w);
        let facts: Vec<ictwb_match::Fact> = supply
            .iter()
            .map(|(slot, v)| ictwb_match::Fact {
                slot: slot.clone(),
                value: Some(*v),
                tier: None,
                grade: to_evidence(ictwb_schema::Grade::E1),
                manual_entry: false,
                verified: true,
            })
            .collect();
        Cand {
            sku: sku.into(),
            series: None,
            cls: Some("switch".into()),
            price: cost * 2.0,
            cost,
            grade: ictwb_schema::Grade::E1,
            supply,
            facts,
            assembly: None,
            over: Vec::new(),
            no_engine: false,
            gateway_model: None,
            gateway_lock: None,
        }
    }

    fn small_poe_line() -> LineSpec {
        LineSpec {
            auto_added: false,
            label: "8口POE交换机".into(),
            class: Some("switch".into()),
            qty: 1,
            hard: vec![
                Requirement { slot: "poe_budget_w".into(), kind: Kind::AtLeast(125.0) },
                Requirement { slot: "poe".into(), kind: Kind::Present },
                Requirement { slot: "copper_ports".into(), kind: Kind::AtLeast(9.0) },
                Requirement { slot: "fiber_ports".into(), kind: Kind::AtLeast(1.0) },
            ],
            expect: vec![],
            models: vec![],
            need_poe_budget: false,
            layer: None,
        }
    }

    #[test]
    fn tiny_poe_switch_accepts_9_plus_1_to_8_plus_2_and_notes_deviation() {
        let l = small_poe_line();
        let c = sw("MODEL-0370", 8.0, 2.0, 120.0, 399.0);
        let t = triage(&l, std::slice::from_ref(&c));
        assert_eq!(t.ok.len(), 1, "8+2、120W 应进入容差候选：blocked={}", t.blocked);
        assert_eq!(t.ok[0].sku, "MODEL-0370");
        let note = hard_tolerance_deviation_note(&l, &c, f64::INFINITY).expect("应生成偏离说明");
        assert!(note.contains("电口少1个（实配8，清单要求9，少11.1%）"), "{note}");
        assert!(note.contains("光口多1个（实配2，清单要求1，多100.0%）"), "{note}");
        assert!(note.contains("PoE总功率少5W（实配120W，清单要求125W，少4.0%）"), "{note}");
        assert!(note.starts_with("[偏离]"), "{note}");
    }

    #[test]
    fn tiny_poe_switch_rejects_power_short_over_10_percent_or_no_extra_fiber() {
        let l = small_poe_line();
        let low_power = sw("LOW-POWER", 8.0, 2.0, 110.0, 399.0);
        assert!(triage(&l, std::slice::from_ref(&low_power)).ok.is_empty(), "110W 低于125W 的90%，不能放行");
        let no_extra_fiber = sw("8+1", 8.0, 1.0, 125.0, 399.0);
        assert!(triage(&l, std::slice::from_ref(&no_extra_fiber)).ok.is_empty(), "没有多出的SFP光口不能拿8+1冒充9+1");
    }

    #[test]
    fn port_swap_tolerance_does_not_apply_to_large_switch_lines() {
        let mut l = small_poe_line();
        l.hard = vec![
            Requirement { slot: "poe_budget_w".into(), kind: Kind::AtLeast(370.0) },
            Requirement { slot: "copper_ports".into(), kind: Kind::AtLeast(24.0) },
            Requirement { slot: "fiber_ports".into(), kind: Kind::AtLeast(2.0) },
        ];
        let c = sw("20+4", 20.0, 4.0, 370.0, 1000.0);
        assert!(triage(&l, std::slice::from_ref(&c)).ok.is_empty(), "24电口行不能拿少 4 个电口换光口");
    }

    #[test]
    fn generic_tolerance_accepts_five_percent_even_with_close_compliant_alternative() {
        let l = small_poe_line();
        let five = sw("FIVE", 8.0, 2.0, 119.0, 399.0); // 119/125 = 少 4.8%
        let compliant = sw("MID", 9.0, 1.0, 125.0, 500.0); // 成本只高 25.3%
        let t = triage(&l, &[five.clone(), compliant]);
        assert!(t.ok.iter().any(|c| c.sku == "FIVE"), "5% 以内应放行");
        assert!(tier_accepts_candidate(Tier::Economy, &l, &five));
        assert!(tier_accepts_candidate(Tier::Balanced, &l, &five));
        assert!(!tier_accepts_candidate(Tier::Performance, &l, &five), "性能档不接收容差");
        let note = hard_tolerance_deviation_note(&l, &five, 500.0).expect("应有偏离说明");
        assert!(note.contains("PoE总功率少6W（实配119W，清单要求125W，少4.8%）"), "{note}");
        assert!(note.contains("5% 以内直接接受"), "{note}");
    }

    #[test]
    fn ten_percent_tolerance_requires_compliant_cost_over_fifty_percent_higher() {
        let l = small_poe_line();
        let eight = sw("EIGHT", 8.0, 2.0, 115.0, 399.0); // 少 8%
        let close = sw("CLOSE", 9.0, 1.0, 125.0, 500.0); // 合规但成本只高 25.3%
        let t_close = triage(&l, &[eight.clone(), close]);
        assert!(t_close.ok.iter().all(|c| c.sku != "EIGHT"), "成本差不足 50% 时 8% 偏离不能放行");
        assert!(t_close.ok.iter().any(|c| c.sku == "CLOSE"));

        let far = sw("FAR", 9.0, 1.0, 125.0, 700.0); // 高 75.4% > 50%
        let t_far = triage(&l, &[eight.clone(), far]);
        assert!(t_far.ok.iter().any(|c| c.sku == "EIGHT"), "成本差 >50% 时 8% 偏离应放行");
        let note = hard_tolerance_deviation_note(&l, &eight, 700.0).expect("应有偏离说明");
        assert!(note.contains("换型号成本价差 >50% 放宽到 10%"), "{note}");
        assert!(note.contains("合规替代成本价高 75%"), "{note}");
    }

    #[test]
    fn no_compliant_candidate_allows_extended_tolerance_with_note() {
        let l = small_poe_line();
        let eight = sw("NOPLAIN", 8.0, 2.0, 115.0, 399.0);
        let t = triage(&l, std::slice::from_ref(&eight));
        assert!(t.ok.iter().any(|c| c.sku == "NOPLAIN"));
        let note = hard_tolerance_deviation_note(&l, &eight, f64::INFINITY).expect("应有偏离说明");
        assert!(note.contains("库内无完全合规型号可比"), "{note}");
    }
}
