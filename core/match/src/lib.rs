//! 硬约束判定：**三值**，不是二值。
//!
//! 这一层只回答一个问题：**「这台设备满足这条硬约束吗」**——`满足` / `不满足` / `证据不足`。
//! 它不打分、不排序、不生成三档、不做自洽校验（那些是 `scoring` / `tier` / `consistency`）。
//!
//! 为什么必须三值（D-105 / R-11 的直接后果）：
//! - 把「证据不足」当「不满足」→ 会把官网没写清楚的设备全淘汰，R 门禁口径被污染；
//! - 把「证据不足」当「满足」→ 会把没验证的设备推荐出去，比漏配更贵的错。
//! 所以第三条腿必须存在，而且**必须带原因**，否则下游没法分辨「进人工」还是「直接淘汰」。
//!
//! 证据权力（判据写死在这里，不散落到调用方）：
//! | 等级 | 能判「满足」 | 能判「不满足」 | 依据 |
//! |---|---|---|---|
//! | `E0` | 能 | 能 | 多源直读 |
//! | `E1` | 能 | 能 | 单源官网结构化直读（R-11：E1 直读值可 block） |
//! | `E1-s` | 能 | **不能** | 人工补录无淘汰权（D-105 / 旧 ADR-046） |
//! | `E2` | 不能 | 不能 | `INV-3`：E2 的 `norm_value` 必为空，没有可比的值 |
//! | `E3` | 不能 | 不能 | 锚点缺失即 E3 |
//!
//! 另有一条与「过滤」无关但必须在这里守的：**`manual_entry=true` 一律按 `E1-s` 处理**，
//! 即使上游误标成 `E1`——`R-13` 明写「入表 ≠ 确认」。

pub mod slot_map;
pub mod prefer;
pub mod rule_text;

use ictwb_evidence::Grade;
use ictwb_normalize::SpeedTier;

/// 一条需求侧约束。
#[derive(Debug, Clone, PartialEq)]
pub struct Requirement {
    /// 槽位 id（与 `slot-registry` 对齐）。仅用于回读与日志，不参与判定。
    pub slot: String,
    pub kind: Kind,
}

/// 约束形态。数值一律 `f64`：端口数、功率、端口速率都在这个量级内。
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// 至少 N（端口数、PoE 预算瓦数…）
    AtLeast(f64),
    /// 至多 N（单口功率、整机功耗…）
    AtMost(f64),
    /// 端口速率档至少到某档（`2.5G` / `10G` / `25G` 是不同档，见 `core/normalize`）
    TierAtLeast(SpeedTier),
    /// 需要该能力存在（不看数值，只看有没有）
    Present,
}

/// 设备侧的一条事实（来自 `sku_param`，已归一）。
#[derive(Debug, Clone, PartialEq)]
pub struct Fact {
    pub slot: String,
    /// 归一后的数值；`None` = 这个槽位没有可用数值
    pub value: Option<f64>,
    /// 归一后的速率档；只有速率类槽位会填
    pub tier: Option<SpeedTier>,
    pub grade: Grade,
    /// 人工补录标记。**置真时无条件按 `E1-s` 处理**（R-13）
    pub manual_entry: bool,
    /// 落库时的 `verified` 列
    pub verified: bool,
}

impl Fact {
    /// 判级之后的实际权力：人工补录一律降为 `E1-s`，未验证一律降为 `E3`。
    pub fn effective_grade(&self) -> Grade {
        if self.manual_entry {
            return Grade::E1s;
        }
        if !self.verified {
            return Grade::E3;
        }
        self.grade
    }
}

