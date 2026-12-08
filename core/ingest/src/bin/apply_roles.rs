//! 把 `contracts/sku-roles.yaml` 已定的角色分类写进 `sku.role`（D-021 / D-202）。
//!
//! 数据来自 `.local/sku-roles-rows.yaml`（契约 `rows_file` 指向它，人工基准表 + 初筛结果，
//! 537 行 = finished 266 / license 137 / subassembly 75 / bundle 37 / accessory 22）。
//! **本 bin 不判角色**——判定早在契约层完成，这里只搬运，避免出现第二套分类逻辑。
//!
//! 状态仍是 `unknown` 的型号不猜（D-415）：留在库内、不参与推荐，报告里单列。

use std::collections::BTreeMap;
use std::path::PathBuf;

use ictwb_db::Db;

fn arg(flag: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

/// 极简解析：只认 `- model: X` / `role: Y` 的交替，够用且不引 yaml 依赖（R-14）。
fn parse_rows(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut cur: Option<String> = None;
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("- model:") {
            cur = Some(rest.trim().to_string());
        } else if let Some(rest) = t.strip_prefix("role:") {
            if let Some(m) = cur.take() {
                out.push((m, rest.trim().to_string()));
            }
        }
    }
    out
}

/// 型号比对口径：去全部空白 + 忽略大小写（报价单与官网的写法差在空格上）。
fn key(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase()
}

fn main() {
    let db_path = arg("--db").unwrap_or_else(|| ".local/ictwb.db".into());
    let rows_path = arg("--rows").unwrap_or_else(|| ".local/sku-roles-rows.yaml".into());
    let registry = ictwb_registry::Registry::load(
        PathBuf::from("core/registry/slot-registry.yaml"),
    )
    .expect("槽位登记表必须可读");
    let db = Db::open(&db_path, &registry.to_schema()).expect("开库失败");
    let conn = db.connection();

    let text = std::fs::read_to_string(&rows_path).expect("角色行文件读不到");
    let rows = parse_rows(&text);
    if rows.is_empty() {
        eprintln!("没有解析出任何角色行：{rows_path}");
        std::process::exit(2);
    }
    let map: BTreeMap<String, String> = rows.iter().map(|(m, r)| (key(m), r.clone())).collect();

    // 库内全部型号
    let mut stmt = conn.prepare("SELECT sku_id FROM sku").expect("读 sku");
    let models: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .expect("query")
        .filter_map(Result::ok)
        .collect();

    let mut updated = 0usize;
    let mut left_unknown = Vec::new();
    let tx = conn.unchecked_transaction().expect("事务");
    for m in &models {
        match map.get(&key(m)) {
            Some(role) => {
                tx.execute("UPDATE sku SET role = ?1 WHERE sku_id = ?2", [role, m])
                    .expect("update role");
                updated += 1;
            }
            None => left_unknown.push(m.clone()),
        }
    }
    tx.commit().expect("提交");

    let mut dist = BTreeMap::new();
    let mut stmt = conn.prepare("SELECT role, COUNT(*) FROM sku GROUP BY role").unwrap();
    for r in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).unwrap() {
        let (k, v) = r.unwrap();
        dist.insert(k, v);
    }

    println!("角色行解析 {} 条", rows.len());
    println!("库内型号 {} 个，写入角色 {updated} 个", models.len());
    if !left_unknown.is_empty() {
        println!("**角色未定 {} 个**（不猜、不进推荐，D-415）：", left_unknown.len());
        for m in left_unknown.iter().take(20) {
            println!("   - {m}");
        }
    }
    println!("库内分布：{dist:?}");
    if dist.get("unknown").copied().unwrap_or(0) > 0 {
        std::process::exit(1); // 还有 unknown 就红，别让残缺数据看起来完整
    }
}
