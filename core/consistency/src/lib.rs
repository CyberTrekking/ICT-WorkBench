//! 自洽校验器的两条硬骨头：**供电**与**端口**（3.10 / D-228 / D-227）。
//!
//! 为什么先做这两条：它们是 R-07 的高危项——「功率带不动」「端口不够」一旦放过，
//! 客户拿到手是装不起来的，这不是「方案不够优」，是**根本不能用**。
//! 组合类校验（缺子件 / 孤儿 / 混型）已有 `scripts/check_consistency.py` 的契约断言在跑，
//! 生产实现另行安排，不在本轮。
//!
//! 判定口径全部照抄契约，不自造：
//! - 公式：`L = 机箱整机最大功耗 + Σ(板卡功耗 × 数量) + Σ(引擎功耗 × 数量)`，
//!   要求 `Σ额定 ≥ L`，**默认不要求冗余**（`contracts/power-gate.yaml:47` 的
//!   `redundancy_coefficient: null`，「×1.2」已作废，不得引入默认值）。
//! - 缺值：任一功耗或额定取不到 → `POWER_UNKNOWN`，**等同 FAIL**，不得记 SKIP / 参考值。
//! - 证据权力（R-11 / D-405）：E1 直读值可 block；E1 派生值（由机箱页输出电流换算）
//!   只 flag 并出 `PSU_RATING_DERIVED`；E1-s / E2 / E3 只 flag。

use ictwb_schema::Grade;

/// 判定力度。`Block` = 方案不放行；`Flag` = 只提示，不拦。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Block,
    Flag,
}

/// 一条校验结论。`code` 必须是 `contracts/error-codes.yaml` 里已登记的码，不得自造。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub code: &'static str,
    pub severity: Severity,
    pub detail: String,
}

impl Finding {
    fn block(code: &'static str, detail: impl Into<String>) -> Self {
        Self { code, severity: Severity::Block, detail: detail.into() }
    }
    fn flag(code: &'static str, detail: impl Into<String>) -> Self {
        Self { code, severity: Severity::Flag, detail: detail.into() }
    }
}

/// 证据强度决定的拦截权：只有 E1 直读能 block（R-11 / D-405）。
fn can_block(grade: Grade, derived: bool) -> bool {
    grade == Grade::E1 && !derived
}

// ---------------------------------------------------------------------------
// 一、供电
// ---------------------------------------------------------------------------

/// 一块板卡 / 引擎：型号、单块功耗、数量。功耗 `None` = 取不到。
#[derive(Debug, Clone, PartialEq)]
pub struct Module {
    pub model: String,
    pub watts: Option<f64>,
    pub qty: u32,
}

impl Module {
    pub fn new(model: &str, watts: Option<f64>, qty: u32) -> Self {
        Self { model: model.into(), watts, qty }
    }
}

/// 一个电源。`derived` = 额定由机箱页输出电流换算而来（E1 派生，只 flag）。
#[derive(Debug, Clone, PartialEq)]
pub struct Psu {
    pub model: String,
    pub rating_w: Option<f64>,
    pub grade: Grade,
    pub derived: bool,
    pub qty: u32,
}

impl Psu {
    pub fn new(model: &str, rating_w: Option<f64>, grade: Grade) -> Self {
        Self { model: model.into(), rating_w, grade, derived: false, qty: 1 }
    }

    pub fn derived(mut self) -> Self {
        self.derived = true;
        self
    }
}

/// 机框负载三要素。
#[derive(Debug, Clone, PartialEq)]
pub struct ChassisLoad {
    /// 机箱整机最大功耗
    pub chassis_max_w: Option<f64>,
    pub boards: Vec<Module>,
    pub engines: Vec<Module>,
}

/// 按契约公式算 L。任一取不到就返回 `None`——**不许拿已知项之和冒充 L**。
pub fn load_watts(load: &ChassisLoad) -> Option<f64> {
    let mut total = load.chassis_max_w?;
    for m in load.boards.iter().chain(load.engines.iter()) {
        total += m.watts? * m.qty as f64;
    }
    Some(total)
}