/// `core/registry/slot-registry.yaml` 里在册的槽位 id（**白名单来源**）。
///
/// 为什么必须是白名单而不是「没有 FieldRule 就放行」（C-108-3）：
/// 反着写是 fail-open —— 槽位名少打一个 `_w`、或拼错一个字符，判定照出，
/// 而没有任何东西会红。判定权只能发给在册槽位。
/// 本常量与权威 YAML 的一致性由 `registered_slots_match_authoritative_file` 机检。
pub const REGISTERED_SLOTS: &[&str] = &[
    "copper_ports",
    "fiber_ports",
    "fiber_40g_ports",
    "form",
    "poe",
    "poe_budget_w",
    "poe_in_w",
    // D-541：整机最大功耗（与受电功率同义不同名，用户口径）；AP/摄像头受电功率的回落来源
    "power_max_w",
    "uplink_media",
    "load_type",
    "need_wireless",
    "need_ac",
    // D-442：AP 带机量（hard）与整机速率（soft）。在此之前 AP 层没有任何能比较的能力，
    // 三档只能给出同一台型号——不是排序错，是没数据可排。
    "ap_capacity",
    "wifi_rate_mbps",
    // D-444：C-107-2 挂账的两个漏登记槽位补齐（字段早就解析好，只是没登记）
    "poe_port_w",
    "uplink_speed",
    "uplink_split",
    "pon_split_ports",
    "pon_ethernet_adaptive",
    "uplink_sfp_ports",
    "poe_in_ports",
    "splitter_downlink_ports",
    // D-554：PON 容量三档（口够 ≠ 带得动）。round 196 实测：500 点位交付了整机上限 400 的 OLT、
    // 388 点位只插 1 块 24 口卡而单卡上限 320——引擎里原来 grep「ONU接入」零命中。
    "onu_port_max",
    "onu_card_max",
    "onu_access_max",
    "onu_access_max_with_gateway",
    // D-477：三层路由能力。案例10 里五层有三层要求，引擎原先读得到却筛不了。
    "layer3",
    // D-482：招标资质线——交换容量与包转发率。招标文件把这两项写成废标条件。
    "switch_capacity_gbps",
    "forwarding_mpps",
    // D-486：防火墙整机吞吐。招标写「吞吐量≥4Gbps」，不然 189 元的家用路由也能"满足"防火墙
    "fw_throughput_gbps",
    // D-478：万兆光口数。「有 4 个光口」和「有 4 个万兆光口」是两回事。
    "fiber_10g_ports",
    // D-508：官网「WLAN / 自组网 / 最大可管理设备数量」，原样取用。
    // 案例 8 的「网络控制器」层配不出来，根因就是这个值一直在官网页上、映射表却只认
    // 「AP 管理数」，两边的名字对不上，值就落空了——不是没数据，是没接上。
    "mesh_managed_devices",
    // D-513：机箱业务接口板槽位数。3.10 端口校验本来就写着「Σ板卡数量 ≤ 机箱槽位数」，
    // 但库里一直没有这个值，装配只能标「槽位数未校验」——实测放行了「6 槽机箱塞 82 块线卡、
    // 报 300 万」这种明显不自洽的方案。官网「模块插槽」里逐台都写了，只是没接。
    "card_slots",
    // D-514：千兆电口数。`copper_ports` 是「千兆+百兆」的合计，速率被抹平了：
    // 实测把容量/转发放开后会选到「16 个百兆口 + 1 个千兆口」的机型去接千兆需求。
    // 官网把两种口分列写着，单独存一列才判得出来。
    "copper_gige_ports",
    // D-823 / D-873：2.5G 电口数。外网宽带按单条速率算，单条 >1000Mbps 时该路要一个 2.5G 口，
    // 这条硬门槛只能落在官网直读的「2.5G 电口数」上（E1，33 台有值，其中 5 台商用网关）。
    "copper_2_5g_ports",
    // D-578（round 351，用户拍板「复用口单列、按真实物理口合成」）：
    // 复用口要进联合账（铜需求 + 光需求 ≤ 铜口 + 光口 − 复用口），就得能读它的值；
    // 读值走判断题的同一套证据权力，所以移进白名单。round 347 时它标注 pending，
    // 是因为当时口径未定，进了白名单等于提前发判定权（review 347 P2-347-1）。
    "combo_ports",
    // D-676（round 539）：无线制式（Wi-Fi 4/5/6/7 → 4/5/6/7）。库里 50 台 AP / 无线网关的
    // 官网「Wi-Fi标准」一直没接；客户写「802.11ax / Wi-Fi 6」时引擎只按速率卡，速度够但制式
    // 不对的机（Wi-Fi 5 也能跑 1775Mbps）照样中标。它是单调量（越高越好），适合 at_least。
    "wifi_standard",
    // D-575：整机带机量（官网「推荐整机带终端数」）。round 281 补了数据却没登记，
    // `judge()` 对未登记槽位一律不出判定 → 凡写了 terminals 的需求整层不可交付。
    "client_capacity",
    // D-859：网关内置 AC 在路由模式（NBR 为 AC 管理复合口径）下能管多少台 AP。
    // 独立 AC 按档位阈值（经济≥200 / 均衡≥150 / 性能≥100）才配；不配的档位由网关内置 AC 管，
    // 所以网关候选必须过这三项里对应的能力门槛。
    "ac_route_aps",
    "ac_wall_aps",
    "ac_normal_aps",
    // D-869：网关安全 / 存储能力，来自官网抓取参数表（行为审计 / 状态防火墙 / 标配硬盘 / 扩展硬盘）。
    "behavior_audit",
    "stateful_firewall",
    "storage_builtin",
    "storage_expandable",
    // D-874：网关 SD-WAN 能力，来自官网抓取参数表（是否支持 / 分支数 / 摄像头带机数 / 性能）。
    "sdwan",
    "sdwan_branches",
    "sdwan_camera_endpoints",
    "sdwan_throughput_mbps",
    // D-897：交换机二层功能能力（官网参数直读；Trunk 按接口/端口 VLAN 配置口径）。
    // 客户/清单写明 VLAN、Port VLAN、Trunk、LACP、DHCP Snooping、STP/RSTP 时作为硬约束，
    // 不再让「没这项能力」的机型靠便宜中标。
    "ieee8021q_vlan",
    "port_vlan",
    "trunk",
    "lacp",
    "dhcp_snooping",
    "stp",
    "rstp",
    // D-900：用户 2026-12-23 选定的 138 个官网参数槽位（52 硬 / 86 软）
    "cap_p0977",
    "cap_p0982",
    "cap_p1041",
    "cap_p1043",
    "cap_p1312",
    "cap_p1324",
    "cap_p1387",
    "cap_p1396",
    "cap_p1471",
    "cap_p1473",
    "cap_p1514",
    "cap_p2757",
    "cap_p2760",
    "cap_p2808",
    "cap_p2876",
    "cap_p2974",
    "cap_p3062",
    "cap_p3516",
    "cap_p3520",
    "cap_p3523",
    "cap_p3524",
    "cap_p3544",
    "cap_p3551",
    "cap_p3553",
    "cap_p3557",
    "cap_p3563",
    "cap_p3576",
    "cap_p3577",
    "cap_p3581",
    "cap_p3587",
    "cap_p3600",
    "cap_p3601",
    "cap_p3603",
    "cap_p3605",
    "cap_p3606",
    "cap_p3607",
    "cap_p3608",
    "cap_p3609",
    "cap_p3610",
    "cap_p3611",
    "cap_p3612",
    "cap_p3613",
    "cap_p3614",
    "cap_p3615",
    "cap_p3616",
    "cap_p3619",
    "cap_p3620",
    "cap_p3621",
    "cap_p3622",
    "cap_p3628",
    "cap_p3630",
    "cap_p3631",
    "cap_p3636",
    "cap_p3641",
    "cap_p3642",
    "cap_p3643",
    "cap_p3644",
    "cap_p3655",
    "cap_p3656",
    "cap_p3658",
    "cap_p3659",
    "cap_p3660",
    "cap_p3661",
    "cap_p3662",
    "cap_p3666",
    "cap_p3674",
    "cap_p3675",
    "cap_p3677",
    "cap_p3678",
    "cap_p3679",
    "cap_p3680",
    "cap_p3683",
    "cap_p3684",
    "cap_p3699",
    "cap_p3740",
    "cap_p3743",
    "cap_p3748",
    "cap_p3754",
    "cap_p3755",
    "cap_p3756",
    "cap_p3757",
    "cap_p3759",
    "cap_p3771",
    "cap_p3772",
    "cap_p3775",
    "cap_p3816",
    "cap_p3868",
    "cap_p3872",
    "cap_p3882",
    "cap_p3910",
    "cap_p3911",
    "cap_p3912",
    "cap_p3920",
    "cap_p3924",
    "cap_p3983",
    "cap_p3989",
    "cap_p3996",
    "cap_p4000",
    "cap_p4003",
    "cap_p4006",
    "cap_p4048",
    "cap_p4049",
    "cap_p4050",
    "cap_p4051",
    "cap_p4052",
    "cap_p4053",
    "cap_p4054",
    "cap_p4095",
    "cap_p4096",
    "cap_p4101",
    "cap_p4123",
    "cap_p4124",
    "cap_p4125",
    "cap_p4188",
    "cap_p4189",
    "cap_p4194",
    "cap_p4195",
    "cap_p4222",
    "cap_p4224",
    "cap_p4239",
    "cap_p4242",
    "cap_p4243",
    "cap_p4250",
    "cap_p4253",
    "cap_p4254",
    "cap_p4266",
    "cap_p4267",
    "cap_p4276",
    "cap_p4278",
    "cap_p4279",
    "cap_p4282",
    "cap_p4285",
    "cap_p4289",
    "cap_p4291",
    "cap_p4294",
    "cap_p4295",
    "cap_p4296",
    "cap_p4297",
];

/// 该槽位是否有资格出判定：**必须在册**，且字段规则没把它标成 `slot_unregistered`。
pub fn slot_judgeable(slot: &str) -> bool {
    REGISTERED_SLOTS.contains(&slot) && rule_for_slot(slot).is_none_or(|r| !r.slot_unregistered)
}

