//! 型号角色自动归类（成品 / 授权 / 套包 / 子件 / 配件）。
//!
//! 优先级：本地人工角色表（`.local/roles-266.csv`）> 型号与描述规则。
//! 导入报价单或打开产品库时，只修复 `role` 为空或 `unknown` 的型号；
//! 用户已在界面手动改过的角色保持不动。

use std::collections::BTreeMap;
use std::path::Path;

use rusqlite::Connection;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoleRepair {
    pub repaired: usize,
    pub from_catalog: usize,
    pub from_rules: usize,
}

/// 型号比对口径：去全部空白 + 忽略大小写（报价单与官网写法差在空格上）。
fn key(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase()
}

fn normalize_role(role: &str) -> Option<&'static str> {
    match role.trim() {
        "finished" => Some("finished"),
        "license" => Some("license"),
        "bundle" => Some("bundle"),
        "accessory" => Some("accessory"),
        "subassembly" | "subassembly-board" | "subassembly-psu" | "subassembly-optical" => {
            Some("subassembly")
        }
        "cable" => Some("cable"),
        _ => None,
    }
}

/// 读取人工角色表（CSV：产品型号, 产品系列, 建议角色, 产品描述）。
pub fn load_role_catalog(path: &Path) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let Ok(text) = std::fs::read_to_string(path) else { return map };
    for (idx, row) in crate::line_records(&text).enumerate() {
        if idx == 0 && row.first().map(|s| s.trim()) == Some("产品型号") {
            continue;
        }
        let Some(model) = row.first().map(|s| s.trim()) else { continue };
        let Some(role) = row.get(2).and_then(|s| normalize_role(s)) else { continue };
        if !model.is_empty() {
            map.insert(key(model), role.to_string());
        }
    }
    map
}

fn model_starts_any(upper: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|p| upper.starts_with(p))
}

/// 规则初判：只看型号、系列和产品描述，不读网络、不猜型号不存在的东西。
pub fn classify_role(model: &str, series: &str, desc: &str) -> &'static str {
    let upper = model.trim().to_uppercase();
    let d = desc;
    // 授权 / 许可 / 保卡
    if upper.contains("LIS") || upper.contains("LIC") || upper.contains("LCS")
        || d.contains("授权") || d.contains("许可") || d.contains("保卡") || d.contains("维保")
        || series.trim() == "SMB服务产品"
    {
        return "license";
    }
    // 套包 / 组合包
    if model.trim().starts_with('包') || upper.contains("套包") || upper.contains("促销包")
        || upper.contains("组合包") || d.contains("组合包含") || d.contains("套包")
        || d.contains("促销包") || d.contains("组合包")
    {
        return "bundle";
    }
    // 板卡 / 引擎 / 扩展卡
    if model_starts_any(&upper, &["MODEL-0115", "MODEL-0121", "MODEL-0128", "MODEL-0139", "MF"])
        || d.contains("配套业务线卡") || d.contains("业务模块") || d.contains("管理模块")
        || d.contains("业务接口板") || d.contains("扩展卡") || d.contains("机箱搭配")
        || d.contains("插卡")
    {
        return "subassembly";
    }
    // 电源 / 供电适配器
    if model_starts_any(&upper, &["MODEL-0562", "PAF", "MODEL-0242", "NSEC-PA", "MODEL-0289"])
        || d.contains("配套电源") || d.contains("电源模块") || d.contains("冗余电源")
        || d.contains("供电适配器") || d.contains("以太网供电适配器")
    {
        return "subassembly";
    }
    // 光模块 / 线缆类子件
    if upper.contains("SFP") || upper.contains("BIDI") || model_starts_any(&upper, &["OM-", "OS-"])
        || d.contains("光模块")
    {
        return "subassembly";
    }
    // 明确的整机机型族优先于描述里提到的「标配上盖」等附带配件词
    if model_starts_any(
        &upper,
        &["MODEL-0275", "MODEL-0292", "MODEL-0595", "MODEL-0482", "MODEL-0304", "MODEL-0446", "MODEL-0617", "MODEL-0614",
          "MODEL-0390", "MODEL-0386", "MODEL-0623", "MODEL-0414", "MODEL-0584"],
    ) {
        return "finished";
    }
    // 配件（不含过宽的「适用于」，避免把整机误判成配件）
    if d.contains("上盖") || d.contains("Cover") || d.contains("cover") || d.contains("硬盘")
        || d.contains("SSD") || d.contains("配件") || d.contains("线缆") || d.contains("跳线")
        || d.contains("机架") || d.contains("请搭载") || d.contains("每个包装")
    {
        return "accessory";
    }
    "finished"
}

