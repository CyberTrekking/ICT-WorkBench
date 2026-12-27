//! 官网补参运行链路：把官网参数库里的字段按既有口径写入主库 `sku_param`。
//!
//! 背景：B 版一键补参原先只写 `official-params.db.sku_official_param`（展示表），
//! 选型引擎读的是主库 `sku_param`。没有这一步，新导入/新补参型号只能「看参数」，
//! 进不了选型。本模块把原先分散在 `scripts/import_*.py` 的归槽逻辑收敛到 Rust 运行时，
//! 安装包内也能直接跑，不需要 Python。
//!
//! 口径与脚本保持一致：
//! - 选定约束（`selected-param-constraints`，`cap_p*`）：按参数名归槽，覆盖该型号旧 `cap_p*`；
//! - `wifi_standard` / `client_capacity`：取整机标题，不取分频段；
//! - 网关安全/存储/SD-WAN/硬盘扩展边/2.5G 电口：按 `device-class.tsv` 的 `gateway`；
//! - 交换机二层特性：`switch` / `fe_switch` / `olt` / `chassis`；
//! - 网关内置 AC 容量：由官网「最大可管理AP数(路由模式)」「最大可管理AP数量」推导。
//! 写入均为 `official_field / E1 / verified=1 / manual_entry=0`，且只覆盖本模块负责的槽位。

use rusqlite::{Connection, params};
use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::selected_constraints;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncStats {
    pub models: usize,
    pub param_rows: usize,
    pub storage_edges: usize,
    pub class_slots_skipped: bool,
}

fn norm_name(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn insert_param(
    tx: &rusqlite::Transaction<'_>,
    model: &str,
    slot: &str,
    norm: &str,
    raw: &str,
) -> Result<usize, String> {
    tx.execute(
        "INSERT OR REPLACE INTO sku_param
         (sku_model, slot_id, normalization_target_version, param_value_raw, norm_value,
          source_url, source_type, fetched_at, verified, manual_entry, evidence_grade,
          source_count, source_domains)
         VALUES (?1, ?2, 1, ?3, ?4, '', 'official_field', datetime('now'), 1, 0, 'E1', 1, '[]')",
        params![model, slot, raw, norm],
    )
    .map_err(|e| format!("写入 sku_param 失败：{e}"))?;
    Ok(1)
}

fn delete_slots(
    tx: &rusqlite::Transaction<'_>,
    model: &str,
    slots: &[&str],
) -> Result<(), String> {
    for slot in slots {
        tx.execute(
            "DELETE FROM sku_param WHERE sku_model = ?1 AND slot_id = ?2",
            params![model, slot],
        )
        .map_err(|e| format!("清理旧参数槽 {slot} 失败：{e}"))?;
    }
    Ok(())
}

fn delete_cap_slots(tx: &rusqlite::Transaction<'_>, model: &str) -> Result<(), String> {
    tx.execute(
        "DELETE FROM sku_param WHERE sku_model = ?1 AND slot_id LIKE 'cap_p%'",
        params![model],
    )
    .map_err(|e| format!("清理旧选定参数失败：{e}"))?;
    Ok(())
}

fn parse_bool_support(v: &str) -> Option<&'static str> {
    match v.trim() {
        "支持" => Some("true"),
        "不支持" => Some("false"),
        _ => None,
    }
}

fn parse_bool_loose(v: &str) -> Option<&'static str> {
    match v.trim() {
        "支持" | "是" | "有" | "true" | "True" => Some("true"),
        "不支持" | "否" | "无" | "false" | "False" => Some("false"),
        _ => None,
    }
}

fn leading_number(v: &str) -> Option<String> {
    let first = v.trim().lines().next().unwrap_or("").trim_start();
    let mut end = 0usize;
    let mut dot = false;
    for (i, c) in first.char_indices() {
        if c.is_ascii_digit() {
            end = i + c.len_utf8();
        } else if c == '.' && !dot {
            dot = true;
        } else {
            break;
        }
    }
    if end == 0 {
        return None;
    }
    let n = &first[..end];
    Some(n.strip_suffix(".0").unwrap_or(n).to_string())
}