/// 判定结果。**三值 + 必带原因**：调用方不许只读布尔。
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Satisfied,
    Violated(Violation),
    Unknown(Unknown),
}

/// 判「不满足」的具体原因（要能直接进偏离清单 / 人工队列）。
#[derive(Debug, Clone, PartialEq)]
pub enum Violation {
    /// 数值不够：`have < need`
    Below { have: f64, need: f64 },
    /// 数值超了：`have > limit`
    Above { have: f64, limit: f64 },
    /// 速率档不够（`have` 低于 `need`）
    TierBelow { have: SpeedTier, need: SpeedTier },
    /// 要求能力存在，但设备明确写「不支持」
    Absent,
}

/// 判「证据不足」的具体原因——决定下游是进人工还是补数据。
#[derive(Debug, Clone, PartialEq)]
pub enum Unknown {
    /// 槽位没有事实行（官网没写 / 还没抓）
    Missing,
    /// 有事实行但没有可比的值（`E2` / `E3`）
    NoValue,
    /// 有值、等级却没有淘汰权（`E1-s`：人工补录）。**不得淘汰**，只能进人工确认
    NoVeto { grade: Grade },
    /// 需要速率档，但事实里没有档（值在、档不在）
    NoTier,
    /// 该槽位还没进 `slot-registry`（`FieldRule::slot_unregistered`）：
    /// **没有资格出判定**，只能作诊断（C-107-2）
    Unregistered,
}

/// 判定一条约束。顺序即判据顺序，不要重排：**先看有没有值，再看权力，最后比大小**。
pub fn judge(req: &Requirement, fact: Option<&Fact>) -> Verdict {
    // 槽位没注册（或已注册为「待注册」）→ 一律不出判定。
    // 只标记不拦截等于没拦：示例里的 32 条「上联不满足」就是这么被当结论用掉的。
    if !slot_judgeable(&req.slot) {
        return Verdict::Unknown(Unknown::Unregistered);
    }
    let Some(fact) = fact else {
        return Verdict::Unknown(Unknown::Missing);
    };
    let grade = fact.effective_grade();

    // 没有可用证据：直接「证据不足」，不要拿空值比大小（那会变成「0 个端口」式的假淘汰）
    let can_read = matches!(grade, Grade::E0 | Grade::E1 | Grade::E1s);
    if !can_read {
        return Verdict::Unknown(Unknown::NoValue);
    }
    let can_veto = matches!(grade, Grade::E0 | Grade::E1);

    // 「不满足」只有在有淘汰权时才允许返回；否则一律 Unknown(NoVeto)
    let violate = |v: Violation| {
        if can_veto {
            Verdict::Violated(v)
        } else {
            Verdict::Unknown(Unknown::NoVeto { grade })
        }
    };

    match &req.kind {
        Kind::AtLeast(need) => match fact.value {
            None => Verdict::Unknown(Unknown::NoValue),
            Some(have) if have >= *need => Verdict::Satisfied,
            Some(have) => violate(Violation::Below { have, need: *need }),
        },
        Kind::AtMost(limit) => match fact.value {
            None => Verdict::Unknown(Unknown::NoValue),
            Some(have) if have <= *limit => Verdict::Satisfied,
            Some(have) => violate(Violation::Above { have, limit: *limit }),
        },
        Kind::TierAtLeast(need) => match fact.tier {
            None => Verdict::Unknown(Unknown::NoTier),
            Some(have) if have >= *need => Verdict::Satisfied,
            Some(have) => violate(Violation::TierBelow {
                have,
                need: *need,
            }),
        },
        Kind::Present => {
            // 「存在」用 value 表达：`Some(1.0)` = 有，`Some(0.0)` = 明确没有
            match fact.value {
                None => Verdict::Unknown(Unknown::NoValue),
                Some(v) if v > 0.0 => Verdict::Satisfied,
                Some(_) => violate(Violation::Absent),
            }
        }
    }
}

/// 一批约束的判定汇总。`blocked` 才是「可以淘汰」，`needs_review` 只能进人工。
#[derive(Debug, Default, PartialEq)]
pub struct Judgement {
    pub satisfied: usize,
    pub blocked: Vec<(String, Violation)>,
    pub needs_review: Vec<(String, Unknown)>,
}

impl Judgement {
    /// 是否可进入下一轮（打分 / 三档）。**有 `needs_review` 不算通过**：
    /// 交付前要么补齐证据，要么由人工确认（D-023 自洽校验同样不得跳过）。
    pub fn is_clean(&self) -> bool {
        self.blocked.is_empty() && self.needs_review.is_empty()
    }

    /// 是否已被**可淘汰**的证据否掉。
    pub fn is_blocked(&self) -> bool {
        !self.blocked.is_empty()
    }
}

/// 对一台设备跑一批约束。同槽位多行按「最保守」取——
/// 这是 `N-85-3`（一 SKU 一槽位一行）落地前的临时口径，写在这里避免静默覆盖。
pub fn judge_all(reqs: &[Requirement], facts: &[Fact]) -> Judgement {
    let mut out = Judgement::default();
    // 数据层违约先暴露：E2 按 INV-3 不得带 norm_value
    debug_assert!(
        !facts.iter().any(|f| f.grade == Grade::E2 && f.value.is_some()),
        "E2 行不得携带 value（INV-3）：这是数据层违约，不是匹配问题"
    );
    for req in reqs {
        let fact = conservative_fact(&req.slot, &req.kind, facts);
        match judge(req, fact) {
            Verdict::Satisfied => out.satisfied += 1,
            Verdict::Violated(v) => out.blocked.push((req.slot.clone(), v)),
            Verdict::Unknown(u) => out.needs_review.push((req.slot.clone(), u)),
        }
    }
    // D-578（round 351，用户拍板「复用口单列、按真实物理口合成」）：
    // 单个槽位各自够，合起来可能插不下——复用口是一个物理口、光电二选一，
    // 官网却同时把它算进总电口数和总光口数。实测一台「26 个电口 + 2 个光口」的机器，
    // 26 个电口里就有 2 个复用口，客户要「26 电口 + 2 光口」时两个单项都过、物理上却少 2 个口。
    // 所以补一条联合账：铜需求 + 光需求 ≤ 铜口 + 光口 − 复用口。
    if let Some(verdict) = shared_port_budget(reqs, facts) {
        match verdict {
            Verdict::Satisfied => {}
            Verdict::Violated(v) => out.blocked.push((PORT_BUDGET_SLOT.to_string(), v)),
            Verdict::Unknown(u) => out.needs_review.push((PORT_BUDGET_SLOT.to_string(), u)),
        }
    }
    out
}

/// 联合端口账的伪槽位名（进偏离清单时用这个名，便于现场看懂「不是某一列不够，是加起来插不下」）。
pub const PORT_BUDGET_SLOT: &str = "port_budget";