/// 把库内 `role` 为空或 `unknown` 的型号补齐角色；人工已定的角色不动。
pub fn repair_unknown_roles(
    conn: &Connection,
    catalog_path: Option<&Path>,
) -> Result<RoleRepair, String> {
    let catalog = catalog_path.map(load_role_catalog).unwrap_or_default();
    let mut st = conn
        .prepare("SELECT sku_id, COALESCE(series,''), COALESCE(note,'') FROM sku \
                  WHERE role IS NULL OR TRIM(role) = '' OR role = 'unknown'")
        .map_err(|e| e.to_string())?;
    let rows: Vec<(String, String, String)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .collect();
    drop(st);
    if rows.is_empty() {
        return Ok(RoleRepair::default());
    }
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let mut report = RoleRepair::default();
    for (sku, series, note) in rows {
        let (role, from_catalog) = match catalog.get(&key(&sku)) {
            Some(r) => (r.clone(), true),
            None => (classify_role(&sku, &series, &note).to_string(), false),
        };
        tx.execute("UPDATE sku SET role = ?1 WHERE sku_id = ?2", rusqlite::params![role, sku])
            .map_err(|e| e.to_string())?;
        report.repaired += 1;
        if from_catalog { report.from_catalog += 1; } else { report.from_rules += 1; }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_new_models_by_rules() {
        assert_eq!(classify_role("MODEL-0295(F)-V2", "SMB无线产品", "1200M双频面板AP，标配典雅白上盖"), "finished");
        assert_eq!(classify_role("MODEL-0542套包一", "SMB交换机产品", "MODEL-0139+MODEL-0264*2+MODEL-0232"), "bundle");
        assert_eq!(classify_role("MODEL-0451", "SMB网关产品", "网络防泄漏20节点扩容授权"), "license");
        assert_eq!(classify_role("MODEL-0117", "SMB交换机产品", "MODEL-0533配套业务线卡"), "subassembly");
        assert_eq!(classify_role("MODEL-0570", "SMB交换机产品", "配套电源"), "subassembly");
        assert_eq!(classify_role("OS-10G-SFP-10KM-SM1270", "SMB交换机产品", "光模块"), "subassembly");
        assert_eq!(classify_role("10*MODEL-0292 Cover(Black)", "SMB无线产品", "产品配件，每个包装内含10个上盖"), "accessory");
    }

    #[test]
    fn repair_only_touches_unknown_and_prefers_catalog() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE sku (sku_id TEXT PRIMARY KEY, series TEXT, note TEXT, role TEXT);").unwrap();
        conn.execute("INSERT INTO sku VALUES ('KNOWN-1','s','d','unknown')", []).unwrap();
        conn.execute("INSERT INTO sku VALUES ('MODEL-0293','s','面板AP，标配典雅白上盖','unknown')", []).unwrap();
        conn.execute("INSERT INTO sku VALUES ('MANUAL-1','s','d','license')", []).unwrap();
        let dir = std::env::temp_dir().join(format!("ictwb-role-test-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&dir).unwrap();
        let csv = dir.join("roles.csv");
        std::fs::write(&csv, "产品型号,产品系列,建议角色,产品描述\nKNOWN-1,s,subassembly-board,d\n").unwrap();
        let rep = repair_unknown_roles(&conn, Some(&csv)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(rep.repaired, 2);
        assert_eq!(rep.from_catalog, 1);
        assert_eq!(rep.from_rules, 1);
        let role = |m: &str| conn.query_row("SELECT role FROM sku WHERE sku_id=?1", [m], |r| r.get::<_, String>(0)).unwrap();
        assert_eq!(role("KNOWN-1"), "subassembly");
        assert_eq!(role("MODEL-0293"), "finished");
        assert_eq!(role("MANUAL-1"), "license");
    }
}