fn wifi_highest(text: &str) -> Option<i32> {
    let t = text.trim();
    if t.is_empty() || t.contains("不支持") {
        return None;
    }
    let lower = t.to_lowercase();
    let mut best: Option<i32> = None;
    let bytes = lower.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'w' && lower[i..].starts_with("wi-fi") {
            let mut j = i + 5;
            if j < bytes.len() && bytes[j] == b'-' {
                j += 1;
            }
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && (b'4'..=b'7').contains(&bytes[j]) {
                let n = (bytes[j] - b'0') as i32;
                best = Some(best.map_or(n, |b| b.max(n)));
            }
        }
        i += 1;
    }
    for (code, n) in [("802.11be", 7), ("802.11ax", 6), ("802.11ac", 5), ("802.11n", 4)] {
        if lower.contains(code) {
            best = Some(best.map_or(n, |b| b.max(n)));
        }
    }
    best
}

fn client_capacity(text: &str) -> Option<String> {
    let t = text.trim();
    if t.contains("GHz") || t.contains(':') || t.contains('：') {
        return None;
    }
    let t = t.trim_end_matches(|c| c == '台' || c == '个').trim();
    if t.is_empty() || !t.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    t.parse::<f64>().ok().map(|v| format!("{v}"))
}

fn count_25g(ports: &str) -> usize {
    let low = ports.to_lowercase();
    let mut total = 0usize;
    let mut from = 0usize;
    while let Some(rel) = low[from..].find("2.5gbase-t") {
        let pos = from + rel;
        let prefix = &ports[..pos];
        if let Some(ge) = prefix.rfind('个') {
            let before = &prefix[..ge];
            let digits: String = before
                .chars()
                .rev()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            if let Ok(n) = digits.parse::<usize>() {
                total += n;
            }
        }
        from = pos + "2.5gbase-t".len();
    }
    total
}

fn count_gige(ports: &str) -> Option<usize> {
    let low = ports.to_lowercase();
    let needle = "个10/100/1000base-t";
    let mut from = 0usize;
    while let Some(rel) = low[from..].find(needle) {
        let pos = from + rel;
        let rest = &low[pos + needle.len()..];
        let line_rest = rest.split('\n').next().unwrap_or("");
        from = pos + needle.len();
        if line_rest.starts_with("/2.5g") || line_rest.contains("/2.5gbase-t") {
            continue;
        }
        let prefix = &ports[..pos];
        let digits: String = prefix
            .chars()
            .rev()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        if let Ok(n) = digits.parse::<usize>() {
            return Some(n);
        }
    }
    None
}

fn load_device_classes(root: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let path = root.join(".local/device-class.tsv");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return map;
    };
    for (idx, line) in text.lines().enumerate() {
        if idx == 0 {
            continue;
        }
        let mut cols = line.split('\t');
        let Some(model) = cols.next() else { continue };
        let Some(class) = cols.next() else { continue };
        let m = model.trim();
        if !m.is_empty() {
            map.insert(m.to_string(), class.trim().to_string());
        }
    }
    map
}

