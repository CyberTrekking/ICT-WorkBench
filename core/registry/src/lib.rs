//! 槽位注册表加载（D-106 / D-404）。
//!
//! 权威数据在 `core/registry/slot-registry.yaml`，本 crate 只做**严格解析**与投影，
//! 不在这里另抄一份清单——抄两份必然漂移（7.8 的老坑）。
//!
//! 为什么手写解析而不引 `serde_yaml`：该 crate 已停止维护，落在 3.12「过时写法」边上；
//! 本文件格式是自己定的、字段固定，遇到不认识的键**直接报错**比静默忽略更安全。

use ictwb_schema::SlotRegistry;

/// 一个槽位。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotEntry {
    pub id: String,
    pub version: u32,
    pub demand_key: Option<String>,
    /// `rule_only` = 只供规则 / 案例匹配（D-419），不参与硬约束判定。
    /// 判定白名单（`match::REGISTERED_SLOTS`）必须排除这类槽位。
    pub consumer: Option<String>,
}

/// 注册表整体。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registry {
    pub registry_version: u32,
    pub coverage: String,
    pub planned_total: u32,
    pub slots: Vec<SlotEntry>,
}

impl Registry {
    /// 解析权威文件。
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut registry_version = None;
        let mut coverage = None;
        let mut planned_total = None;
        let mut slots: Vec<SlotEntry> = Vec::new();
        let mut in_slots = false;
        let mut cur: Option<SlotEntry> = None;

        for (ln, raw) in text.lines().enumerate() {
            let line = strip_comment(raw);
            let line = line.trim_end();
            if line.trim().is_empty() {
                continue;
            }
            let indent = line.len() - line.trim_start().len();
            let t = line.trim();

            if t == "slots:" {
                in_slots = true;
                continue;
            }
            if !in_slots {
                let (k, v) = split_kv(t).ok_or_else(|| format!("第 {} 行不是 key: value：{t}", ln + 1))?;
                match k {
                    "registry_version" => registry_version = Some(parse_u32(v, ln)?),
                    "coverage" => coverage = Some(unquote(v).to_string()),
                    "planned_total" => planned_total = Some(parse_u32(v, ln)?),
                    "planned_note" => {}
                    other => return Err(format!("第 {} 行未知顶层键 {other}", ln + 1)),
                }
                continue;
            }

            // slots 段内
            if let Some(rest) = t.strip_prefix("- ") {
                if let Some(prev) = cur.take() {
                    slots.push(prev);
                }
                let (k, v) = split_kv(rest).ok_or_else(|| format!("第 {} 行槽位项缺 key:value：{rest}", ln + 1))?;
                if k != "id" {
                    return Err(format!("第 {} 行槽位项必须以 id 开头，实际 {k}", ln + 1));
                }
                cur = Some(SlotEntry { id: unquote(v).to_string(), version: 0, demand_key: None, consumer: None });
                continue;
            }
            if indent == 0 && !t.starts_with('-') {
                // 回到顶层
                if let Some(prev) = cur.take() {
                    slots.push(prev);
                }
                in_slots = false;
                let (k, v) = split_kv(t).ok_or_else(|| format!("第 {} 行：{t}", ln + 1))?;
                match k {
                    "registry_version" => registry_version = Some(parse_u32(v, ln)?),
                    "coverage" => coverage = Some(unquote(v).to_string()),
                    "planned_total" => planned_total = Some(parse_u32(v, ln)?),
                    other => return Err(format!("第 {} 行未知顶层键 {other}", ln + 1)),
                }
                continue;
            }
            let cur_ref = cur.as_mut().ok_or_else(|| format!("第 {} 行在槽位项之外：{t}", ln + 1))?;
            let (k, v) = split_kv(t).ok_or_else(|| format!("第 {} 行：{t}", ln + 1))?;
            match k {
                "version" => cur_ref.version = parse_u32(v, ln)?,
                "demand_key" => {
                    cur_ref.demand_key = if v == "null" { None } else { Some(unquote(v).to_string()) };
                }
                "consumer" => {
                    cur_ref.consumer = Some(unquote(v).to_string());
                }
                // label / reason 是纯描述，不参与一致性与判定，读入即弃。
                "label" | "reason" => {}
                other => return Err(format!("第 {} 行槽位项未知键 {other}", ln + 1)),
            }
        }
        if let Some(prev) = cur.take() {
            slots.push(prev);
        }