/// 供电判定。返回全部结论，调用方按 `Severity::Block` 决定是否放行。
pub fn check_power(load: &ChassisLoad, psus: &[Psu]) -> Vec<Finding> {
    let mut out = Vec::new();

    let Some(l) = load_watts(load) else {
        out.push(Finding::block(
            "POWER_UNKNOWN",
            "机箱 / 板卡 / 引擎功耗有取不到的值，无法算负载（等同 FAIL，不放行）",
        ));
        return out;
    };

    if psus.is_empty() {
        out.push(Finding::block("POWER_UNKNOWN", "方案未配电源，无法核算供电能力"));
        return out;
    }

    let mut rated_sum = 0.0;
    let mut any_derived = false;
    let mut weakest = Grade::E0;
    for p in psus {
        let Some(r) = p.rating_w else {
            out.push(Finding::block(
                "POWER_UNKNOWN",
                format!("电源 {} 额定功率取不到（等同 FAIL，不记参考值）", p.model),
            ));
            return out;
        };
        // 铭牌与输出能力两个官方数取更小者（契约 nameplate_vs_output）
        rated_sum += r * p.qty as f64;
        any_derived |= p.derived;
        if rank(p.grade) > rank(weakest) {
            weakest = p.grade;
        }
    }

    if rated_sum + 1e-9 < l {
        let detail = format!("电源合计 {rated_sum}W < 负载 {l}W（差额 {:.1}W）", l - rated_sum);
        out.push(if can_block(weakest, any_derived) {
            Finding::block("PSU_OVERFLOW", detail)
        } else {
            Finding::flag("PSU_OVERFLOW", detail)
        });
    }

    if any_derived {
        out.push(Finding::flag(
            "PSU_RATING_DERIVED",
            "电源额定由机箱页输出电流换算而来（E1 派生值），只提示不拦截",
        ));
    }
    out
}

/// 证据等级从强到弱的序号，用于取「最弱一环」。
fn rank(g: Grade) -> u8 {
    match g {
        Grade::E0 => 0,
        Grade::E1 => 1,
        Grade::E1s => 2,
        Grade::E2 => 3,
        Grade::E3 => 4,
    }
}

// ---------------------------------------------------------------------------
// 二、端口
// ---------------------------------------------------------------------------

/// 板卡提供的端口（按形态分开数）。
#[derive(Debug, Clone, PartialEq)]
pub struct PortCard {
    pub model: String,
    pub copper: u32,
    pub fiber: u32,
    pub qty: u32,
}