/// 联合端口账：**只在需求同时要电口和光口时才判**。
///
/// 判据（全部取证据权力允许的值，缺一项就不判、不制造假淘汰）：
/// - 铜需求 = `copper_ports` / `copper_gige_ports` 里最大的 `AtLeast`；
/// - 光需求 = `fiber_ports` 的 `AtLeast`；
/// - 物理口数 = 总电口 + 千兆光口 − 复用口（复用口在两边各记了一次，扣一次才是真实口数）。
///
/// 复用口缺值按 0 算：**方向是宽的一侧**（不扣、容量偏大），只会少拦、不会凭空淘汰——
/// 真正会误伤的是「把缺值当 0 口」，那会把有复用口的机器全判死。
fn shared_port_budget(reqs: &[Requirement], facts: &[Fact]) -> Option<Verdict> {
    let need_of = |slots: &[&str]| -> Option<f64> {
        reqs.iter()
            .filter(|r| slots.contains(&r.slot.as_str()))
            .filter_map(|r| match r.kind {
                Kind::AtLeast(n) if n > 0.0 => Some(n),
                _ => None,
            })
            .reduce(f64::max)
    };
    let copper_need = need_of(&["copper_ports", "copper_gige_ports"])?;
    let fiber_need = need_of(&["fiber_ports"])?;

    // 有淘汰权的值才算数（E0/E1）；E1-s 人工补录、E2/E3 都不能淘汰人
    let veto_value = |slot: &str| -> Option<f64> {
        let f = conservative_fact(slot, &Kind::AtLeast(0.0), facts)?;
        if !matches!(f.effective_grade(), Grade::E0 | Grade::E1) {
            return None;
        }
        f.value
    };
    // 容量侧刻意取**总电口**（含 2.5G/10G 电口）：这些口物理上都能跑千兆，
    // 取窄（只认千兆口那一列）会把「2.5G 电口 + 千兆电口凑够 24 口」的机器误杀。
    // 需求真写千兆时由 `copper_gige_ports` 先拦，轮不到这里放水——不是笔误，别改成窄口径。
    let copper = veto_value("copper_ports")?;
    let fiber = veto_value("fiber_ports")?;
    let combo = veto_value("combo_ports").unwrap_or(0.0);

    let capacity = (copper + fiber - combo).max(0.0);
    let need = copper_need + fiber_need;
    if need > capacity {
        Some(Verdict::Violated(Violation::Below { have: capacity, need }))
    } else {
        Some(Verdict::Satisfied)
    }
}

/// 同槽位多行时的合并：**方向随 `kind` 变**（C-107-1）。
///
/// 原先一律「取小值」，在 `AtLeast` 下是保守、在 `AtMost` 下恰好是乐观：
/// 「单口 ≤30W」遇到同标题两行 25.5W / 60W，取小值就判「满足」，真实能力是 60W —— 假通过。
/// 所以：
/// - `AtLeast` / `TierAtLeast`：取**更小**
/// - `AtMost`：取**更大**
/// - `Present`：取**更小**（0 = 明确没有，比 1 更差）
///
/// 等级永远先取更弱；可读行（`E0/E1/E1s`）优先——一条 `E2` 不该把可读行拖成「无值」（N-107-1）。
fn conservative_fact<'a>(slot: &str, kind: &Kind, facts: &'a [Fact]) -> Option<&'a Fact> {
    let in_slot: Vec<&Fact> = facts.iter().filter(|f| f.slot == slot).collect();
    let readable: Vec<&Fact> = in_slot
        .iter()
        .copied()
        .filter(|f| matches!(f.effective_grade(), Grade::E0 | Grade::E1 | Grade::E1s))
        .collect();
    let pool: Vec<&Fact> = if readable.is_empty() { in_slot } else { readable };
    let take_larger = matches!(kind, Kind::AtMost(_));

    let mut best: Option<&Fact> = None;
    for f in pool {
        best = Some(match best {
            None => f,
            Some(cur) => {
                let cur_rank = grade_rank(cur.effective_grade());
                let new_rank = grade_rank(f.effective_grade());
                if new_rank < cur_rank {
                    f
                } else if new_rank > cur_rank {
                    cur
                } else if matches!(kind, Kind::TierAtLeast(_)) {
                    // C-108-1：tier 与 value 是分离的（可能只给档不给值），
                    // 只看 value 会退化成「第一行胜」，行序一换结论就变。
                    match (cur.tier, f.tier) {
                        (Some(a), Some(b)) if b < a => f,
                        (None, Some(_)) => f,
                        (Some(_), None) => cur,
                        _ => cur,
                    }
                } else {
                    match (cur.value, f.value) {
                        (Some(a), Some(b)) if take_larger && b > a => f,
                        (Some(a), Some(b)) if !take_larger && b < a => f,
                        (None, Some(_)) => f,
                        _ => cur,
                    }
                }
            }
        });
    }
    best
}

