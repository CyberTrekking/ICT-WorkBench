//! SQLite 接入层。**bundled** 编译（第 82 轮 T12 裁定）：system 会让 A 版 / B 版链到
//! 两个不同版本的 macOS 自带 SQLite，违反 D-027「同一实现、同一输出」。
//!
//! 本 crate 只做三件事：建库 / 迁移 / 启动自检。任何判级、匹配、打分逻辑不得写在这里（R-01/R-02）。

use std::path::Path;

use ictwb_schema::{SkuParam, SlotRegistry, Violation, check_all};
use rusqlite::{Connection, Result as SqlResult, params};

/// DDL 清单。顺序有意义：`composition_edge` 与 `sku_param` 都外键引用 `sku`，
/// `sku` 又引用 `quote_file`，故按「被引用者在前」排列。
const DDL: &[&str] = &[
    include_str!("../../schema/sql/quote_file.sql"),
    include_str!("../../schema/sql/sku.sql"),
    include_str!("../../schema/sql/param_field.sql"),
    include_str!("../../schema/sql/sku_param.sql"),
    include_str!("../../schema/composition.sql"),
];

/// 打开（必要时创建）数据库并设连接级 pragma。
///
/// `foreign_keys` 必须显式打开：SQLite 默认**不**强制外键，不打开等于 DDL 里的
/// `REFERENCES` 全成注释。
pub fn open(path: impl AsRef<Path>) -> SqlResult<Connection> {
    let conn = Connection::open(path)?;
    configure(&conn)?;
    Ok(conn)
}

/// 内存库，仅供测试与冒烟。
pub fn open_in_memory() -> SqlResult<Connection> {
    let conn = Connection::open_in_memory()?;
    configure(&conn)?;
    Ok(conn)
}

fn configure(conn: &Connection) -> SqlResult<()> {
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    Ok(())
}

/// 建表（幂等）。全部 `CREATE ... IF NOT EXISTS`，可反复执行。
pub fn migrate(conn: &Connection) -> SqlResult<()> {
    for ddl in DDL {
        conn.execute_batch(ddl)?;
    }
    Ok(())
}