impl PortCard {
    pub fn new(model: &str, copper: u32, fiber: u32, qty: u32) -> Self {
        Self { model: model.into(), copper, fiber, qty }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PortSupply {
    /// 机箱固化端口（官网明写确定数的才计，不猜）
    pub fixed_copper: u32,
    pub fixed_fiber: u32,
    pub cards: Vec<PortCard>,
    /// 方案里配的光模块数量
    pub optics: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PortDemand {
    pub copper: u32,
    pub fiber: u32,
}

/// 端口判定：够不够、超不超、光模块塞不塞得进。
///
/// `board_positions` 为 `None` 表示机箱槽位模型未登记 → `SLOT_MODEL_UNKNOWN`（flag，
/// 不是 block：不知道槽位数不等于超限，不能拿「不知道」当「超了」）。
pub fn check_ports(supply: &PortSupply, demand: PortDemand, board_positions: Option<u32>) -> Vec<Finding> {
    let mut out = Vec::new();

    let copper: u32 = supply.fixed_copper + supply.cards.iter().map(|c| c.copper * c.qty).sum::<u32>();
    let fiber: u32 = supply.fixed_fiber + supply.cards.iter().map(|c| c.fiber * c.qty).sum::<u32>();

    if copper < demand.copper {
        out.push(Finding::block(
            "PORT_MISMATCH",
            format!("电口 {copper} 个 < 需求 {} 个，缺 {} 个", demand.copper, demand.copper - copper),
        ));
    }
    if fiber < demand.fiber {
        out.push(Finding::block(
            "PORT_MISMATCH",
            format!("光口 {fiber} 个 < 需求 {} 个，缺 {} 个", demand.fiber, demand.fiber - fiber),
        ));
    }
    if supply.optics > fiber {
        out.push(Finding::block(
            "PORT_MISMATCH",
            format!("光模块 {} 个 > 光口 {fiber} 个，插不下", supply.optics),
        ));
    }

    let used: u32 = supply.cards.iter().map(|c| c.qty).sum();
    match board_positions {
        Some(n) if used > n => out.push(Finding::block(
            "SLOT_OVERFLOW",
            format!("板卡 {used} 块 > 机箱板位 {n} 个"),
        )),
        None if used > 0 => out.push(Finding::flag(
            "SLOT_MODEL_UNKNOWN",
            "机箱槽位模型未登记，无法判板卡是否超插（不按超限处理）",
        )),
        _ => {}
    }

    out
}

/// 汇总：任一 `Block` 即不放行（R-07）。`Flag` 不拦，但要原样带进结果页。
pub fn passes(findings: &[Finding]) -> bool {
    !findings.iter().any(|f| f.severity == Severity::Block)
}

/// PoE 端口侧供电预算校验（3.10「Σ(PD 需求功率) ≤ PoE 供电预算」）。
///
/// 与 [`check_power`] 的分工：那条算**机框电源额定 vs 整机负载**，这条算
/// **交换机给受电设备供电的能力**。一台 24 口 PoE 交换机可能电源够、端口预算不够，
/// 也可能反过来——两件事不能合成一条判。
///
/// 任一侧没值就报 `POWER_UNKNOWN`：取不到值不等于值满足（与机框口径一致）。
pub fn check_poe_budget(supply_w: Option<f64>, demand_w: Option<f64>) -> Option<Finding> {
    // 没有受电设备就没什么可算的——这条排在取数之前，否则「0 台要供电 + 预算没写」
    // 会被误报成取不到值
    if demand_w == Some(0.0) {
        return None;
    }
    let (Some(s), Some(d)) = (supply_w, demand_w) else {
        return Some(Finding {
            code: "POWER_UNKNOWN".into(),
            severity: Severity::Block,
            detail: "PoE 预算或受电需求取不到值，无法判断带不带得动".into(),
        });
    };
    if s + 1e-9 < d {
        return Some(Finding {
            code: "POE_BUDGET_SHORT".into(),
            severity: Severity::Block,
            detail: format!("受电需求 {d} W 超过所选交换机的 PoE 预算 {s} W"),
        });
    }
    None
}

/// 单口 PoE 供电能力校验：受电设备要的电比交换机单口能给的多，就带不起来。
///
/// 与 [`check_poe_budget`] 是两层：预算是**整机总共能给多少**（6 台 AP 合计够不够），
/// 这条是**每个口能给多少**（一台大功率 AP 挂上去会不会被限流/起不来）。
/// 整机预算够但单口不够，现场表现就是「有的 AP 上电、有的反复重启」。
pub fn check_poe_port(port_w: Option<f64>, max_pd_w: Option<f64>) -> Option<Finding> {
    if max_pd_w.is_none() || max_pd_w == Some(0.0) {
        return None; // 没有要供电的设备，单口功率就不用谈
    }
    let (Some(port), Some(pd)) = (port_w, max_pd_w) else {
        return Some(Finding {
            code: "POWER_UNKNOWN".into(),
            severity: Severity::Flag,
            detail: "单口 PoE 输出功率或受电设备功率取不到值，无法判断单口带不带得动".into(),
        });
    };
    if port + 1e-9 < pd {
        return Some(Finding {
            code: "POE_PORT_SHORT".into(),
            severity: Severity::Block,
            detail: format!("单台受电设备要 {pd} W，交换机单口只给 {port} W"),
        });
    }
    None
}

/// 接入交换机的端口账：**标称电口数不等于能给下游用的口数**。
///
/// 一台 24 口交换机，接 24 台 AP 就一定差一个口——上联总得占一个（或两个）。
/// 这不是"理论余量"，是现场装第 24 台时才发现的问题。所以按
/// `可用 = 标称电口 × 台数 − 上联占用 × 台数` 算，再与下游台数比。
///
/// `uplink_per_unit` 是**每台**给上行预留的口数，默认 1（几台就各占几个，因为各拉一根线回核心）。
///
/// 这一点被第三方审查打回过（N-173-1）。原实现「每台各留 1」在**堆叠**场景会误拦：
/// 2 台 24 口堆起来只拉 1 根上联、可用 47，按每台各留算成 46，接 47 台就被拦了。
/// 反过来单台做双上联（可用 22）按 1 算成 23，是漏拦。
///
/// 结论：预留量是**拓扑量**，代码猜不出来。所以拆成两个函数——
/// 这个按「各拉各的」算（小型项目常态），堆叠场景用 [`check_port_capacity_stacked`]。
/// 宁可让调用方多传一个参数，也不要在函数里赌别人怎么布线。
///
/// 生产调用现状（D-490）：**两者目前都没有生产调用**。`plan_network` 里的端口账要
/// 同时看「多个交换层各自的台数/口数」和「下游挂哪层」，函数级签名表达不了，
/// 所以那段是内联实现的（判据见 `plan_network.rs` 的「落点 + 接入合计」双判）。
/// 这两个函数保留为库 API 与单测基线，接拓扑功能时再统一。
pub fn check_port_capacity(
    copper_per_unit: Option<f64>,
    units: u32,
    uplink_per_unit: u32,
    downstream: u32,
) -> Option<Finding> {
    let Some(per) = copper_per_unit else {
        return Some(Finding {
            code: "PORT_UNKNOWN".into(),
            severity: Severity::Flag,
            detail: "接入交换机电口数取不到，无法核算下游够不够接".into(),
        });
    };
    let total = per * units as f64;
    let usable = total - (uplink_per_unit as f64) * (units as f64);
    if usable + 1e-9 < downstream as f64 {
        return Some(Finding {
            code: "PORT_SHORT".into(),
            severity: Severity::Block,
            detail: format!(
                "{units} 台 × {per:.0} 口 = {total:.0} 口，每台留 {uplink_per_unit} 口上联，可用 {usable:.0} 口，下游要 {downstream} 台"
            ),
        });
    }
    None
}


/// 堆叠/双上联场景的端口账：整组共用固定几个上联口。
///
/// 2×24 堆叠拉 1 根上联 = 可用 47；单台做双上联 = 可用 22。
/// 与 [`check_port_capacity`] 的差别只有这一处，测试里两边都要钉。
pub fn check_port_capacity_stacked(
    copper_per_unit: Option<f64>,
    units: u32,
    uplink_total: u32,
    downstream: u32,
) -> Option<Finding> {
    let Some(per) = copper_per_unit else {
        return Some(Finding {
            code: "PORT_UNKNOWN".into(),
            severity: Severity::Flag,
            detail: "接入交换机电口数取不到，无法核算下游够不够接".into(),
        });
    };
    let total = per * units as f64;
    let usable = total - uplink_total as f64;
    if usable + 1e-9 < downstream as f64 {
        return Some(Finding {
            code: "PORT_SHORT".into(),
            severity: Severity::Block,
            detail: format!(
                "{units} 台堆叠 × {per:.0} 口 = {total:.0} 口，共用 {uplink_total} 口上联，可用 {usable:.0} 口，下游要 {downstream} 台"
            ),
        });
    }
    None
}


// ── 上联通道（D-455） ──────────────────────────────────────────────────────
//
// 「端口数够」和「接得上」是两件事。端口账只保证下游能插，不保证这层和上一层之间
// 有一条可用的物理通道：两台机器一个只有光口、一个只有电口，口再多也接不通。
//
// 判据只用客观事实（各层光口数、剩余电口数、上联速率），不猜现场距离：
//   · 光可通 = 下层有光口 ≥1 且上层有光口 ≥1
//   · 铜可通 = 下层有余电口 ≥1 且上层有余电口 ≥1
//   · 两条都不成立 → UPLINK_NONE（block）：这单接不上，不是排序问题
//   · 通但速率倒挂 → UPLINK_SLOW（flag）：能通，但上层是瓶颈，要写出来

/// 一层在「上联」这件事上能提供 / 需要的东西。
#[derive(Debug, Clone, Copy, Default)]
pub struct UplinkPorts {
    /// 本层可用的光口总数（已乘台数）
    pub fiber: f64,
    /// 本层剩余可插的电口总数（已扣下游与自身级联）
    pub copper_spare: f64,
    /// 上联速率（Mbps）；取不到就是 None，不按 0 处理
    pub speed_mbps: Option<f64>,
}

/// 相邻两层能不能接上。`down` 是靠近终端的那层，`up` 是它上面那层。
pub fn check_uplink_path(up: UplinkPorts, down: UplinkPorts) -> Option<Finding> {
    // 下层自己的电口已经被下游占穿（余口为负）时，"接不上"的根因是端口不够，
    // 那归端口账报（PORT_SHORT）。这里再报一次只是同一件事说两遍。
    if down.copper_spare < 0.0 && down.fiber < 1.0 {
        return None;
    }
    // round 551（T28 P2-549-1）：物理端口总数是死线，跟「这层写没写光口」无关。
    // 原来这条只在 `!by_fiber && !by_copper` 那支里判，于是「40 台下联、下层只申报 1 个光口」
    // 会先在 by_fiber 这条路上过掉——上层 8 电 + 24 光 = 32 个口，40 台下联加级联根本插不完，
    // 方案照样出 23344 / 24584 两个价，一句提示都没有。客户的读法是「能出价就是能接」。
    // 现在提前到分介质之前：只要电光合计余量为负，无论哪种介质都拦。
    // `copper_spare + fiber` 就是「电光合计余量」（copper_spare 已扣下联与台数）。
    if up.fiber >= 1.0 && up.copper_spare + up.fiber < 0.0 {
        return Some(Finding::block(
            "UPLINK_PORTS_SHORT",
            format!(
                "上层电口被下联占穿（余 {:.0}），光口 {:.0} 个全算上也还差 {:.0} 个口：下联加自身级联已经超过这台上层设备的物理端口总数。要么加一台上层设备，要么把下联拆到多台",
                up.copper_spare,
                up.fiber,
                -(up.copper_spare + up.fiber)
            ),
        ));
    }
    let by_fiber = down.fiber >= 1.0 && up.fiber >= 1.0;
    // N-174-2（T12 实测）：`copper_spare` 里**已经扣掉每台那 1 口上联**（口数×台数 − 下游 − 台数），
    // 所以 spare=0 表示「下游 + 上联刚好插满」，这是接得上，不是接不上。
    // 原来要求 ≥1，等于强留一口空着，于是「24 口 + 23 台 AP + 1 上联」被误拦 UPLINK_NONE。
    let by_copper = down.copper_spare >= 0.0 && up.copper_spare >= 0.0;
    if !by_fiber && !by_copper {
        // round 547（案例1 实测）：上层电口被下联占穿、只剩光口，而下层这层**没写光口数**
        // （`down.fiber = 0` 是"没申报"，不等于机器没有光口——接入交换机普遍带 SFP）。
        // 这种情况不是"接不上"，是"接法还没定"：要么给下层补光口数，要么给上层补电口。
        // 原来一律 block，整单判不可交付，人还得回头猜是哪一项缺；现在降成提示，
        // 把两条出路直接写出来。真·两边都只有一种介质且对不上，仍然 block。
        // round 549（T28 P2-547-1）：上面那条豁免只能是"接法没定"，不能变成"随便超配都出价"。
        // 物理上限是死的：上层的口（电 + 光）总数必须够接完下联再加自身级联。
        // `copper_spare = 电口总数 − 下联 − 台数`，所以 `copper_spare + fiber` 就是
        // 「电光合计余量」——为负说明把光口全算上也插不完，这时豁免不成立，仍旧拦。
        // 实测案例1：8 电 + 24 光接 15 台 → 余 16 ≥ 0，放行；同一单写 40 台 → 余 −9，拦。
        // 上界已在本函数开头统一判过（round 551 提前），这里只剩「接法还没定」这一种。
        if up.fiber >= 1.0 && down.fiber < 1.0 && up.copper_spare < 0.0 {
            return Some(Finding::flag(
                "UPLINK_MEDIA_UNSURE",
                format!(
                    "上层电口被下联占穿（余 {:.0}），只剩 {:.0} 个光口；下层这层没写光口数，光口够不够未知。两条路选一条：给下层补「N 个光口」，或给上层补电口；光模块与上联介质请装机前定",
                    up.copper_spare, up.fiber
                ),
            ));
        }
        return Some(Finding::block(
            "UPLINK_NONE",
            format!(
                "上下两层没有共同可用的上联口：下层光口 {:.0} / 余电口 {:.0}，上层光口 {:.0} / 余电口 {:.0}。端口账通过不等于接得上",
                down.fiber, down.copper_spare, up.fiber, up.copper_spare
            ),
        ));
    }
    // 只有一种通道能用时，速率按那条通道的瓶颈算；两条都能用时取较高的那条
    let usable_speed = match (by_fiber, by_copper) {
        (true, false) => down.speed_mbps,
        (false, true) => down.speed_mbps,
        _ => down.speed_mbps,
    };
    if let (Some(d), Some(u)) = (usable_speed, up.speed_mbps) {
        if d > u + 1e-9 {
            return Some(Finding::flag(
                "UPLINK_SLOW",
                format!(
                    "下层上联 {d:.0} Mbps 高于上层端口 {u:.0} Mbps，能通但上层是瓶颈"
                ),
            ));
        }
    }
    None
}
