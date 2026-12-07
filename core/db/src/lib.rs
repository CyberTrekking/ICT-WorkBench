//! SQLite 接入层。**bundled** 编译（第 82 轮 T12 裁定）：system 会让 A 版 / B 版链到
//! 两个不同版本的 macOS 自带 SQLite，违反 D-027「同一实现、同一输出」。
//!
//! 本 crate 只做三件事：建库 / 迁移 / 启动自检。任何判级、匹配、打分逻辑不得写在这里（R-01/R-02）。

use std::path::Path;

use ictwb_schema::{Grade, SkuParam, SlotRegistry, Violation, check_all};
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

/// 库结构版本。改 DDL 必须 +1，并在这里补迁移动作。
///
/// 为什么要版本号（B-84-3）：`CREATE TABLE IF NOT EXISTS` 对**已存在的表**什么都不做，
/// 给 `sku_param` 加一列不会让老库多出这一列。没有版本号时，「老库缺列」只能等运行期
/// 报 `no such column` 才发现，而那一刻用户的数据已经在往里写。
pub const SCHEMA_VERSION: i32 = 2;

/// 打开数据库的唯一入口。**连接不外泄**：拿到的 `Db` 保证「已迁移 + 已过启动自检」，
/// 这样「忘了 migrate」「忘了 guard」在类型上就不可表示（B-84-3）。
#[derive(Debug)]
pub struct Db {
    conn: Connection,
}

#[derive(Debug)]
pub enum DbError {
    Sql(rusqlite::Error),
    /// 库结构问题（版本过新 / 迁移表与 DDL 脱节）。**不是**可忽略的警告：
    /// 让它继续跑，等于用旧代码写新库，或让缺列的库带着数据往下走。
    Schema(String),
    /// 启动自检发现的不变量违例（可定位到型号+槽位）
    Invariants(Vec<Violation>),
}

impl std::fmt::Display for DbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DbError::Sql(e) => write!(f, "{e}"),
            DbError::Schema(m) => write!(f, "库结构不合格：{m}"),
            DbError::Invariants(v) => {
                let codes: Vec<&str> = v.iter().map(|x| x.code).collect();
                write!(f, "启动自检发现 {} 条违例：{}", v.len(), codes.join(","))
            }
        }
    }
}

impl std::error::Error for DbError {}

impl From<rusqlite::Error> for DbError {
    fn from(e: rusqlite::Error) -> Self {
        DbError::Sql(e)
    }
}

impl Db {
    /// 打开（必要时创建）并完成 配置 → 迁移 → 启动自检。
    ///
    /// `foreign_keys` 必须显式打开：SQLite 默认**不**强制外键，不打开等于 DDL 里的
    /// `REFERENCES` 全成注释。
    pub fn open(path: impl AsRef<Path>, registry: &SlotRegistry) -> Result<Db, DbError> {
        let conn = Connection::open(path)?;
        Self::finish(conn, registry)
    }

    /// 内存库，仅供测试与冒烟。
    pub fn open_in_memory(registry: &SlotRegistry) -> Result<Db, DbError> {
        let conn = Connection::open_in_memory()?;
        Self::finish(conn, registry)
    }

    fn finish(conn: Connection, registry: &SlotRegistry) -> Result<Db, DbError> {
        configure(&conn)?;
        migrate(&conn)?;
        let bad = guard_params(&conn, registry)?;
        if !bad.is_empty() {
            return Err(DbError::Invariants(bad));
        }
        Ok(Db { conn })
    }

    /// 只读查询用。**写参数请走 `upsert_param`**（它会先过不变量），直接拿连接写可以
    /// 绕过守卫 —— 这是本 crate 唯一没能收进类型里的口子，已在 plans/024 登记。
    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    /// 重新跑一次启动自检（库被外部工具改过后可主动查）。
    pub fn guard(&self, registry: &SlotRegistry) -> Result<(), DbError> {
        let bad = guard_params(&self.conn, registry)?;
        if bad.is_empty() {
            Ok(())
        } else {
            Err(DbError::Invariants(bad))
        }
    }

    /// 写一条参数（先过不变量，再落库）。
    pub fn upsert(&self, p: &SkuParam, registry: &SlotRegistry) -> Result<(), UpsertError> {
        upsert_param(&self.conn, p, registry)
    }
}

fn configure(conn: &Connection) -> SqlResult<()> {
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    Ok(())
}