/// 等级强弱：数字越大越强（用于「取最保守」）。
fn grade_rank(g: Grade) -> u8 {
    match g {
        Grade::E0 => 5,
        Grade::E1 => 4,
        Grade::E1s => 2,
        Grade::E2 => 1,
        Grade::E3 => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req_at_least(slot: &str, need: f64) -> Requirement {
        Requirement {
            slot: slot.into(),
            kind: Kind::AtLeast(need),
        }
    }

    fn fact(slot: &str, value: Option<f64>, grade: Grade) -> Fact {
        Fact {
            slot: slot.into(),
            value,
            tier: None,
            grade,
            manual_entry: false,
            verified: true,
        }
    }

    #[test]
    fn missing_fact_is_unknown_not_violation() {
        let v = judge(&req_at_least("copper_ports", 24.0), None);
        assert_eq!(v, Verdict::Unknown(Unknown::Missing));
    }

    #[test]
    fn e1_can_both_satisfy_and_block() {
        let ok = fact("copper_ports", Some(24.0), Grade::E1);
        assert_eq!(
            judge(&req_at_least("copper_ports", 24.0), Some(&ok)),
            Verdict::Satisfied
        );
        let short = fact("copper_ports", Some(16.0), Grade::E1);
        assert_eq!(
            judge(&req_at_least("copper_ports", 24.0), Some(&short)),
            Verdict::Violated(Violation::Below {
                have: 16.0,
                need: 24.0
            })
        );
    }

    #[test]
    fn manual_entry_never_has_veto() {
        // D-105 / R-13：人工补录无淘汰权，即便标成 E1 也要降为 E1-s
        let mut f = fact("copper_ports", Some(8.0), Grade::E1);
        f.manual_entry = true;
        assert_eq!(f.effective_grade(), Grade::E1s);
        assert_eq!(
            judge(&req_at_least("copper_ports", 24.0), Some(&f)),
            Verdict::Unknown(Unknown::NoVeto {
                grade: Grade::E1s
            }),
            "人工补录不得淘汰，只能进人工"
        );
        // 但人工补录可以判「满足」（方向保守）
        let mut good = fact("copper_ports", Some(48.0), Grade::E1);
        good.manual_entry = true;
        assert_eq!(
            judge(&req_at_least("copper_ports", 24.0), Some(&good)),
            Verdict::Satisfied
        );
    }

    #[test]
    fn unverified_or_e2_is_not_usable() {
        let mut unverified = fact("copper_ports", Some(48.0), Grade::E1);
        unverified.verified = false;
        assert_eq!(unverified.effective_grade(), Grade::E3);
        assert_eq!(
            judge(&req_at_least("copper_ports", 24.0), Some(&unverified)),
            Verdict::Unknown(Unknown::NoValue)
        );

        let e2 = fact("copper_ports", Some(48.0), Grade::E2);
        assert_eq!(
            judge(&req_at_least("copper_ports", 24.0), Some(&e2)),
            Verdict::Unknown(Unknown::NoValue),
            "E2 的 norm_value 必为空（INV-3），不得拿来比大小"
        );
    }

    #[test]
    fn unregistered_slot_never_produces_a_verdict() {
        // C-107-2：uplink_speed 还没进 slot-registry，即便事实完美也不得判「不满足」
        let mut f = fact("uplink_speed", Some(2.5), Grade::E1);
        f.tier = Some(SpeedTier::G2_5);
        let need10 = Requirement {
            slot: "uplink_speed".into(),
            kind: Kind::TierAtLeast(SpeedTier::G10),
        };
        assert_eq!(
            judge(&need10, Some(&f)),
            Verdict::Unknown(Unknown::Unregistered),
            "只标记不拦截等于没拦：未注册槽位必须判不出结论"
        );
    }

    #[test]
    fn copper_2_5g_ports_is_judgeable_after_d823() {
        assert!(slot_judgeable("copper_2_5g_ports"));
        let req = Requirement {
            slot: "copper_2_5g_ports".into(),
            kind: Kind::AtLeast(1.0),
        };
        assert_eq!(
            judge(&req, Some(&fact("copper_2_5g_ports", Some(0.0), Grade::E1))),
            Verdict::Violated(Violation::Below { have: 0.0, need: 1.0 })
        );
        assert_eq!(
            judge(&req, Some(&fact("copper_2_5g_ports", Some(1.0), Grade::E1))),
            Verdict::Satisfied
        );
    }

    #[test]
    fn tier_requirement_uses_tier_not_raw_number() {
        // 25G 设备能满足 10G 要求；2.5G 设备不能
        let mut f25 = fact("uplink_media", Some(25.0), Grade::E1);
        f25.tier = Some(SpeedTier::G25);
        let need10 = Requirement {
            slot: "uplink_media".into(),
            kind: Kind::TierAtLeast(SpeedTier::G10),
        };
        assert_eq!(judge(&need10, Some(&f25)), Verdict::Satisfied);

        let mut f2 = fact("uplink_media", Some(2.5), Grade::E1);
        f2.tier = Some(SpeedTier::G2_5);
        assert_eq!(
            judge(&need10, Some(&f2)),
            Verdict::Violated(Violation::TierBelow {
                have: SpeedTier::G2_5,
                need: SpeedTier::G10
            })
        );

        // 值在、档不在 → 证据不足，不猜档
        let no_tier = fact("uplink_media", Some(10.0), Grade::E1);
        assert_eq!(
            judge(&need10, Some(&no_tier)),
            Verdict::Unknown(Unknown::NoTier)
        );
    }

    #[test]
    fn combo_ports_make_copper_and_fiber_share_one_budget() {
        // D-578（round 351，用户拍板「复用口单列、按真实物理口合成」）。
        // 实测机型：总电口 26（含 2 个复用口）、千兆光口 2（就是那 2 个复用口）、复用口 2
        // → 物理口 = 26 + 2 − 2 = 26。客户要「26 电口 + 2 光口」时两个单项都过，物理上少 2 个口。
        let facts = vec![
            fact("copper_ports", Some(26.0), Grade::E1),
            fact("fiber_ports", Some(2.0), Grade::E1),
            fact("combo_ports", Some(2.0), Grade::E1),
        ];
        let over = vec![req_at_least("copper_ports", 26.0), req_at_least("fiber_ports", 2.0)];
        let j = judge_all(&over, &facts);
        assert!(j.is_blocked(), "26 电 + 2 光 超过 26 个物理口就该淘汰：{j:?}");
        assert_eq!(j.blocked[0].0, PORT_BUDGET_SLOT);

        // 24 电 + 2 光 = 26，正好插得下
        let fit = vec![req_at_least("copper_ports", 24.0), req_at_least("fiber_ports", 2.0)];
        assert!(judge_all(&fit, &facts).is_clean(), "24+2 应通过");

        // 只电口、不写光口：联合账不参与（单列槽位自己的判定照旧）
        let cu_only = vec![req_at_least("copper_ports", 26.0)];
        assert!(judge_all(&cu_only, &facts).is_clean(), "不同时要求光口时不该多判一条");
    }

    #[test]
    fn missing_combo_fact_is_lenient_not_a_false_kill() {
        // 复用口没值按 0 算（宽的一侧）：库里 268 台整机里只有 11 台有这一列，
        // 若把缺值当「这台没有光口」或直接判死，会把一批真机器淘汰掉。
        let facts = vec![
            fact("copper_ports", Some(26.0), Grade::E1),
            fact("fiber_ports", Some(2.0), Grade::E1),
        ];
        let reqs = vec![req_at_least("copper_ports", 26.0), req_at_least("fiber_ports", 2.0)];
        assert!(judge_all(&reqs, &facts).is_clean(), "缺复用口值应当放宽，不淘汰");
    }

    #[test]
    fn combo_budget_does_not_veto_with_manual_entry_value() {
        // 复用口若是人工补录（E1-s，无淘汰权），不许拿它去淘汰别人；方向仍是宽的一侧。
        let mut combo = fact("combo_ports", Some(8.0), Grade::E1);
        combo.manual_entry = true;
        let facts = vec![
            fact("copper_ports", Some(26.0), Grade::E1),
            fact("fiber_ports", Some(2.0), Grade::E1),
            combo,
        ];
        let reqs = vec![req_at_least("copper_ports", 26.0), req_at_least("fiber_ports", 2.0)];
        assert!(judge_all(&reqs, &facts).is_clean(), "人工补录的复用口不得用于淘汰");
    }

    #[test]
    fn at_most_is_for_port_power_and_total_power() {
        let req = Requirement {
            slot: "poe_in_w".into(),
            kind: Kind::AtMost(30.0),
        };
        let ok = fact("poe_in_w", Some(25.5), Grade::E1);
        assert_eq!(judge(&req, Some(&ok)), Verdict::Satisfied);
        let over = fact("poe_in_w", Some(60.0), Grade::E1);
        assert_eq!(
            judge(&req, Some(&over)),
            Verdict::Violated(Violation::Above {
                have: 60.0,
                limit: 30.0
            })
        );
    }

    #[test]
    fn present_requirement_reads_zero_as_absent() {
        let req = Requirement {
            slot: "need_wireless".into(),
            kind: Kind::Present,
        };
        assert_eq!(
            judge(&req, Some(&fact("need_wireless", Some(1.0), Grade::E1))),
            Verdict::Satisfied
        );
        assert_eq!(
            judge(&req, Some(&fact("need_wireless", Some(0.0), Grade::E1))),
            Verdict::Violated(Violation::Absent)
        );
        assert_eq!(
            judge(&req, Some(&fact("need_wireless", None, Grade::E1))),
            Verdict::Unknown(Unknown::NoValue)
        );
    }

    #[test]
    fn batch_reports_blocked_and_review_separately() {
        let reqs = vec![
            req_at_least("copper_ports", 24.0),
            req_at_least("poe_budget_w", 370.0),
        ];
        let mut manual = fact("poe_budget_w", Some(200.0), Grade::E1);
        manual.manual_entry = true;
        let facts = vec![fact("copper_ports", Some(16.0), Grade::E1), manual];
        let j = judge_all(&reqs, &facts);
        assert_eq!(j.satisfied, 0);
        assert!(j.is_blocked());
        assert_eq!(j.blocked.len(), 1, "端口不足是可淘汰的");
        assert_eq!(j.needs_review.len(), 1, "功率是人工补录 → 只能进人工");
        assert!(!j.is_clean());
    }

    #[test]
    fn duplicate_slot_rows_take_the_conservative_one() {
        // 同一槽位两行（N-85-3 落地前的临时口径）：AtLeast 取更小值
        let reqs = vec![req_at_least("copper_ports", 24.0)];
        let facts = vec![
            fact("copper_ports", Some(48.0), Grade::E1),
            fact("copper_ports", Some(16.0), Grade::E1),
        ];
        let j = judge_all(&reqs, &facts);
        assert!(j.is_blocked(), "两行冲突时取保守值，不得用 48 掩盖 16");
    }

    #[test]
    fn at_most_multi_row_takes_the_larger_value() {
        // C-107-1：AtMost 下「取小」是乐观。同标题两行 25.5 / 60，需求 ≤30 → 必须不满足
        let req = Requirement {
            slot: "poe_in_w".into(),
            kind: Kind::AtMost(30.0),
        };
        for order in [
            vec![fact("poe_in_w", Some(25.5), Grade::E1), fact("poe_in_w", Some(60.0), Grade::E1)],
            vec![fact("poe_in_w", Some(60.0), Grade::E1), fact("poe_in_w", Some(25.5), Grade::E1)],
        ] {
            let j = judge_all(std::slice::from_ref(&req), &order);
            assert_eq!(j.blocked.len(), 1, "AtMost 多行必须按更大值判，否则假通过");
            assert_eq!(j.satisfied, 0);
        }
    }

    #[test]
    fn evidence_power_is_exhaustive() {
        // B1（第 109 轮 T12 解除判据）：5 等级 × 4 形态 × {够, 不够} 全组合，
        // blocked 非空**仅当** grade ∈ {E0, E1}。抽样证明不了「E1-s 永不淘汰」不是碰巧。
        let grades = [
            Grade::E0,
            Grade::E1,
            Grade::E1s,
            Grade::E2,
            Grade::E3,
        ];
        let kinds_enough: [(Kind, f64); 4] = [
            (Kind::AtLeast(10.0), 20.0),
            (Kind::AtMost(10.0), 5.0),
            (Kind::TierAtLeast(SpeedTier::G10), 25.0),
            (Kind::Present, 1.0),
        ];
        let kinds_short: [(Kind, f64); 4] = [
            (Kind::AtLeast(10.0), 5.0),
            (Kind::AtMost(10.0), 20.0),
            (Kind::TierAtLeast(SpeedTier::G10), 2.5),
            (Kind::Present, 0.0),
        ];
        for grade in grades {
            for (kind, value) in kinds_enough
                .iter()
                .chain(kinds_short.iter())
                .cloned()
                .collect::<Vec<_>>()
            {
                let mut f = fact("poe_in_w", Some(value), grade);
                f.tier = match kind {
                    // 不够方向必须给更低档（N-110-1：原先两向都给 G10，tier 的「不够」从未产出 Violated，
                    // 哪天 >= 写成 <= 这条测试两向都会过）
                    Kind::TierAtLeast(SpeedTier::G10) => {
                        if value >= 10.0 { Some(SpeedTier::G10) } else { Some(SpeedTier::G2_5) }
                    }
                    _ => None,
                };
                let req = Requirement {
                    slot: "poe_in_w".into(),
                    kind: kind.clone(),
                };
                let v = judge(&req, Some(&f));
                let veto_power = matches!(grade, Grade::E0 | Grade::E1);
                if matches!(v, Verdict::Violated(_)) {
                    assert!(
                        veto_power,
                        "只有 E0/E1 可以判不满足，实际 {grade:?} 对 {kind:?} 判了 Violated"
                    );
                } else if veto_power && !matches!(v, Verdict::Satisfied) {
                    assert!(
                        matches!(v, Verdict::Unknown(Unknown::NoTier)),
                        "E0/E1 有值有档时必须给出 Satisfied 或 Violated，实际 {v:?}"
                    );
                }
                if grade == Grade::E1s {
                    assert!(
                        !matches!(v, Verdict::Violated(_)),
                        "E1-s 永不淘汰（D-105）：{kind:?} 判出了 Violated"
                    );
                }
            }
        }
    }

    #[test]
    fn e1_can_veto_on_tier_in_the_short_direction() {
        // N-110-1：tier 的「不够」方向必须真能判出 Violated
        let mut f = fact("uplink_media", Some(2.5), Grade::E1);
        f.tier = Some(SpeedTier::G2_5);
        let req = Requirement {
            slot: "uplink_media".into(),
            kind: Kind::TierAtLeast(SpeedTier::G10),
        };
        assert!(matches!(judge(&req, Some(&f)), Verdict::Violated(_)));
        // E1-s 在同一方向只进人工
        f.manual_entry = true;
        assert!(matches!(
            judge(&req, Some(&f)),
            Verdict::Unknown(Unknown::NoVeto { .. })
        ));
    }

    #[test]
    fn tier_multi_row_compares_on_tier_not_value() {
        // C-108-1：两行 tier 不同、value 都是 None（只给档不给值是合法形态）
        let tier_fact = |t: SpeedTier| Fact {
            slot: "uplink_media".into(),
            value: None,
            tier: Some(t),
            grade: Grade::E1,
            manual_entry: false,
            verified: true,
        };
        let req = Requirement {
            slot: "uplink_media".into(),
            kind: Kind::TierAtLeast(SpeedTier::G10),
        };
        for order in [
            vec![tier_fact(SpeedTier::G2_5), tier_fact(SpeedTier::G10)],
            vec![tier_fact(SpeedTier::G10), tier_fact(SpeedTier::G2_5)],
        ] {
            let j = judge_all(std::slice::from_ref(&req), &order);
            assert_eq!(j.blocked.len(), 1, "行序不得改变结论（取更低档）");
            assert_eq!(j.satisfied, 0);
        }
    }

    #[test]
    fn misspelled_slot_is_unregistered_not_judged() {
        // C-108-3：fail-open 的典型场景——少打一个 _w
        for slot in ["poe_budget", "copper_port", "no_such_slot"] {
            let req = Requirement {
                slot: slot.into(),
                kind: Kind::AtLeast(370.0),
            };
            let f = fact(slot, Some(54.0), Grade::E1);
            assert_eq!(
                judge(&req, Some(&f)),
                Verdict::Unknown(Unknown::Unregistered),
                "不在册槽位一律不出判定：{slot}"
            );
        }
    }

    #[test]
    fn registered_slots_match_authoritative_file() {
        // 常量与权威 YAML 必须逐项相同，否则白名单又变成一份手抄清单
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../registry/slot-registry.yaml");
        let reg = ictwb_registry::Registry::load(&path).expect("注册表加载失败");
        // consumer=rule_only 的上下文槽位（D-419）不进判定白名单，须排除后再比对
        let mut from_file: Vec<&str> = reg
            .slots
            .iter()
            .filter(|s| s.consumer.as_deref() != Some("rule_only"))
            .map(|s| s.id.as_str())
            .collect();
        let mut from_const: Vec<&str> = REGISTERED_SLOTS.to_vec();
        from_file.sort_unstable();
        from_const.sort_unstable();
        assert_eq!(from_const, from_file, "REGISTERED_SLOTS 与权威文件不一致");
    }

    // review 281 blocking 的回归：槽位登记上之后，判定必须真的走 judge，
    // 而不是「槽位没编号 → 一律证据不足」。三条判据与审查给的一模一样。
    #[test]
    fn client_capacity_judges_like_any_registered_slot() {
        assert!(slot_judgeable("client_capacity"), "带机量槽位必须在册");
        // 要 351，机器 350 → 淘汰
        let j = judge_all(
            &vec![req_at_least("client_capacity", 351.0)],
            &vec![fact("client_capacity", Some(350.0), Grade::E1)],
        );
        assert_eq!(j.blocked.len(), 1, "350 不够 351 必须淘汰");
        assert_eq!(j.needs_review.len(), 0, "有值就不是「证据不足」");
        // 要 350，机器 350 → 通过
        let j = judge_all(
            &vec![req_at_least("client_capacity", 350.0)],
            &vec![fact("client_capacity", Some(350.0), Grade::E1)],
        );
        assert_eq!(j.satisfied, 1);
        // 没值 → 证据不足（不是淘汰）
        let j = judge_all(
            &vec![req_at_least("client_capacity", 300.0)],
            &vec![fact("client_capacity", None, Grade::E2)],
        );
        assert_eq!(j.needs_review.len(), 1);
        assert!(j.blocked.is_empty());
    }

    #[test]
    fn unreadable_row_does_not_drag_a_readable_one() {
        // N-107-1：E2 行不该把可读行拖成「无值」。E2 按 INV-3 不带 value。
        let reqs = vec![req_at_least("copper_ports", 24.0)];
        let facts = vec![
            fact("copper_ports", Some(48.0), Grade::E1),
            fact("copper_ports", None, Grade::E2),
        ];
        let j = judge_all(&reqs, &facts);
        assert_eq!(j.satisfied, 1, "有可读行时按可读行判");
        assert!(j.needs_review.is_empty());
    }
}

// ---------------------------------------------------------------------------
// 字段规则：**哪个字段是哪个槽位**的临时唯一答案来源
// ---------------------------------------------------------------------------

/// 一条字段规则：标题同时满足 `include` 且不命中 `exclude` 才算这个槽位。
///
/// 为什么需要 `exclude` 而不是只写 `include`（真实数据换来的）：
/// 实测 337 份页里，「单口最大PoE输出功率 = 30W」有 76 份，「整机最大PoE输出功率」也有 76 份。
/// 只按「标题含 PoE 且值带 W」去取，第一行通常就是**单口**，于是把 30W 当整机预算，
/// 判出「81 台设备都不满足 370W」这种**假淘汰**——方向是错的，比漏配更伤 R 口径。
/// 排除项必须比包含项优先，这条顺序写进 `field_matches` 的实现里，不靠调用方自觉。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FieldRule {
    /// 目标槽位 id
    pub slot: &'static str,
    /// 标题须含其一
    pub include: &'static [&'static str],
    /// 标题含其一即否决（优先于 `include`）
    pub exclude: &'static [&'static str],
    /// 这类标题目前**还没有注册槽位**（`true` 时只作诊断，不得作判定依据）
    pub slot_unregistered: bool,
}