        let registry_version = registry_version.ok_or("缺 registry_version")?;
        let coverage = coverage.ok_or("缺 coverage")?;
        let planned_total = planned_total.ok_or("缺 planned_total")?;
        if !matches!(coverage.as_str(), "partial" | "full") {
            return Err(format!("coverage 只能是 partial/full，实际 {coverage}"));
        }
        if coverage == "partial" && planned_total <= slots.len() as u32 {
            return Err(format!(
                "partial 的 planned_total({planned_total}) 必须大于已落槽位数({})，否则「partial」名不副实",
                slots.len()
            ));
        }
        for s in &slots {
            if s.version == 0 {
                return Err(format!("槽位 {} 缺 version", s.id));
            }
        }
        let mut seen = std::collections::HashSet::new();
        for s in &slots {
            if !seen.insert(s.id.clone()) {
                return Err(format!("槽位 id 重复：{}", s.id));
            }
        }
        Ok(Self { registry_version, coverage, planned_total, slots })
    }

    /// 读文件加载。
    pub fn load(path: impl AsRef<std::path::Path>) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("读注册表失败：{e}"))?;
        Self::parse(&text)
    }

    /// 投影成 `schema::SlotRegistry`（判级侧只认 id→version）。
    pub fn to_schema(&self) -> SlotRegistry {
        let mut r = SlotRegistry::new();
        for s in &self.slots {
            r = r.with(&s.id, s.version);
        }
        r
    }

    pub fn is_partial(&self) -> bool {
        self.coverage == "partial"
    }
}

fn strip_comment(line: &str) -> &str {
    // 只处理行首注释与「空格 + #」；引号内的 # 不剥（本文件没有这种情况，保守起见仍按简单规则）
    let t = line.trim_start();
    if t.starts_with('#') {
        return "";
    }
    match line.find(" #") {
        Some(i) => &line[..i],
        None => line,
    }
}

fn split_kv(t: &str) -> Option<(&str, &str)> {
    let (k, v) = t.split_once(':')?;
    Some((k.trim(), v.trim()))
}

fn unquote(v: &str) -> &str {
    v.trim_matches('"').trim_matches('\'')
}