/// 把 `official_db.sku_official_param` 同步到 `main_db.sku_param`。
/// `models` 为空时处理主库里全部型号；否则只处理给定型号。
pub fn sync_official_params(
    root: &Path,
    main_db: &Path,
    official_db: &Path,
    models: &[String],
) -> Result<SyncStats, String> {
    if !official_db.is_file() {
        return Ok(SyncStats::default());
    }
    let mut main = Connection::open(main_db).map_err(|e| format!("打不开产品库：{e}"))?;
    main.busy_timeout(std::time::Duration::from_secs(5))
        .map_err(|e| format!("设置产品库忙等待失败：{e}"))?;
    let all_skus: HashMap<String, String> = {
        let mut stmt = main
            .prepare("SELECT sku_id, role FROM sku")
            .map_err(|e| format!("读取型号表失败：{e}"))?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| format!("读取型号表失败：{e}"))?;
        let mut out = HashMap::new();
        for row in rows {
            let (m, r) = row.map_err(|e| format!("读取型号行失败：{e}"))?;
            out.insert(m, r);
        }
        out
    };
    let scope: HashSet<String> = if models.is_empty() {
        all_skus.keys().cloned().collect()
    } else {
        models
            .iter()
            .filter(|m| all_skus.contains_key(*m))
            .cloned()
            .collect()
    };
    if scope.is_empty() {
        return Ok(SyncStats::default());
    }

    let official = Connection::open_with_flags(
        official_db,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .map_err(|e| format!("打不开官网参数库：{e}"))?;
    let mut params: HashMap<String, Vec<(String, String)>> = HashMap::new();
    {
        let mut stmt = official
            .prepare(
                "SELECT sku_model, param_name, param_value FROM sku_official_param
                 ORDER BY sku_model, seq",
            )
            .map_err(|e| format!("读取官网参数失败：{e}"))?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| format!("读取官网参数失败：{e}"))?;
        for row in rows {
            let (m, name, val) = row.map_err(|e| format!("读取官网参数行失败：{e}"))?;
            if scope.contains(&m) {
                params
                    .entry(m)
                    .or_default()
                    .push((name.trim().to_string(), val.trim().to_string()));
            }
        }
    }

    let classes = load_device_classes(root);
    let class_slots_skipped = classes.is_empty();
    let selected_labels: Vec<(String, &'static str)> = selected_constraints::ENTRIES
        .iter()
        .map(|e| (norm_name(e.label), e.slot))
        .collect();

    const WIFI_CLIENT: &[&str] = &["wifi_standard", "client_capacity"];
    const GW_SLOTS: &[&str] = &[
        "behavior_audit",
        "stateful_firewall",
        "storage_builtin",
        "storage_expandable",
        "sdwan",
        "sdwan_branches",
        "sdwan_camera_endpoints",
        "sdwan_throughput_mbps",
    ];
    const AC_SLOTS: &[&str] = &["ac_route_aps", "ac_wall_aps", "ac_normal_aps"];
    const SW_SLOTS: &[&str] = &[
        "ieee8021q_vlan",
        "port_vlan",
        "trunk",
        "lacp",
        "dhcp_snooping",
        "stp",
        "rstp",
    ];

    let mut stats = SyncStats::default();
    let tx = main.transaction().map_err(|e| format!("开启事务失败：{e}"))?;
    for model in &scope {
        let rows = params.get(model).cloned().unwrap_or_default();
        if rows.is_empty() {
            continue;
        }
        stats.models += 1;
        let kv: HashMap<&str, &str> = rows
            .iter()
            .map(|(n, v)| (n.as_str(), v.as_str()))
            .collect();

        // 1) 选定约束（cap_p*）
        delete_cap_slots(&tx, model)?;
        let mut seen_slots: HashSet<&str> = HashSet::new();
        for (name, val) in &rows {
            let key = norm_name(name);
            if let Some((_, slot)) = selected_labels.iter().find(|(l, _)| *l == key) {
                if !seen_slots.insert(slot) {
                    continue;
                }
                if let Some(norm) = selected_constraints::parse_value(slot, val) {
                    stats.param_rows += insert_param(&tx, model, slot, &norm, val)?;
                }
            }
        }

        // 2) Wi-Fi 制式 + 整机带终端数
        delete_slots(&tx, model, WIFI_CLIENT)?;
        if let Some(raw) = kv.get("Wi-Fi标准") {
            if let Some(n) = wifi_highest(raw) {
                stats.param_rows += insert_param(&tx, model, "wifi_standard", &n.to_string(), raw)?;
            }
        }
        if let Some(raw) = kv.get("推荐整机带终端数") {
            if let Some(n) = client_capacity(raw) {
                stats.param_rows += insert_param(&tx, model, "client_capacity", &n, raw)?;
            }
        }

        let class = classes.get(model).map(String::as_str).unwrap_or("");
        // 3) 网关安全 / 存储 / SD-WAN / AC 容量 / 硬盘扩展边 / 2.5G 电口
        if class == "gateway" {
            delete_slots(&tx, model, GW_SLOTS)?;
            delete_slots(&tx, model, AC_SLOTS)?;
            if let Some(raw) = kv.get("上网行为审计").or_else(|| kv.get("行为审计")) {
                if let Some(b) = parse_bool_support(raw) {
                    stats.param_rows += insert_param(&tx, model, "behavior_audit", b, raw)?;
                }
            }
            let mut fw: Option<(&str, String)> = None;
            if let Some(raw) = kv.get("状态防火墙") {
                if let Some(b) = parse_bool_support(raw) {
                    fw = Some((b, (*raw).to_string()));
                }
            }
            if fw.is_none() {
                if let (Some(sp_raw), Some(ac_raw)) = (
                    kv.get("安全策略/行为管理/控制策略"),
                    kv.get("访问控制"),
                ) {
                    if let (Some(sp), Some(ac)) =
                        (parse_bool_support(sp_raw), parse_bool_support(ac_raw))
                    {
                        let b = if sp == "true" && ac == "true" { "true" } else { "false" };
                        fw = Some((
                            b,
                            format!("安全策略/行为管理/控制策略={sp_raw}；访问控制={ac_raw}"),
                        ));
                    }
                }
            }
            if let Some((b, raw)) = fw {
                stats.param_rows += insert_param(&tx, model, "stateful_firewall", b, &raw)?;
            }
            if let Some(raw) = kv
                .get("SD-WAN")
                .or_else(|| kv.get("SD-WAN(软件定义广域网络)"))
            {
                if let Some(b) = parse_bool_support(raw) {
                    stats.param_rows += insert_param(&tx, model, "sdwan", b, raw)?;
                }
            }
            for (field, slot) in [
                ("SD-WAN最大组网分支数", "sdwan_branches"),
                ("SD-WAN最大摄像头带机数", "sdwan_camera_endpoints"),
                ("SD-WAN性能", "sdwan_throughput_mbps"),
            ] {
                if let Some(raw) = kv.get(field) {
                    if let Some(num) = leading_number(raw) {
                        stats.param_rows += insert_param(&tx, model, slot, &num, raw)?;
                    }
                }
            }
            if let Some(disk) = kv.get("硬盘") {
                let builtin = if disk.contains("标配") {
                    if !disk.contains("标配无") && !disk.contains("不支持") {
                        Some("true")
                    } else {
                        Some("false")
                    }
                } else if disk.contains("不支持") {
                    Some("false")
                } else {
                    None
                };
                if let Some(b) = builtin {
                    stats.param_rows += insert_param(&tx, model, "storage_builtin", b, disk)?;
                }
                let expand = if disk.contains("不支持") {
                    Some("false")
                } else if disk.contains("扩展") {
                    Some("true")
                } else if disk.contains("标配无") {
                    Some("false")
                } else {
                    None
                };
                if let Some(b) = expand {
                    stats.param_rows += insert_param(&tx, model, "storage_expandable", b, disk)?;
                }
            }
            // 网关内置 AC 容量
            if let Some(raw) = kv.get("最大可管理AP数(路由模式)") {
                if let Some(n) = leading_number(raw) {
                    if n.parse::<f64>().map(|v| v > 0.0).unwrap_or(false) {
                        stats.param_rows += insert_param(&tx, model, "ac_route_aps", &n, raw)?;
                    }
                }
            }
            if let Some(raw) = kv.get("最大可管理AP数量") {
                for line in raw.lines() {
                    let l = line.trim();
                    let (label, slot) = if l.starts_with("仅管理墙面AP") {
                        ("仅管理墙面AP", "ac_wall_aps")
                    } else if l.starts_with("仅管理普通AP") {
                        ("仅管理普通AP", "ac_normal_aps")
                    } else {
                        continue;
                    };
                    let rest = l.trim_start_matches(label).trim_start_matches(['：', ':']);
                    if let Some(n) = leading_number(rest) {
                        if n.parse::<f64>().map(|v| v > 0.0).unwrap_or(false) {
                            stats.param_rows += insert_param(&tx, model, slot, &n, raw)?;
                        }
                    }
                }
            }
            // 官网硬盘扩展模块 → composition_edge
            tx.execute(
                "DELETE FROM composition_edge WHERE parent_sku = ?1
                 AND relation = 'optional' AND evidence_grade = 'E1'
                 AND evidence_ref = 'official-params:硬盘扩展模块'",
                params![model],
            )
            .map_err(|e| format!("清理官网硬盘兼容边失败：{e}"))?;
            if let Some(raw) = kv.get("硬盘扩展模块") {
                if !raw.is_empty() && *raw != "不支持" {
                    let mut seen_children: HashSet<String> = HashSet::new();
                    for part in raw.split(['、', ',', '\n']) {
                        let child = part.trim();
                        if child.is_empty() || !seen_children.insert(child.to_string()) {
                            continue;
                        }
                        let exists: bool = tx
                            .query_row(
                                "SELECT EXISTS(SELECT 1 FROM sku WHERE sku_id = ?1 AND role = 'accessory')",
                                params![child],
                                |r| r.get(0),
                            )
                            .unwrap_or(false);
                        if !exists {
                            continue;
                        }
                        tx.execute(
                            "INSERT OR REPLACE INTO composition_edge
                             (edge_id, parent_sku, child_sku, relation, part_kind, qty_min, qty_max,
                              required, evidence_ref, evidence_grade, note)
                             VALUES (?1, ?2, ?3, 'optional', 'module', 1, NULL, 0,
                                     'official-params:硬盘扩展模块', 'E1', ?4)",
                            params![
                                format!("OFF:storage:{model}:{child}"),
                                model,
                                child,
                                format!("官网参数表「硬盘扩展模块」直读：{model} 兼容 {child}")
                            ],
                        )
                        .map_err(|e| format!("写入官网硬盘兼容边失败：{e}"))?;
                        stats.storage_edges += 1;
                    }
                }
            }
            // 官网 2.5G电口=支持 / 数字时补 copper_2_5g_ports 与 copper_gige_ports（不覆盖已有值）
            if let Some(flag) = kv.get("2.5G电口") {
                let ports = kv.get("固化业务接口").copied().unwrap_or("");
                let (count, raw): (Option<usize>, String) = if flag.chars().all(|c| c.is_ascii_digit())
                    && !flag.is_empty()
                {
                    (flag.parse::<usize>().ok(), (*flag).to_string())
                } else if *flag == "支持" {
                    let n = count_25g(ports);
                    if n > 0 {
                        (Some(n), format!("2.5G电口=支持；固化业务接口：{ports}"))
                    } else {
                        (None, String::new())
                    }
                } else {
                    (None, String::new())
                };
                if let Some(n) = count {
                    let changed = tx
                        .execute(
                            "INSERT OR IGNORE INTO sku_param
                             (sku_model, slot_id, normalization_target_version, param_value_raw, norm_value,
                              source_url, source_type, fetched_at, verified, manual_entry, evidence_grade,
                              source_count, source_domains)
                             VALUES (?1, 'copper_2_5g_ports', 1, ?2, ?3, '', 'official_field',
                                     datetime('now'), 1, 0, 'E1', 1, '[]')",
                            params![model, raw, n.to_string()],
                        )
                        .map_err(|e| format!("写入 2.5G 电口失败：{e}"))?;
                    stats.param_rows += changed;
                    if let Some(g) = count_gige(ports) {
                        let changed = tx
                            .execute(
                                "INSERT OR IGNORE INTO sku_param
                                 (sku_model, slot_id, normalization_target_version, param_value_raw, norm_value,
                                  source_url, source_type, fetched_at, verified, manual_entry, evidence_grade,
                                  source_count, source_domains)
                                 VALUES (?1, 'copper_gige_ports', 1, ?2, ?3, '', 'official_field',
                                         datetime('now'), 1, 0, 'E1', 1, '[]')",
                                params![model, format!("固化业务接口：{ports}"), g.to_string()],
                            )
                            .map_err(|e| format!("写入千兆电口失败：{e}"))?;
                        stats.param_rows += changed;
                    }
                }
            }
        }

        // 4) 交换机二层特性
        if matches!(class, "switch" | "fe_switch" | "olt" | "chassis") {
            delete_slots(&tx, model, SW_SLOTS)?;
            let first_bool = |names: &[&str]| -> Option<(&'static str, String)> {
                for n in names {
                    if let Some(raw) = kv.get(n) {
                        if let Some(b) = parse_bool_loose(raw) {
                            return Some((b, (*raw).to_string()));
                        }
                    }
                }
                None
            };
            for (slot, names) in [
                ("ieee8021q_vlan", &["IEEE802.1Q VLAN", "802.1Q VLAN"][..]),
                ("lacp", &["LACP", "链路聚合协议LACP"][..]),
                ("dhcp_snooping", &["DHCP snooping", "DHCP Snooping"][..]),
                ("stp", &["STP (IEEE802.1d)", "STP(生成树协议)", "IEEE802.1d STP"][..]),
                ("rstp", &["RSTP (IEEE802.1w)", "RSTP(快速生成树协议)", "IEEE802.1w RSTP"][..]),
            ] {
                if let Some((b, raw)) = first_bool(names) {
                    stats.param_rows += insert_param(&tx, model, slot, b, &raw)?;
                }
            }
            let mut positives = 0usize;
            let mut negatives = 0usize;
            let mut parts: Vec<String> = Vec::new();
            for n in ["接口支持配置VLAN", "LAN口支持配置VLAN", "Port based VLAN"] {
                if let Some(raw) = kv.get(n) {
                    if let Some(b) = parse_bool_loose(raw) {
                        parts.push(format!("{n}={raw}"));
                        if b == "true" {
                            positives += 1;
                        } else {
                            negatives += 1;
                        }
                    }
                }
            }
            if positives > 0 || negatives > 0 {
                let b = if positives > 0 { "true" } else { "false" };
                let raw = parts.join("；");
                stats.param_rows += insert_param(&tx, model, "port_vlan", b, &raw)?;
                let trunk_raw = format!("官网无独立Trunk字段，按接口/端口VLAN配置映射：{raw}");
                stats.param_rows += insert_param(&tx, model, "trunk", b, &trunk_raw)?;
            }
        }
    }
    tx.commit().map_err(|e| format!("提交官网参数同步失败：{e}"))?;
    stats.class_slots_skipped = class_slots_skipped;
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "ictwb-official-sync-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".local")).unwrap();
        let main = dir.join(".local/ictwb.db");
        let official = dir.join(".local/official-params.db");
        {
            let c = Connection::open(&main).unwrap();
            c.execute_batch(
                "CREATE TABLE sku (sku_id TEXT PRIMARY KEY, role TEXT NOT NULL DEFAULT 'finished');
                 CREATE TABLE sku_param (
                    sku_model TEXT NOT NULL, slot_id TEXT,
                    normalization_target_version INTEGER, param_value_raw TEXT, norm_value TEXT,
                    source_url TEXT, source_type TEXT NOT NULL DEFAULT 'official_field',
                    fetched_at TEXT, verified INTEGER NOT NULL DEFAULT 1,
                    manual_entry INTEGER NOT NULL DEFAULT 0,
                    evidence_grade TEXT NOT NULL DEFAULT 'E1',
                    source_count INTEGER NOT NULL DEFAULT 0,
                    source_domains TEXT NOT NULL DEFAULT '[]',
                    PRIMARY KEY (sku_model, slot_id));
                 CREATE TABLE composition_edge (
                    edge_id TEXT PRIMARY KEY, parent_sku TEXT, child_sku TEXT, relation TEXT,
                    part_kind TEXT, qty_min INTEGER, qty_max INTEGER, required INTEGER,
                    evidence_ref TEXT, evidence_grade TEXT, note TEXT);
                 INSERT INTO sku(sku_id, role) VALUES ('GW-1','finished'),('SW-1','finished'),('AP-1','finished'),('SSD-1','accessory'),('OLD','accessory');
                 INSERT INTO composition_edge(edge_id,parent_sku,child_sku,relation,part_kind,qty_min,required,evidence_ref,evidence_grade,note)
                 VALUES ('OFF:storage:GW-1:OLD','GW-1','OLD','optional','module',1,0,'official-params:硬盘扩展模块','E1','old');",
            )
            .unwrap();
        }
        {
            let c = Connection::open(&official).unwrap();
            c.execute_batch(
                "CREATE TABLE sku_official_param (
                    sku_model TEXT NOT NULL, seq INTEGER NOT NULL, category TEXT DEFAULT '',
                    param_name TEXT NOT NULL, param_value TEXT NOT NULL,
                    PRIMARY KEY (sku_model, seq));",
            )
            .unwrap();
            c.execute_batch(
                r#"INSERT INTO sku_official_param(sku_model,seq,param_name,param_value) VALUES
                ('GW-1',0,'IPTV','支持'),
                ('GW-1',1,'Wi-Fi标准','Wi-Fi 6（IEEE 802.11ax），兼容 802.11ac'),
                ('GW-1',2,'推荐整机带终端数','100'),
                ('GW-1',3,'上网行为审计','支持'),
                ('GW-1',4,'状态防火墙','不支持'),
                ('GW-1',5,'SD-WAN','支持'),
                ('GW-1',6,'SD-WAN性能','80Mbps（ReyeeOS）'),
                ('GW-1',7,'硬盘','支持扩展'),
                ('GW-1',8,'硬盘扩展模块','SSD-1'),
                ('GW-1',9,'最大可管理AP数(路由模式)','32'),
                ('GW-1',10,'最大可管理AP数量','仅管理墙面AP：32
仅管理普通AP：16'),
                ('GW-1',11,'2.5G电口','支持'),
                ('GW-1',12,'固化业务接口','1个10/100/1000/2.5GBASE-T接口
4个10/100/1000BASE-T接口'),
                ('SW-1',0,'LACP','支持'),
                ('SW-1',1,'接口支持配置VLAN','支持'),
                ('SW-1',2,'STP (IEEE802.1d)','不支持'),
                ('AP-1',0,'Wi-Fi标准','Wi-Fi 4（2.4GHz）');
                "#,
            )
            .unwrap();
        }
        let _ = std::fs::write(
            dir.join(".local/device-class.tsv"),
            "model\tclass\tsource\nGW-1\tgateway\tofficial_field\nSW-1\tswitch\tofficial_field\nAP-1\tap\tofficial_field\n",
        );
        (dir, main, official)
    }

    #[test]
    fn sync_writes_selection_slots_from_official_params() {
        let (dir, main, official) = setup();
        let stats = sync_official_params(&dir, &main, &official, &[]).unwrap();
        assert_eq!(stats.models, 3);
        let c = Connection::open(&main).unwrap();
        let get = |m: &str, slot: &str| -> Option<String> {
            c.query_row(
                "SELECT norm_value FROM sku_param WHERE sku_model=?1 AND slot_id=?2",
                params![m, slot],
                |r| r.get(0),
            )
            .ok()
        };
        assert_eq!(get("GW-1", "cap_p0977").as_deref(), Some("1"));
        assert_eq!(get("GW-1", "wifi_standard").as_deref(), Some("6"));
        assert_eq!(get("GW-1", "client_capacity").as_deref(), Some("100"));
        assert_eq!(get("GW-1", "behavior_audit").as_deref(), Some("true"));
        assert_eq!(get("GW-1", "stateful_firewall").as_deref(), Some("false"));
        assert_eq!(get("GW-1", "sdwan").as_deref(), Some("true"));
        assert_eq!(get("GW-1", "sdwan_throughput_mbps").as_deref(), Some("80"));
        assert_eq!(get("GW-1", "storage_builtin"), None);
        assert_eq!(get("GW-1", "storage_expandable").as_deref(), Some("true"));
        assert_eq!(get("GW-1", "ac_route_aps").as_deref(), Some("32"));
        assert_eq!(get("GW-1", "ac_wall_aps").as_deref(), Some("32"));
        assert_eq!(get("GW-1", "ac_normal_aps").as_deref(), Some("16"));
        assert_eq!(get("GW-1", "copper_2_5g_ports").as_deref(), Some("1"));
        assert_eq!(get("GW-1", "copper_gige_ports").as_deref(), Some("4"));
        assert_eq!(get("SW-1", "lacp").as_deref(), Some("true"));
        assert_eq!(get("SW-1", "port_vlan").as_deref(), Some("true"));
        assert_eq!(get("SW-1", "trunk").as_deref(), Some("true"));
        assert_eq!(get("SW-1", "stp").as_deref(), Some("false"));
        assert_eq!(get("AP-1", "wifi_standard").as_deref(), Some("4"));
        let edge: String = c
            .query_row(
                "SELECT edge_id FROM composition_edge WHERE parent_sku='GW-1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(edge, "OFF:storage:GW-1:SSD-1");
        let _ = std::fs::remove_dir_all(&dir);
    }
}