/// 当前已确认的字段规则。**这是过渡载体**：正式答案见 `slot_map`（`config/slot-field-map.json`，D-420）
/// 与 `param_field` 注册表；本常量表保留只为不打断既有调用方，新代码请用 `SlotFieldMap`。
/// `poe_port_w` 已于 D-507 落编号（用户当场拍板）；`uplink_speed` 仍挂账未落，
/// 在那之前用这张常量表把已经踩出来的坑固定住，避免同一个错重复犯。
pub const FIELD_RULES: &[FieldRule] = &[
    FieldRule {
        slot: "poe_budget_w",
        include: &["整机最大PoE输出功率", "PoE供电总功率", "整机PoE功率"],
        exclude: &["单口"],
        slot_unregistered: false,
    },
    FieldRule {
        slot: "poe_port_w",
        include: &["单口最大PoE输出功率", "单端口最大PoE"],
        // D-507（2026-12-09 用户当场拍板）：编号已落，出判定。
        // 依据是数据本身——库内 75 个 PoE 机型**全部**有这一项（75/75），
        // 等级 E1、已验证、非人工补录；其中 74 台 30W、1 台 90W。
        // 放开后「单口 ≥30W」这类要求能正常筛，不再整层判不出。
        exclude: &[],
        slot_unregistered: false,
    },
    // D-676（round 539）：无线制式。**必须排除分频段那两个标题**——官网三行：
    // 「Wi-Fi标准」（整机）、「Wi-Fi标准（2.4GHz）」、「Wi-Fi标准（5GHz）」。
    // 只按 include 取第一行，撞上分频段那行就会把「2.4G 只到 Wi-Fi 4」的整机判成 Wi-Fi 4。
    FieldRule {
        slot: "wifi_standard",
        include: &["Wi-Fi标准", "Wi-Fi 标准"],
        exclude: &["2.4GHz", "5GHz"],
        slot_unregistered: false,
    },
    FieldRule {
        slot: "uplink_speed",
        // 实测教训：只写「速率」会把 UI 功能项（「配置端口速率，双工，流控 = 不支持」）
        // 当成端口速率——命中 63 份页，全是布尔值。这里必须写**语义完整**的字段名。
        include: &[
            "上联口最大传输速率",
            "上联光口最大传输速率",
            "端口速率",
            "接口速率",
        ],
        exclude: &["无线速率", "Wi-Fi", "WLAN", "限制", "双工，流控"],
        slot_unregistered: true,
    },
];