fn parse_u32(v: &str, ln: usize) -> Result<u32, String> {
    unquote(v)
        .parse::<u32>()
        .map_err(|_| format!("第 {} 行不是整数：{v}", ln + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    const AUTHORITATIVE: &str = include_str!("../slot-registry.yaml");

    #[test]
    fn parses_authoritative_file() {
        let r = Registry::parse(AUTHORITATIVE).expect("权威文件必须可解析");
        // 15 个判定槽位 + 2 个上下文槽位（scene / scene_area_band，D-419）
        // D-442 起 AP 侧多了 ap_capacity / wifi_rate_mbps；D-444 补登 poe_port_w / uplink_speed；
        // D-477 补 layer3（三层路由，案例10 逼出来的）
        // D-482 再补 switch_capacity_gbps / forwarding_mpps（招标资质线）
        // D-508 再补 mesh_managed_devices（官网自组网带机量）
        // D-528 再补 fiber_40g_ports（40G 口拆 4×10G 顶万兆/千兆，案例8 逼出来的）
        // D-541 再补 power_max_w（整机最大功耗，AP 受电功率的同义来源）
        // D-545 再补 pon_split_ports / poe_in_ports（族判据的证据面 + PoE 受电口数）
        // D-550 再补 pon_ethernet_adaptive（SFP/PON 复用口：能不能插以太网模块下挂）
        // D-552 再补 uplink_sfp_ports（上联光口数——判「上联还有没有富余」的分母）
        // D-554 再补 onu_port_max / onu_card_max / onu_access_max（PON 容量三档：
        //   口够 ≠ 带得动；round 196 实测 500 点位交付了整机上限 400 的机器）
        // round 347 再补 copper_2_5g_ports / copper_10g_ports / combo_ports
        //   **只入库、不接判定**：consumer=rule_only，不进判定白名单（review 347 P2-347-1：
        //   这三个槽归属口径未拍板，进了白名单就等于提前把判定权发出去——实测同一个
        //   手写需求因多登记一行会多淘汰 5 台）。等口径拍板那轮再移进白名单并改这里的数。
        // round 351（D-578，用户拍板复用口进联合账）：combo_ports 从「只入库」移进判定白名单，
        // 判定面 35 → 36。它不单独当硬约束槽，值由 `core/match::shared_port_budget` 读。
        // 新增槽位时这两个数要同步改——它们是「注册表没被偷偷加塞」的守卫，不是估算值
        // round 446（P3-444-2）再补 combo_10g_ports（万兆复用单列，consumer=rule_only）
        // round 539（D-676）：再补 wifi_standard（无线制式），既入库也接判定 → 37 判定，
        // D-786：再补 web_managed / industrial_grade（仅内部池过滤用，consumer=rule_only），
        // 总数 44 = 37 判定 + 2 上下文 + 5 只入库；
        // D-823：copper_2_5g_ports 从只入库移进判定白名单（外网宽带 >1000Mbps 给出口网关加 2.5G 口门槛）
        // → 38 判定 + 2 上下文 + 4 只入库，总数仍 44。
        // D-859：再补 ac_route_aps / ac_wall_aps / ac_normal_aps（网关内置 AC 可管理 AP 数，接判定）
        // → 41 判定 + 2 上下文 + 4 只入库，总数 47。
        // D-869：再补 behavior_audit / stateful_firewall / storage_builtin / storage_expandable（网关安全/存储，接判定）
        // → 45 判定 + 2 上下文 + 4 只入库，总数 51。
        // D-874：再补 sdwan / sdwan_branches / sdwan_camera_endpoints / sdwan_throughput_mbps（网关 SD-WAN，接判定）
        // → 49 判定 + 2 上下文 + 4 只入库，总数 55。
        // D-897：再补 ieee8021q_vlan / port_vlan / trunk / lacp / dhcp_snooping / stp / rstp（交换机二层功能，接判定）
        // → 56 判定 + 2 上下文 + 4 只入库，总数 62；D-900 追加用户选定的 138 个官网参数槽位 → 200。
        assert_eq!(r.slots.len(), 200, "62 既有 + 138 个选定官网参数槽位");
        let judgeable = r.slots.iter().filter(|s| s.consumer.as_deref() != Some("rule_only")).count();
        assert_eq!(judgeable, 194, "参与判定的 194 个（既有 56 + D-900 选定 138）");
        assert!(r.is_partial());
        assert!(r.planned_total > 12);
        assert!(r.slots.iter().any(|s| s.id == "poe_in_w"), "T12 建议换入 poe_in_w");
        assert!(!r.slots.iter().any(|s| s.id == "need_sdwan"), "零消费槽位不落");
        assert_eq!(r.slots[0].version, 1);
    }

    #[test]
    fn projects_to_schema_registry() {
        let r = Registry::parse(AUTHORITATIVE).unwrap();
        let sr = r.to_schema();
        assert_eq!(sr.version_of("poe_budget_w"), Some(1));
        assert_eq!(sr.version_of("no_such_slot"), None);
    }

    #[test]
    fn rejects_unknown_key() {
        let bad = AUTHORITATIVE.replace("    label: 形态", "    colour: red");
        let err = Registry::parse(&bad).unwrap_err();
        assert!(err.contains("未知键"), "未知键必须报错而不是静默忽略：{err}");
    }

    #[test]
    fn rejects_duplicate_id() {
        // 先把 planned_total 抬到「插完之后仍严格大于」（每加一个槽位都要往上抬一格，
        // 否则会先撞 partial 上限、报出来的错是「planned_total 太小」而不是「重复」）
        let base = AUTHORITATIVE.replace("planned_total: 39", "planned_total: 40");
        let bad = base.replace(
            "  - id: need_ac\n    version: 1\n    label: 是否需要 AC\n    demand_key: need_ac\n    reason: \"AC 与 AP 组的区分（不把 ap_group 当 AC 用）\"",
            "  - id: need_ac\n    version: 1\n    label: 是否需要 AC\n    demand_key: need_ac\n    reason: \"x\"\n  - id: need_ac\n    version: 1\n    label: 重复\n    demand_key: need_ac\n    reason: \"y\"",
        );
        let err = Registry::parse(&bad).unwrap_err();
        assert!(err.contains("重复"), "{err}");
    }

    #[test]
    fn rejects_partial_with_full_count() {
        // 已落槽位数会随版本变（D-477/478/482 各加过），不能写死一个数字：
        // 直接按权威文件实际的槽位数把 planned_total 压成同一个值
        let n = AUTHORITATIVE.matches("\n  - id: ").count();
        let bad: String = AUTHORITATIVE
            .lines()
            .map(|l| {
                if l.starts_with("planned_total:") {
                    format!("planned_total: {n}")
                } else {
                    l.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let err = Registry::parse(&bad).unwrap_err();
        assert!(err.contains("名不副实"), "partial 却 planned_total == 已落数，必须报错：{err}");
    }

    #[test]
    fn rejects_missing_demand_key_null_ok() {
        let r = Registry::parse(AUTHORITATIVE).unwrap();
        let poe_in = r.slots.iter().find(|s| s.id == "poe_in_w").unwrap();
        assert_eq!(poe_in.demand_key, None, "poe_in_w 在产品侧无同名需求槽，写 null 而不是编一个");
    }
}