/// 建表 + 补列 + 记版本（幂等）。
///
/// 三件事缺一不可：
/// ① `CREATE ... IF NOT EXISTS` 建新库；
/// ② **补列**：老库（12 列的 `sku_param`）不会被 ① 改到，必须显式 `ALTER TABLE`，
///    否则运行期报 `no such column: fetched_at`；
/// ③ `PRAGMA user_version` 记账：版本比本二进制新时拒绝打开，而不是让老代码去写新库。
pub fn migrate(conn: &Connection) -> Result<(), DbError> {
    let found: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if found > SCHEMA_VERSION {
        return Err(DbError::Schema(format!(
            "库结构版本 {found} 高于本程序支持的 {SCHEMA_VERSION}：请升级程序，勿用旧版写新库"
        )));
    }
    for ddl in DDL {
        conn.execute_batch(ddl)?;
    }
    // 老库补列（v0/v1 → v2：sku_param.fetched_at）
    if !has_column(conn, "sku_param", "fetched_at")? {
        conn.execute_batch("ALTER TABLE sku_param ADD COLUMN fetched_at TEXT;")?;
    }
    // 补列之后再验一遍字段数，缺别的列说明 DDL 与迁移表脱节，直接拒
    let cols: i64 = conn.query_row(
        "SELECT count(*) FROM pragma_table_info('sku_param')",
        [],
        |r| r.get(0),
    )?;
    if cols != 13 {
        return Err(DbError::Schema(format!(
            "sku_param 迁移后只有 {cols} 列（应为 13）：迁移表与 DDL 脱节"
        )));
    }
    if found != SCHEMA_VERSION {
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    }
    Ok(())
}