/// 标题是否命中某条规则。**先判排除、再判包含**——顺序不可换。
pub fn field_matches(rule: &FieldRule, title: &str) -> bool {
    if rule.exclude.iter().any(|x| title.contains(x)) {
        return false;
    }
    rule.include.iter().any(|x| title.contains(x))
}

/// 按槽位取第一条命中的规则。
pub fn rule_for_slot(slot: &str) -> Option<&'static FieldRule> {
    FIELD_RULES.iter().find(|r| r.slot == slot)
}

/// 一段参数文本里，按规则取该槽位的原始值（未解析）。
pub fn raw_value_for_slot<'a, I>(slot: &str, rows: I) -> Option<&'a str>
where
    I: IntoIterator<Item = (&'a str, &'a str)>,
{
    let rule = rule_for_slot(slot)?;
    rows.into_iter()
        .find(|(title, _)| field_matches(rule, title))
        .map(|(_, value)| value)
}

/// 同上，但**要求值真的能被解析**：命中标题但值是「支持 / 不支持」的，跳过。
/// 这条是真实数据逼出来的——只按标题取第一行，会稳定拿到布尔值。
pub fn raw_value_parsed<'a, I, T, F>(slot: &str, rows: I, parse: F) -> Option<T>
where
    I: IntoIterator<Item = (&'a str, &'a str)>,
    F: Fn(&str) -> Option<T>,
{
    let rule = rule_for_slot(slot)?;
    rows.into_iter()
        .filter(|(title, _)| field_matches(rule, title))
        .find_map(|(_, value)| parse(value))
}