/// 启动自检：**任何一次启动都要跑**（D-012 前置、B-82-4「启动拒」）。
///
/// 为什么不是「导入后校验一次」：库文件可能被外部工具改过、可能来自旧版本，
/// 只在导入时校验等于信任磁盘。发现的每条违例都要能定位到具体型号+槽位，
/// 否则用户看到「有 3 条不合格」也不知道改哪。
pub fn guard_params(conn: &Connection, registry: &SlotRegistry) -> SqlResult<Vec<Violation>> {
    let mut stmt = conn.prepare(
        "SELECT sku_model, slot_id, normalization_target_version, param_value_raw, norm_value,
                source_url, source_type, verified, manual_entry, evidence_grade,
                source_count, source_domains
         FROM sku_param",
    )?;
    let rows = stmt.query_map([], |r| {
        let domains: String = r.get(11)?;
        Ok(SkuParam {
            sku_model: r.get(0)?,
            slot_id: r.get(1)?,
            normalization_target_version: r.get(2)?,
            param_value_raw: r.get(3)?,
            norm_value: r.get(4)?,
            source_url: r.get(5)?,
            source_type: r.get(6)?,
            verified: r.get::<_, i64>(7)? != 0,
            manual_entry: r.get::<_, i64>(8)? != 0,
            evidence_grade: r.get(9)?,
            source_count: r.get::<_, i64>(10)? as u8,
            source_domains: parse_domains(&domains),
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        let p = row?;
        out.extend(check_all(std::slice::from_ref(&p), registry));
    }
    Ok(out)
}

/// `source_domains` 落库是 JSON 数组文本；解析失败按空数组处理并交由 INV-2 判
/// （空数组 + E0 必然触发「独立域名数不足」，不会静默放过）。
fn parse_domains(raw: &str) -> Vec<String> {
    serde_free_parse(raw)
}

/// 手写极小解析，避免为一个字段引 serde（依赖越少越不容易被判「过时写法」）。
fn serde_free_parse(raw: &str) -> Vec<String> {
    let t = raw.trim();
    let t = t.strip_prefix('[').and_then(|s| s.strip_suffix(']')).unwrap_or("");
    if t.trim().is_empty() {
        return Vec::new();
    }
    t.split(',')
        .map(|s| s.trim().trim_matches('"').to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// 写一条参数（测试与导入共用）。DB 层 CHECK 先挡一遍，Rust 侧 INV 再挡一遍。
pub fn upsert_param(conn: &Connection, p: &SkuParam) -> SqlResult<()> {
    let domains = format!(
        "[{}]",
        p.source_domains
            .iter()
            .map(|d| format!("\"{d}\""))
            .collect::<Vec<_>>()
            .join(",")
    );
    conn.execute(
        "INSERT INTO sku_param (sku_model, slot_id, normalization_target_version, param_value_raw,
             norm_value, source_url, source_type, verified, manual_entry, evidence_grade,
             source_count, source_domains)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)
         ON CONFLICT (sku_model, slot_id) DO UPDATE SET
             normalization_target_version=excluded.normalization_target_version,
             param_value_raw=excluded.param_value_raw, norm_value=excluded.norm_value,
             source_url=excluded.source_url, source_type=excluded.source_type,
             verified=excluded.verified, manual_entry=excluded.manual_entry,
             evidence_grade=excluded.evidence_grade, source_count=excluded.source_count,
             source_domains=excluded.source_domains",
        params![
            p.sku_model,
            p.slot_id,
            p.normalization_target_version,
            p.param_value_raw,
            p.norm_value,
            p.source_url,
            p.source_type,
            p.verified as i64,
            p.manual_entry as i64,
            p.evidence_grade,
            p.source_count as i64,
            domains,
        ],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn seed_sku(conn: &Connection) -> SqlResult<()> {
        conn.execute(
            "INSERT INTO quote_file (quote_file_id, brand, file_sha256, column_map_json)
             VALUES ('qf1','brand-neutral','deadbeef','{\"产品型号\":\"sku_id\"}')",
            [],
        )?;
        conn.execute(
            "INSERT INTO sku (sku_id, brand, role, price, cost, quote_file_id)
             VALUES ('TEST-0001','brand-neutral','finished',100.0,80.0,'qf1')",
            [],
        )?;
        Ok(())
    }

    fn base_param() -> SkuParam {
        SkuParam {
            sku_model: "TEST-0001".into(),
            slot_id: Some("poe_budget_w".into()),
            normalization_target_version: Some(2),
            param_value_raw: Some("370".into()),
            norm_value: Some("370".into()),
            source_url: Some("https://example.invalid/p".into()),
            source_type: "official_field".into(),
            verified: true,
            manual_entry: false,
            evidence_grade: "E1".into(),
            source_count: 1,
            source_domains: vec!["example.invalid".into()],
        }
    }

    fn registry() -> SlotRegistry {
        SlotRegistry::new().with("poe_budget_w", 2)
    }

    #[test]
    fn migrate_is_idempotent() -> SqlResult<()> {
        let conn = open_in_memory()?;
        migrate(&conn)?;
        migrate(&conn)?;
        let n: i64 = conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name IN
             ('quote_file','sku','param_field','sku_param','composition_edge')",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(n, 5, "五张表都要建出来");
        Ok(())
    }

    #[test]
    fn foreign_keys_are_enforced() -> SqlResult<()> {
        let conn = open_in_memory()?;
        migrate(&conn)?;
        let err = conn.execute(
            "INSERT INTO sku (sku_id, brand, role, price, quote_file_id)
             VALUES ('X','b','finished',1.0,'missing')",
            [],
        );
        assert!(err.is_err(), "外键未开时这条会静默写入，等于 DDL 里的 REFERENCES 失效");
        Ok(())
    }

    #[test]
    fn db_check_blocks_e2_with_value() -> SqlResult<()> {
        let conn = open_in_memory()?;
        migrate(&conn)?;
        seed_sku(&conn)?;
        let mut p = base_param();
        p.evidence_grade = "E2".into();
        p.norm_value = Some("370".into());
        assert!(upsert_param(&conn, &p).is_err(), "INV-3 必须在写入时挡住");
        Ok(())
    }

    #[test]
    fn db_check_blocks_e0_single_source() -> SqlResult<()> {
        let conn = open_in_memory()?;
        migrate(&conn)?;
        seed_sku(&conn)?;
        let mut p = base_param();
        p.evidence_grade = "E0".into();
        p.source_count = 1;
        assert!(upsert_param(&conn, &p).is_err(), "INV-2 下限必须在写入时挡住");
        Ok(())
    }

    #[test]
    fn db_check_blocks_half_anchor() -> SqlResult<()> {
        let conn = open_in_memory()?;
        migrate(&conn)?;
        seed_sku(&conn)?;
        let mut p = base_param();
        p.normalization_target_version = None;
        assert!(upsert_param(&conn, &p).is_err(), "只有 slot_id 没版本 = 没锚点");
        Ok(())
    }

    #[test]
    fn guard_catches_manual_entry_without_anchor() -> SqlResult<()> {
        // 关键负例：DB 层全过（锚点成对、等级合法），但锚点指向不存在的槽 → Rust 侧必须拒
        let conn = open_in_memory()?;
        migrate(&conn)?;
        seed_sku(&conn)?;
        let mut p = base_param();
        p.slot_id = Some("ghost_slot".into());
        p.manual_entry = true;
        p.evidence_grade = "E1-s".into();
        p.source_count = 0;
        p.source_domains = vec![];
        upsert_param(&conn, &p)?;
        let v = guard_params(&conn, &registry())?;
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].code, "INV-1");
        Ok(())
    }

    #[test]
    fn guard_passes_legal_rows() -> SqlResult<()> {
        let conn = open_in_memory()?;
        migrate(&conn)?;
        seed_sku(&conn)?;
        upsert_param(&conn, &base_param())?;
        let mut m = base_param();
        m.manual_entry = true;
        m.evidence_grade = "E1-s".into();
        m.source_url = None;
        m.source_count = 0;
        m.source_domains = vec![];
        upsert_param(&conn, &m)?;
        assert!(guard_params(&conn, &registry())?.is_empty());
        Ok(())
    }

    #[test]
    fn domains_roundtrip() -> SqlResult<()> {
        let conn = open_in_memory()?;
        migrate(&conn)?;
        seed_sku(&conn)?;
        let mut p = base_param();
        p.evidence_grade = "E0".into();
        p.source_count = 2;
        p.source_domains = vec!["a.example".into(), "b.example".into()];
        upsert_param(&conn, &p)?;
        let v = guard_params(&conn, &registry())?;
        assert!(v.is_empty(), "两独立域名应满足 INV-2：{v:?}");
        Ok(())
    }
}