fn has_column(conn: &Connection, table: &str, column: &str) -> SqlResult<bool> {
    let n: i64 = conn.query_row(
        "SELECT count(*) FROM pragma_table_info(?1) WHERE name = ?2",
        params![table, column],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

/// 启动自检：**任何一次启动都要跑**（D-012 前置、B-82-4「启动拒」）。
///
/// 为什么不是「导入后校验一次」：库文件可能被外部工具改过、可能来自旧版本，
/// 只在导入时校验等于信任磁盘。发现的每条违例都要能定位到具体型号+槽位，
/// 否则用户看到「有 3 条不合格」也不知道改哪。
pub fn guard_params(conn: &Connection, registry: &SlotRegistry) -> SqlResult<Vec<Violation>> {
    let mut stmt = conn.prepare(
        "SELECT sku_model, slot_id, normalization_target_version, param_value_raw, norm_value,
                source_url, source_type, fetched_at, verified, manual_entry, evidence_grade,
                source_count, source_domains
         FROM sku_param",
    )?;
    let rows = stmt.query_map([], |r| {
        let domains: String = r.get(12)?;
        Ok(SkuParam {
            sku_model: r.get(0)?,
            slot_id: r.get(1)?,
            normalization_target_version: r.get(2)?,
            param_value_raw: r.get(3)?,
            norm_value: r.get(4)?,
            source_url: r.get(5)?,
            source_type: r.get(6)?,
            fetched_at: r.get(7)?,
            verified: r.get::<_, i64>(8)? != 0,
            manual_entry: r.get::<_, i64>(9)? != 0,
            evidence_grade: Grade::from_label(&r.get::<_, String>(10)?).ok_or_else(|| {
                rusqlite::Error::FromSqlConversionFailure(
                    10,
                    rusqlite::types::Type::Text,
                    Box::new(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "evidence_grade 不在五枚举内",
                    )),
                )
            })?,
            source_count: {
                // N-84-5：`i64 as u8` 会把 256 截成 0，静默丢掉「已有两源以上」这个事实。
                let raw: i64 = r.get(11)?;
                u8::try_from(raw).map_err(|_| {
                    rusqlite::Error::FromSqlConversionFailure(
                        11,
                        rusqlite::types::Type::Integer,
                        Box::new(std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            format!("source_count 越界（{raw}，应在 0..=255）"),
                        )),
                    )
                })?
            },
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

/// 写入失败的两种来源：不变量（可定位到型号+槽位）与 SQL 层错误。
#[derive(Debug)]
pub enum UpsertError {
    Invariant(Vec<Violation>),
    Sql(rusqlite::Error),
}

impl std::fmt::Display for UpsertError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UpsertError::Invariant(v) => {
                let codes: Vec<&str> = v.iter().map(|x| x.code).collect();
                write!(f, "写入被不变量拦截：{}", codes.join(","))
            }
            UpsertError::Sql(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for UpsertError {}

impl From<rusqlite::Error> for UpsertError {
    fn from(e: rusqlite::Error) -> Self {
        UpsertError::Sql(e)
    }
}

/// 写一条参数（导入与测试共用）。
///
/// **写入路径自己守一遍**（N-83-3）：只在启动跑一次 `guard_params` 等于信任调用方——
/// 任何新写入（批量导入、单项补录、外部脚本）都能绕过启动检查落库，等下次启动才发现。
/// 所以这里先跑 `check_all`，不合格直接拒写，DB 的 CHECK 只作为第二道网。
pub fn upsert_param(conn: &Connection, p: &SkuParam, registry: &SlotRegistry) -> Result<(), UpsertError> {
    let bad = check_all(std::slice::from_ref(p), registry);
    if !bad.is_empty() {
        return Err(UpsertError::Invariant(bad));
    }
    let domains = format!(
        "[{}]",
        p.source_domains
            .iter()
            // N-84-6：手工拼 JSON 就必须自己转义，否则域名里一个 `"` 或 `\` 就造出非法 JSON，
            // 读侧解析失败会被当成「没有域名」——静默丢证据比报错更坏。
            .map(|d| format!("\"{}\"", d.replace('\\', "\\\\").replace('"', "\\\"")))
            .collect::<Vec<_>>()
            .join(",")
    );
    conn.execute(
        "INSERT INTO sku_param (sku_model, slot_id, normalization_target_version, param_value_raw,
             norm_value, source_url, source_type, fetched_at, verified, manual_entry, evidence_grade,
             source_count, source_domains)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
         ON CONFLICT (sku_model, COALESCE(slot_id, '')) DO UPDATE SET
             normalization_target_version=excluded.normalization_target_version,
             param_value_raw=excluded.param_value_raw, norm_value=excluded.norm_value,
             source_url=excluded.source_url, source_type=excluded.source_type,
             fetched_at=excluded.fetched_at, verified=excluded.verified, manual_entry=excluded.manual_entry,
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
            p.fetched_at,
            p.verified as i64,
            p.manual_entry as i64,
            p.evidence_grade.as_str(),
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
            fetched_at: Some("2026-12-08T00:00:00Z".into()),
            verified: true,
            manual_entry: false,
            evidence_grade: Grade::E1,
            source_count: 1,
            source_domains: vec!["example.invalid".into()],
        }
    }

    fn registry() -> SlotRegistry {
        SlotRegistry::new().with("poe_budget_w", 2)
    }

    /// 建库快照：表/索引/视图/触发器的名字 + 原始 SQL，按名字排序拼成一行。
    /// 只数表数不够——`CREATE TABLE IF NOT EXISTS` 在字段改过时不会报错、也不会改老库，
    /// 所以「跑第二遍 schema 一字不变」才是幂等，光看表数等于没验。
    fn schema_fingerprint(conn: &Connection) -> SqlResult<String> {
        let mut stmt = conn.prepare(
            "SELECT type, name, COALESCE(sql,'') FROM sqlite_master
             WHERE name NOT LIKE 'sqlite_%' ORDER BY type, name",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(format!(
                "{}|{}|{}",
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?
            ))
        })?;
        Ok(rows.collect::<SqlResult<Vec<_>>>()?.join("\n"))
    }

    #[test]
    fn migrate_is_idempotent() -> Result<(), Box<dyn std::error::Error>> {
        let db = Db::open_in_memory(&registry())?;
        let conn = db.connection();
        let first = schema_fingerprint(conn)?;
        migrate(&conn)?;
        migrate(&conn)?;
        let third = schema_fingerprint(conn)?;
        assert_eq!(first, third, "第二/三次 migrate 不得改动 schema");

        let n: i64 = conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name IN
             ('quote_file','sku','param_field','sku_param','composition_edge')",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(n, 5, "五张表都要建出来");

        // 关键：sku_param 必须与契约 13 字段逐字对齐（T12 第 84 轮点检项）。
        // 少一个字段（此前缺 fetched_at）在 INSERT 显式列名时不会报错，只会静默丢数据。
        let cols: i64 = conn.query_row(
            "SELECT count(*) FROM pragma_table_info('sku_param')",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(cols, 13, "sku_param 字段数须为 13");
        let has_fetched_at: i64 = conn.query_row(
            "SELECT count(*) FROM pragma_table_info('sku_param') WHERE name='fetched_at'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(has_fetched_at, 1, "fetched_at 不得缺失");
        Ok(())
    }

    #[test]
    fn foreign_keys_are_enforced() -> Result<(), Box<dyn std::error::Error>> {
        let db = Db::open_in_memory(&registry())?;
        let conn = db.connection();
        let err = conn.execute(
            "INSERT INTO sku (sku_id, brand, role, price, quote_file_id)
             VALUES ('X','b','finished',1.0,'missing')",
            [],
        );
        assert!(err.is_err(), "外键未开时这条会静默写入，等于 DDL 里的 REFERENCES 失效");
        Ok(())
    }

    #[test]
    fn db_check_blocks_e2_with_value() -> Result<(), Box<dyn std::error::Error>> {
        let db = Db::open_in_memory(&registry())?;
        let conn = db.connection();
        seed_sku(conn)?;
        let mut p = base_param();
        p.evidence_grade = Grade::E2;
        p.norm_value = Some("370".into());
        assert!(upsert_param(conn, &p, &registry()).is_err(), "INV-3 必须在写入时挡住");
        Ok(())
    }

    #[test]
    fn db_check_blocks_e0_single_source() -> Result<(), Box<dyn std::error::Error>> {
        let db = Db::open_in_memory(&registry())?;
        let conn = db.connection();
        seed_sku(conn)?;
        let mut p = base_param();
        p.evidence_grade = Grade::E0;
        p.source_count = 1;
        assert!(upsert_param(conn, &p, &registry()).is_err(), "INV-2 下限必须在写入时挡住");
        Ok(())
    }

    #[test]
    fn db_check_blocks_half_anchor() -> Result<(), Box<dyn std::error::Error>> {
        let db = Db::open_in_memory(&registry())?;
        let conn = db.connection();
        seed_sku(conn)?;
        let mut p = base_param();
        p.normalization_target_version = None;
        assert!(upsert_param(conn, &p, &registry()).is_err(), "只有 slot_id 没版本 = 没锚点");
        Ok(())
    }

    #[test]
    fn write_path_rejects_manual_entry_without_anchor() -> Result<(), Box<dyn std::error::Error>> {
        // 关键负例：DB 层全过（锚点成对、等级合法），但锚点指向不存在的槽。
        // N-83-3 之后**写入路径自己就要拒**，不能等下次启动 guard_params 才发现。
        let db = Db::open_in_memory(&registry())?;
        let conn = db.connection();
        seed_sku(conn)?;
        let mut p = base_param();
        p.slot_id = Some("ghost_slot".into());
        p.manual_entry = true;
        p.evidence_grade = Grade::E1s;
        p.source_count = 0;
        p.source_domains = vec![];
        match upsert_param(conn, &p, &registry()) {
            Err(UpsertError::Invariant(v)) => {
                assert_eq!(v.len(), 1);
                assert_eq!(v[0].code, "INV-1");
            }
            other => panic!("应当在写入时被 INV-1 拒绝，实际：{other:?}"),
        }
        // 且库里没留下半条
        let n: i64 = conn.query_row("SELECT count(*) FROM sku_param", [], |r| r.get(0))?;
        assert_eq!(n, 0, "被拒的写入不得落库");
        Ok(())
    }

    #[test]
    fn startup_guard_still_catches_rows_written_by_others() -> Result<(), Box<dyn std::error::Error>> {
        // 启动巡检仍要有意义：库文件可能被外部工具改过、或来自旧版本。
        // 这里绕过 upsert_param 直接写 SQL，模拟「别人写进来的坏行」。
        let db = Db::open_in_memory(&registry())?;
        let conn = db.connection();
        seed_sku(conn)?;
        conn.execute(
            "INSERT INTO sku_param (sku_model, slot_id, normalization_target_version,
                 param_value_raw, source_type, manual_entry, evidence_grade,
                 source_count, source_domains)
             VALUES ('TEST-0001','ghost_slot',2,'370','manual_typed',1,'E1-s',0,'[]')",
            [],
        )?;
        let v = guard_params(conn, &registry())?;
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].code, "INV-1");
        Ok(())
    }

    #[test]
    fn guard_passes_legal_rows() -> Result<(), Box<dyn std::error::Error>> {
        let db = Db::open_in_memory(&registry())?;
        let conn = db.connection();
        seed_sku(conn)?;
        upsert_param(conn, &base_param(), &registry())?;
        let mut m = base_param();
        m.manual_entry = true;
        m.evidence_grade = Grade::E1s;
        m.source_url = None;
        m.source_count = 0;
        m.source_domains = vec![];
        upsert_param(conn, &m, &registry())?;
        assert!(guard_params(&conn, &registry())?.is_empty());
        Ok(())
    }

    #[test]
    fn null_slot_rows_do_not_duplicate() -> Result<(), Box<dyn std::error::Error>> {
        // B-84-1（T12 第 84 轮实测）：`slot_id` 可空且是 PK 成员时 SQLite 的 NULL 永不冲突，
        // `ON CONFLICT` 不命中 → upsert 退化成纯 INSERT，重导一次行数翻倍且不报错。
        let db = Db::open_in_memory(&registry())?;
        let conn = db.connection();
        seed_sku(conn)?;
        let mut clue = base_param();
        clue.slot_id = None;
        clue.normalization_target_version = None;
        clue.evidence_grade = Grade::E2;
        clue.norm_value = None;
        clue.source_type = "quote_desc".into();
        upsert_param(conn, &clue, &registry())?;
        upsert_param(conn, &clue, &registry())?;
        let n: i64 = conn.query_row(
            "SELECT count(*) FROM sku_param WHERE slot_id IS NULL",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(n, 1, "无锚点行必须只留一行（B-84-1 解除判据：count == 1）");
        Ok(())
    }

    #[test]
    fn legacy_12_column_db_gets_migrated() -> Result<(), Box<dyn std::error::Error>> {
        // B-84-3：老库（无 fetched_at）不能被 `CREATE IF NOT EXISTS` 修好，
        // 必须靠迁移补列；补不出来就不能返回可用连接。
        let path = std::env::temp_dir().join(format!(
            "ictwb-legacy-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        {
            let old = Connection::open(&path)?;
            old.execute_batch(
                "CREATE TABLE sku_param (
                     sku_model TEXT NOT NULL, slot_id TEXT,
                     normalization_target_version INTEGER, param_value_raw TEXT,
                     norm_value TEXT, source_url TEXT, source_type TEXT NOT NULL,
                     verified INTEGER NOT NULL DEFAULT 0, manual_entry INTEGER NOT NULL DEFAULT 0,
                     evidence_grade TEXT NOT NULL, source_count INTEGER NOT NULL DEFAULT 0,
                     source_domains TEXT NOT NULL DEFAULT '[]',
                     PRIMARY KEY (sku_model, slot_id));",
            )?;
            let n: i64 = old.query_row(
                "SELECT count(*) FROM pragma_table_info('sku_param')",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(n, 12, "前置：老库确实 12 列");
        }
        let db = Db::open(&path, &registry())?;
        let cols: i64 = db.connection().query_row(
            "SELECT count(*) FROM pragma_table_info('sku_param')",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(cols, 13, "迁移后必须是 13 列");
        let v: i32 = db
            .connection()
            .query_row("PRAGMA user_version", [], |r| r.get(0))?;
        assert_eq!(v, SCHEMA_VERSION, "版本号要记账");
        drop(db);
        let _ = std::fs::remove_file(&path);
        Ok(())
    }

    #[test]
    fn db_newer_than_binary_is_refused() -> Result<(), Box<dyn std::error::Error>> {
        let path = std::env::temp_dir().join(format!(
            "ictwb-newer-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        {
            let newer = Connection::open(&path)?;
            newer.pragma_update(None, "user_version", SCHEMA_VERSION + 1)?;
        }
        let r = Db::open(&path, &registry());
        assert!(
            matches!(r, Err(DbError::Schema(_))),
            "库版本高于程序必须拒绝打开，不得用旧代码写新库"
        );
        let _ = std::fs::remove_file(&path);
        Ok(())
    }

    #[test]
    fn domains_roundtrip() -> Result<(), Box<dyn std::error::Error>> {
        let db = Db::open_in_memory(&registry())?;
        let conn = db.connection();
        seed_sku(conn)?;
        let mut p = base_param();
        p.evidence_grade = Grade::E0;
        p.source_count = 2;
        p.source_domains = vec!["a.example".into(), "b.example".into()];
        upsert_param(conn, &p, &registry())?;
        let v = guard_params(conn, &registry())?;
        assert!(v.is_empty(), "两独立域名应满足 INV-2：{v:?}");
        Ok(())
    }
}
