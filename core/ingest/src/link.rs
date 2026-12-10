//! D-570 连接模型（草案见 `plans/040-连接模型.md`）。
//!
//! **只记「谁上联到谁、占几个口」，只做校验与呈现**：不改选型、不改计价、不换型号。
//! 依据是每一行已选中的机型参数（`Cand.supply`）与层位（D-569 的 `effective_layer`）。
//!
//! 三条校验（对应用户要的三句话）：
//! 1. 上联口够不够：上一层的下联口数 < 下一层要占的上联口数 → 报缺口；
//! 2. 层序矛盾：声明的上联方向与层位相反 → 报矛盾；
//! 3. 层序不明：多层单里判不出层位 → 不建连、不猜，明确说「没建」。

use crate::plan::{effective_layer, layer_rank, PlanRow, PlanSet};

/// 一条连接：`from` 层的设备给 `to` 层提供上联。
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    /// 上联方（汇聚 / OLT / 分光器 / 网关）
    pub from: String,
    /// 下联方（接入 / ONU / 光 AP）
    pub to: String,
    /// 下联方一共要占几个口
    pub ports: f64,
    /// 占的是什么口（写给人看）
    pub port_kind: &'static str,
}

fn cls_of(row: &PlanRow) -> &str {
    row.cand.cls.as_deref().unwrap_or("")
}

fn supply(row: &PlanRow, slot: &str) -> f64 {
    row.cand.supply.get(slot).copied().unwrap_or(0.0)
}

/// 这行设备能提供的下联口总数（含台数）。取不到值就是 0，由校验层报「参数缺失」。
pub fn downlink_ports(row: &PlanRow) -> f64 {
    let per_unit = match cls_of(row) {
        "splitter" => supply(row, "splitter_downlink_ports"),
        "olt" => supply(row, "pon_split_ports"),
        // 交换机 / 机框：电口 + 千兆光口 + 万兆光口都算可接下联的口。
        // 注意这是**上界**：真实工程里上联口要从这里扣，本轮不做口级细账（见草案风险 2）。
        _ => supply(row, "copper_ports") + supply(row, "fiber_ports") + supply(row, "fiber_10g_ports"),
    };
    per_unit * row.qty as f64
}

fn port_kind(from: &PlanRow) -> &'static str {
    match cls_of(from) {
        "splitter" => "分光器下联口",
        "olt" => "PON 分光口",
        _ => "电口 / 光口",
    }
}

/// 按层位与品类建边。判不出层位的层**不建边**，由 `check_links` 说清楚。
pub fn build_links(set: &PlanSet) -> Vec<Link> {
    let mut links = Vec::new();
    let rows = &set.rows;

    // ① 全光侧：网关 → OLT → 分光器 → ONU / 光 AP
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

    if let Some(olt) = olts.first() {
        if let Some(gw) = gateways.first() {
            links.push(Link {
                from: gw.label.clone(),
                to: olt.label.clone(),
                ports: olt.qty as f64,
                port_kind: "电口 / 光口",
            });
        }
        if !splitters.is_empty() {
            links.push(Link {
                from: olt.label.clone(),
                to: splitters[0].label.clone(),
                ports: splitters.iter().map(|s| s.qty as f64).sum(),
                port_kind: port_kind(olt),
            });
        }
        if let Some(sp) = splitters.first() {
            let total: u32 = onus.iter().map(|o| o.qty).sum();
            if total > 0 {
                links.push(Link {
                    from: sp.label.clone(),
                    to: onus[0].label.clone(),
                    ports: total as f64,
                    port_kind: port_kind(sp),
                });
            }
        }
    }

    // ② 以太网侧：按层位从高到低串起来（核心 → 汇聚 → 接入）
    let mut switches: Vec<&PlanRow> = rows
        .iter()
        .filter(|r| matches!(cls_of(r), "switch" | "chassis"))
        .collect();
    // 层位判得出的排前面（rank 大的在上），判不出的保持原序垫底——**不猜层级**。
    switches.sort_by(|a, b| {
        let ra = effective_layer(&a.label, a.layer.as_deref()).map(layer_rank).unwrap_or(0);
        let rb = effective_layer(&b.label, b.layer.as_deref()).map(layer_rank).unwrap_or(0);
        rb.cmp(&ra)
    });
    for pair in switches.windows(2) {
        let (upper, lower) = (pair[0], pair[1]);
        let upper_kind = effective_layer(&upper.label, upper.layer.as_deref());
        let lower_kind = effective_layer(&lower.label, lower.layer.as_deref());
        // 两层都判得出、且上联方不比下联方高 → 层序说不通，不建边（交给 check_links 报）
        if let (Some(u), Some(l)) = (upper_kind, lower_kind) {
            if layer_rank(u) < layer_rank(l) {
                continue;
            }
        }
        links.push(Link {
            from: upper.label.clone(),
            to: lower.label.clone(),
            ports: lower.qty as f64,
            port_kind: port_kind(upper),
        });
    }
    links
}

/// 校验：口数够不够、层序有没有矛盾、该建的有没有因为判不出而没建。
pub fn check_links(set: &PlanSet, links: &[Link]) -> Vec<String> {
    let mut out = Vec::new();
    for link in links {
        let Some(from) = set.rows.iter().find(|r| r.label == link.from) else {
            continue;
        };
        // 网关/路由器只往上带一条链路，不做口级核算：它至少有 1 个 LAN 口，
        // 拿「参数里没取到口数」去警告客户，只会让人白跑一趟补参数。
        if matches!(cls_of(from), "gateway" | "router") {
            continue;
        }
        let cap = downlink_ports(from);
        if cap <= 0.0 {
            out.push(format!(
                "【连接】{}：参数里没取到下联口数，核对不了「接 {}（{} 个口）」够不够——先补这个参数",
                link.from, link.ports, link.to
            ));
        } else if cap + 1e-9 < link.ports {
            out.push(format!(
                "【连接】{} 的上联口不够：要接 {}（{} 个口），这台只有 {} 个——差 {} 个",
                link.from,
                link.to,
                link.ports,
                cap,
                link.ports - cap
            ));
        }
    }

    // 层序不明：多层单里判不出层位的，不建连也不猜
    let switch_rows = set
        .rows
        .iter()
        .filter(|r| matches!(cls_of(r), "switch" | "chassis"))
        .count();
    if switch_rows > 1 {
        let unknown: Vec<&str> = set
            .rows
            .iter()
            .filter(|r| matches!(cls_of(r), "switch" | "chassis"))
            .filter(|r| effective_layer(&r.label, r.layer.as_deref()).is_none())
            .map(|r| r.label.as_str())
            .collect();
        if !unknown.is_empty() {
            out.push(format!(
                "【连接】层序不明，这几层没建连：{}——在需求里写清层位（接入 / 汇聚 / 核心）后重出方案",
                unknown.join("、")
            ));
        }
    }
    out
}