#[cfg(test)]
mod field_rule_tests {
    use super::*;

    #[test]
    fn per_port_power_is_never_the_budget() {
        let budget = rule_for_slot("poe_budget_w").unwrap();
        assert!(
            !field_matches(budget, "单口最大PoE输出功率"),
            "单口功率不得当整机预算（真实数据里两者同页并存）"
        );
        assert!(field_matches(budget, "整机最大PoE输出功率"));
    }

    #[test]
    fn exclusion_wins_over_inclusion() {
        // 即使包含项也命中，排除项一律优先
        let r = FieldRule {
            slot: "x",
            include: &["PoE输出功率"],
            exclude: &["单口"],
            slot_unregistered: false,
        };
        assert!(!field_matches(&r, "单口PoE输出功率"));
        assert!(field_matches(&r, "整机PoE输出功率"));
    }

    #[test]
    fn wireless_rate_and_ui_toggles_are_not_port_rates() {
        let r = rule_for_slot("uplink_speed").unwrap();
        assert!(!field_matches(r, "无线速率"));
        assert!(!field_matches(r, "5 GHz_2无线速率"));
        // 实测 63 份页的 UI 功能项，值是布尔，不是速率
        assert!(!field_matches(r, "配置端口速率，双工，流控"));
        assert!(!field_matches(r, "上行报文速率限制"));
        assert!(field_matches(r, "上联口最大传输速率"));
        assert!(field_matches(r, "端口速率"));
    }

    #[test]
    fn unregistered_slot_is_marked_so_it_cannot_be_used_as_verdict() {
        // `uplink_speed` 还没落编号，标出来防止静默当判据
        assert!(rule_for_slot("uplink_speed").unwrap().slot_unregistered);
        // D-507：`poe_port_w` 已落编号，必须能出判定——同时给它留了下面的行为回归
        assert!(!rule_for_slot("poe_port_w").unwrap().slot_unregistered);
        assert!(!rule_for_slot("poe_budget_w").unwrap().slot_unregistered);
    }

    #[test]
    fn per_port_power_now_can_veto() {
        // D-507：编号落了就得真判。30W 的设备过 30W 要求、15W 的过不了，
        // 且「整机 370W」不许被当成单口能力（同页并存，是踩过的坑）。
        assert!(slot_judgeable("poe_port_w"));
        let f = |v: f64| Fact {
            slot: "poe_port_w".into(),
            value: Some(v),
            tier: None,
            grade: Grade::E1,
            manual_entry: false,
            verified: true,
        };
        let need = Requirement {
            slot: "poe_port_w".into(),
            kind: Kind::AtLeast(30.0),
        };
        assert!(judge_all(&[need.clone()], &[f(30.0)]).is_clean());
        assert!(judge_all(&[need.clone()], &[f(15.0)]).is_blocked());
    }

    #[test]
    fn raw_value_lookup_follows_rules() {
        let rows = [
            ("单口最大PoE输出功率", "≤30W"),
            ("整机最大PoE输出功率", "370W"),
        ];
        assert_eq!(
            raw_value_for_slot("poe_budget_w", rows.iter().copied()),
            Some("370W")
        );
    }

    #[test]
    fn title_hit_with_bool_value_is_skipped() {
        let rows = [
            ("端口速率", "支持端口速率切换"),
            ("上联口最大传输速率", "1Gbps"),
        ];
        let got = raw_value_parsed("uplink_speed", rows.iter().copied(), |v| {
            v.contains("Gbps").then_some(v.len())
        });
        assert_eq!(got, Some(5), "命中标题但值是布尔时必须跳过，不能当速率");
    }
}

#[cfg(test)]
mod layer3_tests {
    use super::*;

    // D-477：布尔槽位落库是 true/false，plan 层折成 1.0/0.0 之后，
    // Kind::Present 必须能据此判「有 / 明确没有」，不能一律 Unknown。
    #[test]
    fn present_reads_boolean_fact() {
        let has = Fact {
            slot: "layer3".into(),
            value: Some(1.0),
            tier: None,
            grade: Grade::E1,
            manual_entry: false,
            // 未验证会被降成 E3，等于「没证据」——这里要测的是判定本身，所以标已验证
            verified: true,
        };
        let mut none = has.clone();
        none.value = Some(0.0);
        let req = Requirement { slot: "layer3".into(), kind: Kind::Present };
        assert_eq!(judge(&req, Some(&has)), Verdict::Satisfied);
        assert!(matches!(judge(&req, Some(&none)), Verdict::Violated(Violation::Absent)));
        assert!(matches!(judge(&req, None), Verdict::Unknown(Unknown::Missing)));
    }
}
