//! SQLite 接入层。**bundled** 编译（第 82 轮 T12 裁定）：system 会让 A 版 / B 版链到
//! 两个不同版本的 macOS 自带 SQLite，违反 D-027「同一实现、同一输出」。
//!
//! 本 crate 只做三件事：建库 / 迁移 / 启动自检。任何判级、匹配、打分逻辑不得写在这里（R-01/R-02）。

use std::path::Path;

use ictwb_schema::{Grade, ParamField, SkuParam, SlotRegistry, Violation, check_all};
use rusqlite::{Connection, Result as SqlResult, params};

/// DDL 清单。顺序有意义：`composition_edge` 与 `sku_param` 都外键引用 `sku`，
/// `sku` 又引用 `quote_file`，故按「被引用者在前」排列。
const DDL: &[&str] = &[
    include_str!("../../schema/sql/quote_file.sql"),
    include_str!("../../schema/sql/sku.sql"),
    include_str!("../../schema/sql/param_field.sql"),
    include_str!("../../schema/sql/sku_param.sql"),
    include_str!("../../schema/composition.sql"),
    include_str!("../../schema/sql/audit_log.sql"),
    include_str!("../../schema/sql/substitution_graph.sql"),
    include_str!("../../schema/sql/rule.sql"),
    include_str!("../../schema/sql/case_lib.sql"),
    include_str!("../../schema/sql/spec_job_item.sql"),
    include_str!("../../schema/sql/batch_audit.sql"),
    include_str!("../../schema/sql/param_stale.sql"),
    include_str!("../../schema/sql/sku_param_live.sql"),
];

/// v12（2026-12-13，round 422）：新增视图 `sku_param_live`（排除 `param_stale` 登记过的行）。
/// 读能力一律走视图，`FROM sku_param` 只留给写入/登记/存在性检查（`check_param_reads.py` 守）。
///
/// v11（2026-12-13，round 421）：新增 `param_stale`（旧口径遗留行登记簿，只登记不删行）。
/// 引擎取参时排除登记过的那几行——否则 D-528 作废的口径还让机型满足硬约束（P2-413-1）。
///
/// 库结构版本。改 DDL 必须 +1，并在这里补迁移动作。
///
/// v3（2026-12-08，C-94-1）：`composition_edge` 的表级 `UNIQUE` 换成表达式唯一索引
/// `ux_composition_edge_key (..., COALESCE(req_group,''))`——原写法对 NULL 组不生效，
/// 而 90/112 条真实边的组是 NULL。列数未变，`migrate` 重跑 DDL 即补建索引。
///
/// 为什么要版本号（B-84-3）：`CREATE TABLE IF NOT EXISTS` 对**已存在的表**什么都不做，
/// 给 `sku_param` 加一列不会让老库多出这一列。没有版本号时，「老库缺列」只能等运行期
/// 报 `no such column` 才发现，而那一刻用户的数据已经在往里写。
/// v4（2026-12-08，M1 审计落盘）：新增 `audit_log` + 三条 append-only 触发器
/// （`audit_log_no_update` / `audit_log_no_delete` / `audit_log_no_replace`）。只增表，不改旧表。
/// v5（2026-12-08，N-163-3）：`audit_log` 增 `note` 列，接住审计行 v2 的 `note` 段
/// （`RunReport.note` 是改判理由原话，此前只活在内存里、报告完就丢）。
/// DDL 每轮 `migrate` 都按 `IF NOT EXISTS` 重放，所以后补的触发器在下次打开旧 v4 库时也会建上
/// （只要 `user_version <= SCHEMA_VERSION`），不必为「加触发器」单独升版本号。
/// v6（2026-12-09，D-440）：新增 `substitution_graph`（替代关系图）与 `rule`（自然语言规则），
/// 两张都是 M2 主链要用而库里一直缺的表。只增表，不改旧表，旧库按备份流程升。
/// v8（2026-12-12，D-587）：新增 `spec_job_item`（补参队列：首次失败日 / 下次 due / 尝试次数）。
/// 只增表，不改旧表；老库（v7 及以下）按既有 `backup_before_upgrade` 备份后 `migrate` 重放 DDL 即补建。
/// **注意**：表建了不等于补参在跑——调度入口在 `ictwb_spec_job::schedule`，App 侧调用点仍待壳落地。
/// v9（2026-12-13，round 385 当日、**从未发布**）：`batch_audit` 的首版形状（`source TEXT` 可空、
/// 非 STRICT）。**v9 形状自 round 387 起作废**——它只活过同一天、没出过仓，不构成兼容承诺。
/// v10（2026-12-13，round 387，D-587 批次账定稿）：`batch_audit` 改 STRICT + `source` 四值枚举
/// NOT NULL。**v9 形状的库不再靠「删表」升级**：`migrate` 见 v9 旧形状时——
///   ① 表里 0 行 → 自动 DROP 后按新 DDL 重建（无审计可失，零成本）；
///   ② 表里有行 → **拒绝打开**并指向 `scripts/upgrade_batch_audit_v9.py`：
///      先 `VACUUM INTO` 备份、`CREATE TABLE batch_audit_keep AS SELECT`、再按新 DDL 重建、
///      逐行回灌（`source NULL → 'none'`）。**有行的库禁止 DROP**——append-only 的账
///      不能靠删表升级（round 386 审查 P3-386-1）。
/// 只增表，不改旧表；旧库按既有备份流程升。
pub const SCHEMA_VERSION: i32 = 12;

/// 每张表**含主键在内的全部列**数（与 `core/schema/sql/*.sql` 的 DDL 逐表对齐，
/// 数的是 `pragma_table_info` 的行数，主键列也算一列）。
/// 为什么写死在这里而不是只查 `sku_param`（N-85-4）：
///   只验一张表，别的表被旧 DDL 建窄了照样放行——那正是"局部绿灯"。
pub const TABLE_COLUMNS: &[(&str, i64)] = &[
    ("quote_file", 8),
    ("sku", 12),
    ("param_field", 5),
    ("sku_param", 13),
    ("composition_edge", 13),
    ("audit_log", 12),
    ("substitution_graph", 9),
    ("rule", 9),
    ("case_lib", 10),
    ("spec_job_item", 10),
    ("batch_audit", 13),
];

/// 库内 DDL 对象的「形态指纹」：type + name + 原始 SQL，按名字排序拼成一行。
///
/// 为什么需要它（C-95-1 / T12 第 95 轮）：`user_version` 只覆盖「表有几列」，
/// 覆盖不了 `CREATE TABLE IF NOT EXISTS` 改不动的对象——表级约束、已有索引的定义、
/// 视图列。v2→v3 就是这样：列数没变，旧库照样被写上 3，而表体里还留着那条
/// 「对 NULL 不生效」的表级 `UNIQUE`。**版本戳替旧库作了伪证。**
/// 指纹比对把「列集合 + 所有 DDL 对象」一起纳入，与 `migrate` 的注释同一句话。
pub fn schema_fingerprint(conn: &Connection) -> SqlResult<String> {
    let mut stmt = conn.prepare(
        "SELECT type, name, COALESCE(sql,'') FROM sqlite_master
         WHERE name NOT LIKE 'sqlite_%' ORDER BY type, name",
    )?;
    let rows = stmt.query_map([], |r| {
        // 一个对象一行：SQL 文本里的换行先转义掉，否则多行 DDL 会把指纹切碎，
        // 差异比对就退化成「两边都碎得一样」→ 报 0 处却判不相等（实测踩过）。
        let sql: String = r.get(2)?;
        Ok(format!(
            "{}|{}|{}",
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            sql.replace('\n', "\\n")
        ))
    })?;
    Ok(rows.collect::<SqlResult<Vec<_>>>()?.join("\n"))
}

/// 本程序「应该」建出来的指纹：拿同一份 DDL 在内存库跑一遍再取指纹。
///
/// 用「跑一遍」而不是写死一个常量：常量会随 DDL 改动而忘更新，那时断言就变成
/// 第二次伪证。这里每次都与源码同步，没有可忘的东西。
pub fn expected_schema_fingerprint() -> SqlResult<String> {
    let conn = Connection::open_in_memory()?;
    for ddl in DDL {
        conn.execute_batch(ddl)?;
    }
    schema_fingerprint(&conn)
}

/// 比较两个指纹，返回人类可读的差异（按对象名给「多了 / 少了 / 定义不同」）。
fn fingerprint_diff(actual: &str, expect: &str) -> Vec<String> {
    use std::collections::BTreeMap;
    let parse = |s: &str| -> BTreeMap<String, String> {
        s.lines()
            .filter_map(|ln| {
                let mut it = ln.splitn(3, '|');
                let ty = it.next()?;
                let name = it.next()?;
                let sql = it.next().unwrap_or("");
                Some((format!("{ty}:{name}"), sql.to_string()))
            })
            .collect()
    };
    let (a, e) = (parse(actual), parse(expect));
    let mut out = Vec::new();
    for (k, v) in &e {
        match a.get(k) {
            None => out.push(format!("缺对象 {k}")),
            Some(got) if got != v => out.push(format!("定义不同 {k}")),
            _ => {}
        }
    }
    for k in a.keys() {
        if !e.contains_key(k) {
            out.push(format!("多出对象 {k}（旧版残留）"));
        }
    }
    out
}

/// 打开数据库的唯一入口。**连接不外泄**：拿到的 `Db` 保证「已迁移 + 已过启动自检」，
/// 这样「忘了 migrate」「忘了 guard」在类型上就不可表示（B-84-3）。
#[derive(Debug)]
pub struct Db {
    conn: Connection,
}

#[derive(Debug)]
pub enum DbError {
    Sql(rusqlite::Error),
    /// 升级前备份失败。**中止打开**而不是继续：没有退路的原地升级比不升级更贵
    /// （N-164-4：v3 真实库里有 537 型号 + 112 条边，删库重导不是零成本）。
    Backup(String),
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
            DbError::Backup(m) => write!(f, "升级前备份失败：{m}"),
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

/// 旧库升级前先留一份 `{file}.bak-v{found}`（已存在就不覆盖）。
///
/// 为什么现在做：`migrate` 是原地改文件库；v5 之后任何一次「加列」都只能删库重导，
/// 而真实库里有型号与组合边（N-164-4）。备份是唯一零成本的退路。
///
/// 只在 `0 < found < SCHEMA_VERSION` 时做：全新库、同版本库、以及「未来库」都不备份
/// （后者本来就要被拒，备份等于给垃圾文件）。
/// 备份自检：能打开、版本等于升级前、`integrity_check == ok`。
/// 不达标就返回原因，由调用方决定「删掉」还是「改名留证」。
fn verify_backup(bak: &Path, expect_v: i32, live: &Connection) -> Result<(), String> {
    let c = Connection::open(bak).map_err(|e| e.to_string())?;
    let v: i32 = c
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if v != expect_v {
        return Err(format!("副本 user_version={v}，应为 {expect_v}"));
    }
    let ok: String = c
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if ok != "ok" {
        return Err(format!("副本完整性检查未通过：{ok}"));
    }
    // 「版本对、完整性 ok」还不足：上一版只拷主文件时，产出过「版本 3、结构完好、内容 0 行」
    // 的空壳备份（N-165-1 / N-166-2）。所以再比对每张表的行数——这是最便宜的「内容一样新」判据。
    for (table, _) in TABLE_COLUMNS {
        let count = |conn: &Connection| -> Option<i64> {
            conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .ok()
        };
        match (count(live), count(&c)) {
            (Some(a), Some(b)) if a == b => {}
            (Some(a), Some(b)) => {
                return Err(format!(
                    "副本 `{table}` 有 {b} 行，活库有 {a} 行（备份不是最新态）"
                ))
            }
            (Some(a), None) => {
                return Err(format!("副本缺表 `{table}`（活库有 {a} 行）"));
            }
            (None, _) => {} // 活库里没有这张表：不判
        }
    }
    Ok(())
}

fn backup_before_upgrade(path: &Path, conn: &Connection) -> Result<(), DbError> {
    let found: i32 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(DbError::Sql)?;
    if found <= 0 || found >= SCHEMA_VERSION {
        return Ok(());
    }
    let bak = path.with_file_name(format!(
        "{}.bak-v{found}",
        path.file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "db".to_string())
    ));
    if bak.exists() {
        // 已存在就「不覆盖」——但旧一份可能是上一版代码留下的空壳（N-166-2）。
        // 所以不覆盖 ≠ 不检查：自检不过就改名留证据，再重做一份。
        match verify_backup(&bak, found, conn) {
            Ok(()) => return Ok(()),
            Err(why) => {
                let stamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let bad = bak.with_file_name(format!(
                    "{}.bad-{stamp}",
                    bak.file_name().unwrap().to_string_lossy()
                ));
                std::fs::rename(&bak, &bad).map_err(|e| {
                    DbError::Backup(format!(
                        "旧备份 {bak:?} 自检不过（{why}），又无法改名留证（{e}）；已中止打开"
                    ))
                })?;
            }
        }
    }

    // 扫描不是「拷个文件」这一步：库一直是 WAL（`configure()` 每次打开都设），
    // 已提交但还没回写主文件的事务躺在 `-wal` 里。只 `fs::copy` 主文件 = 拷到一份
    // 「版本号对、内容是旧的甚至空的」备份，而它唯一的作用就是出事时救场（N-165-1）。
    // 先 TRUNCATE checkpoint 把 `-wal` 收口进主文件；被别的进程占着就中止，不给半成品。
    let busy: i64 = conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))
        .map_err(DbError::Sql)?;
    if busy != 0 {
        return Err(DbError::Backup(format!(
            "库正被其它进程写入（{path:?}），拿不到一致快照；请先关闭其它打开它的程序再试"
        )));
    }

    std::fs::copy(path, &bak).map_err(|e| {
        DbError::Backup(format!(
            "无法把 {path:?} 复制到 {bak:?}（{e}）；已中止打开，避免把老库原地改成新版却无退路"
        ))
    })?;

    // 新备份也必须过同一套自检：留一份「看起来正常」的坏备份比没有更危险。
    if let Err(why) = verify_backup(&bak, found, conn) {
        let _ = std::fs::remove_file(&bak);
        return Err(DbError::Backup(format!(
            "备份自检失败（{why}）→ 已删除 {bak:?}；不升级"
        )));
    }
    Ok(())
}

impl Db {
    /// 打开（必要时创建）并完成 配置 → 迁移 → 启动自检。
    ///
    /// `foreign_keys` 必须显式打开：SQLite 默认**不**强制外键，不打开等于 DDL 里的
    /// `REFERENCES` 全成注释。
    pub fn open(path: impl AsRef<Path>, registry: &SlotRegistry) -> Result<Db, DbError> {
        let path = path.as_ref();
        let conn = Connection::open(path)?;
        if path.exists() {
            backup_before_upgrade(path, &conn)?;
        }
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
    /// 裸连接。**已知口子（N-85-2）**：拿到 `&Connection` 就能直接 `INSERT`，绕过
    /// [`upsert_param`] 的写入守卫与 [`Db::guard`] 的启动巡检——第 85 轮裁定的处置是
    /// 「保留，但必须在文档写明为已知口子」，不改成私有不等于它是安全的。
    ///
    /// 允许的用法（就这三类）：
    /// 1. 只读查询（`query_row` / `prepare` 后 `SELECT`）；
    /// 2. 生产写入路径内部：`upsert_param` 之外的表（`sku` / `quote_file` / `composition_edge`）
    ///    由各自模块的事务写入，这些模块自己负责校验；
    /// 3. 测试里造「别人写进来的坏行」，用来证明巡检抓得住（见
    ///    `startup_guard_still_catches_rows_written_by_others`）。
    ///
    /// **不得**在业务代码里用它绕开 [`upsert_param`] 写 `sku_param`：那样写进去的行没有锚点校验，
    /// 只能等下次 `Db::guard` 才发现，且调用方拿不到拒绝原因（`UpsertError`）。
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

/// v9 旧形状 `batch_audit`（`source` 可空、非 STRICT）→ v10 的升级入口。
///
/// 这里只做**快速路径**（`source` 可空，最常见的 v9 形状）；其它只差在表体 / 索引 /
/// 触发器上的形状，由 `migrate` 尾部的指纹分支兜底：**差异只涉及 `batch_audit` 且 0 行
/// 时同样自动重建**。所以「0 行自动重建」对**所有** batch_audit 形状成立，不只是 source 可空这一种。
///
/// 只有「表在 + `source` 可空」才算旧形状：v10 的 `source` 是 `NOT NULL`，`pragma_table_info`
/// 的 `notnull` 直接可分，不必比对整段 DDL 文本（后者对空白/注释敏感）。
fn upgrade_legacy_batch_audit(conn: &Connection) -> Result<(), DbError> {
    let exists: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='batch_audit'",
        [],
        |r| r.get(0),
    )?;
    if exists == 0 {
        return Ok(());
    }
    let notnull: Option<i64> = conn
        .query_row(
            "SELECT \"notnull\" FROM pragma_table_info('batch_audit') WHERE name='source'",
            [],
            |r| r.get(0),
        )
        .ok();
    // `source` 列不在（更早的试验形状）也按旧形状处理：一律走同一条升级路径。
    let legacy = notnull.map(|n| n == 0).unwrap_or(true);
    if !legacy {
        return Ok(());
    }
    // 计数与 DROP 圈进一个写事务：`migrate` 跑在自动提交态，两句之间若有另一进程塞一行，
    // 那一行会被 DROP 带走。单进程 App 实际不会发生，但守住只要三行（round 387 审查 §3b）。
    let own_tx = conn.is_autocommit();
    if own_tx {
        conn.execute_batch("BEGIN IMMEDIATE")?;
    }
    let rows: i64 = conn.query_row("SELECT count(*) FROM batch_audit", [], |r| r.get(0))?;
    if rows > 0 {
        if own_tx {
            conn.execute_batch("ROLLBACK")?;
        }
        return Err(DbError::Schema(format!(
            "batch_audit 是 v9 当日未发布的旧形状（`source` 可空、非 STRICT），且已有 {rows} 行审计记录。             **禁止 DROP**：append-only 的账不能靠删表升级。请先跑              `python3 scripts/upgrade_batch_audit_v9.py --db <该库>`：             它会 VACUUM INTO 备份 → 原表数据暂存 → 按 v10 DDL 重建 → 逐行回灌（source NULL → 'none'）"
        )));
    }
    // 零行：没有审计可失，自动重建（下一次 DDL 循环会按新形状建表）。
    conn.execute_batch("DROP TABLE batch_audit")?;
    if own_tx {
        conn.execute_batch("COMMIT")?;
    }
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
    // v9 旧形状 → v10：必须是**升级动作**，不是「删库重导」的注释建议（round 387，收 386 P3）。
    // 空表自动重建（无审计可失）；有行拒绝打开并指向带备份与逐行回灌的脚本——账不能靠删表升级。
    upgrade_legacy_batch_audit(conn)?;
    for ddl in DDL {
        conn.execute_batch(ddl)?;
    }
    // 为什么不再 ALTER 补列（C-85-1 判 (a)，T12 第 85 轮）：
    //   12 列的 `sku_param` 是一个**从未发布过**的库形态（v0/v1 没有对外发过），
    //   为它写 ALTER 等于给不存在的用户造兼容层（R-29 禁止兼容层）。
    //   更关键的是 `CREATE TABLE IF NOT EXISTS` 不会补 CHECK/索引：
    //   ALTER 之后新列是有的，三条 CHECK 与 `ux_sku_param_anchor` 却是缺的——
    //   库"看起来"升到了 v2，"实际"仍是不合规的旧结构。那是拿版本戳撒谎。
    //   所以：列数不符一律拒，让人工决定删库重建还是另行迁移，绝不自作聪明修。
    for (table, expect) in TABLE_COLUMNS {
        let cols: i64 = conn.query_row(
            "SELECT count(*) FROM pragma_table_info(?1)",
            params![table],
            |r| r.get(0),
        )?;
        if cols != *expect {
            // append-only 表的列数不符同样不能靠删库解决——那是拿删表升级账本（round 387 审查 §2 同类）。
            let remedy = if *table == "batch_audit" {
                "batch_audit 是 append-only 账本，**不得删库/删表解决**：请跑 \
                 `python3 scripts/upgrade_batch_audit_v9.py --db <该库>`（备份 → 暂存 → 重建 → 回灌）"
            } else {
                "旧库不做自动补列（补了也不补 CHECK/索引，等于假升级）；请删库重导或按 docs 人工迁移"
            };
            return Err(DbError::Schema(format!(
                "{table} 实际 {cols} 列（应为 {expect}）：结构不是本程序建的那一版。{remedy}"
            )));
        }
    }
    // 形态断言（C-95-1）：列数相符不代表表体是新版——表级约束 / 索引定义 / 视图列
    // 都是 `CREATE TABLE IF NOT EXISTS` 改不动的东西。不符即拒开，绝不给旧库盖上
    // 新版版本戳（那正是 `migrate` 上面注释反对的「拿版本戳撒谎」）。
    let expect = expected_schema_fingerprint().map_err(DbError::Sql)?;
    let mut actual = schema_fingerprint(conn).map_err(DbError::Sql)?;
    if actual != expect {
        let diff = fingerprint_diff(&actual, &expect);
        // 形状只差在 batch_audit、且表里 0 行 → 与 v9 快速路径同一条规则：无审计可失，自动重建。
        // 有行则一步都不许动，落到下面「禁止删库」的报错里（round 387 审查 §3a：让注释说的
        // 「0 行自动重建」对所有形状都成立，而不是只对 source 可空那一种）。
        let only_batch_audit = !diff.is_empty() && diff.iter().all(|d| d.contains("batch_audit"));
        if only_batch_audit {
            let rows: i64 = conn.query_row("SELECT count(*) FROM batch_audit", [], |r| r.get(0))?;
            if rows == 0 {
                let own_tx = conn.is_autocommit();
                if own_tx {
                    conn.execute_batch("BEGIN IMMEDIATE")?;
                }
                let still_zero: i64 =
                    conn.query_row("SELECT count(*) FROM batch_audit", [], |r| r.get(0))?;
                if still_zero == 0 {
                    conn.execute_batch("DROP TABLE batch_audit")?;
                    for ddl in DDL {
                        conn.execute_batch(ddl)?;
                    }
                }
                if own_tx {
                    conn.execute_batch("COMMIT")?;
                }
                actual = schema_fingerprint(conn).map_err(DbError::Sql)?;
            }
        }
    }
    if actual != expect {
        let diff = fingerprint_diff(&actual, &expect);
        // append-only 表不能「删库重导」解决：那等于拿删表升级账本（386 审查 P3-386-1）。
        let hint = if diff.iter().any(|d| d.contains("batch_audit")) {
            "batch_audit 是 append-only 账本，**不得删库/删表解决**：请跑 \
             `python3 scripts/upgrade_batch_audit_v9.py --db <该库>`（VACUUM INTO 备份 → 暂存数据 → \
             按 v10 DDL 重建 → 逐行回灌）；其它表可删库重导或按 docs 人工迁移"
        } else {
            "旧库不做自动改表；请删库重导，或按 docs 人工迁移"
        };
        return Err(DbError::Schema(format!(
            "库对象形态与源码不一致（{} 处）：{}。             {hint}",
            diff.len(),
            diff.join("；")
        )));
    }
    if found != SCHEMA_VERSION {
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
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
    /// 槽位注册表为空：**写入层**的护栏（C-85-2，T12 第 85 轮）。
    ///
    /// 为什么判在 `upsert_param` 内部而不是只判在 `import_params` 入口：
    /// 入口判断只护住「一条路」。任何绕过 `import_params`、直接拿 `connection()`
    /// 写参数的新代码（M1 #9 之后必然出现）都会漏过去，而空表下 `anchor_ok` 全假
    /// → 全判 E3 → `check_all` 静默放行 → R 归零而无人报错。
    /// 护栏要贴在最底层的写口上，才不会被「以后再加的调用者」绕开。
    RegistryEmpty,
    Invariant(Vec<Violation>),
    Sql(rusqlite::Error),
}

impl std::fmt::Display for UpsertError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UpsertError::RegistryEmpty => write!(
                f,
                "槽位注册表为空，拒绝写入参数（REGISTRY_EMPTY）：空表下全部参数会静默判 E3"
            ),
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
    if registry.is_empty() {
        return Err(UpsertError::RegistryEmpty);
    }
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

    /// v9 当日未发布形状（`source` 可空、非 STRICT）。升级用例只在这里出现这份 DDL，
    /// 别处只认 v10——它是一条**历史形状**，不是可继续使用的第二个版本。
    const LEGACY_V9_BATCH_AUDIT: &str = "CREATE TABLE batch_audit (
        batch_id TEXT PRIMARY KEY, recorded_at TEXT NOT NULL, dump_dir TEXT NOT NULL,
        files INTEGER NOT NULL, understood INTEGER NOT NULL, models INTEGER NOT NULL,
        source TEXT, reason TEXT, due INTEGER NOT NULL, written INTEGER NOT NULL,
        params_empty INTEGER NOT NULL, not_found INTEGER NOT NULL, not_fetched INTEGER NOT NULL
    );";

    fn legacy_db(with_row: bool) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(LEGACY_V9_BATCH_AUDIT).unwrap();
        conn.pragma_update(None, "user_version", 9).unwrap();
        if with_row {
            conn.execute(
                "INSERT INTO batch_audit (batch_id, recorded_at, dump_dir, files, understood, models,
                 source, reason, due, written, params_empty, not_found, not_fetched)
                 VALUES ('b-legacy','2026-12-13T00:00:00Z','d',1,1,1,NULL,'rejected',1,0,0,0,1)",
                [],
            )
            .unwrap();
        }
        conn
    }

    #[test]
    fn empty_v9_batch_audit_is_rebuilt_by_migrate() {
        let conn = legacy_db(false);
        migrate(&conn).expect("零行旧形状应自动重建");
        let notnull: i64 = conn
            .query_row(
                "SELECT \"notnull\" FROM pragma_table_info('batch_audit') WHERE name='source'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(notnull, 1, "重建后 source 必须 NOT NULL");
        let v: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(v, SCHEMA_VERSION as i64);
    }

    #[test]
    fn v9_batch_audit_with_rows_refuses_instead_of_dropping() {
        let conn = legacy_db(true);
        let err = migrate(&conn).expect_err("有行的旧账必须拒绝，不许 DROP").to_string();
        assert!(err.contains("禁止 DROP"), "{err}");
        assert!(err.contains("upgrade_batch_audit_v9.py"), "要给出可执行出路：{err}");
        let n: i64 = conn.query_row("SELECT count(*) FROM batch_audit", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1, "拒绝之后那一行必须还在");
    }

    /// 「中间形状」：`source NOT NULL` 但非 STRICT、无枚举 CHECK——指纹分得出来、v9 快速路径分不出来。
    const MID_SHAPE_BATCH_AUDIT: &str = "CREATE TABLE batch_audit (
        batch_id TEXT PRIMARY KEY, recorded_at TEXT NOT NULL, dump_dir TEXT NOT NULL,
        files INTEGER NOT NULL, understood INTEGER NOT NULL, models INTEGER NOT NULL,
        source TEXT NOT NULL, reason TEXT, due INTEGER NOT NULL, written INTEGER NOT NULL,
        params_empty INTEGER NOT NULL, not_found INTEGER NOT NULL, not_fetched INTEGER NOT NULL
    );";

    fn mid_shape_db(with_row: bool) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(MID_SHAPE_BATCH_AUDIT).unwrap();
        conn.pragma_update(None, "user_version", 9).unwrap();
        if with_row {
            conn.execute(
                "INSERT INTO batch_audit (batch_id, recorded_at, dump_dir, files, understood, models,
                 source, reason, due, written, params_empty, not_found, not_fetched)
                 VALUES ('b-mid','2026-12-13T00:00:00Z','d',1,1,1,'flag','x',1,1,0,0,0)",
                [],
            )
            .unwrap();
        }
        conn
    }

    #[test]
    fn non_strict_batch_audit_with_zero_rows_is_rebuilt() {
        let conn = mid_shape_db(false);
        migrate(&conn).expect("零行 + 差异只在 batch_audit：应自动重建（不只是 source 可空那一种）");
        let notnull: i64 = conn
            .query_row(
                "SELECT \"notnull\" FROM pragma_table_info('batch_audit') WHERE name='source'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(notnull, 1);
        let v: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(v, SCHEMA_VERSION as i64);
    }

    #[test]
    fn non_strict_batch_audit_with_rows_points_to_upgrade_script() {
        let conn = mid_shape_db(true);
        let err = migrate(&conn).expect_err("有行时不许自动重建").to_string();
        assert!(err.contains("upgrade_batch_audit_v9.py"), "{err}");
        assert!(err.contains("不得删库"), "{err}");
        let n: i64 = conn.query_row("SELECT count(*) FROM batch_audit", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1, "拒绝之后那一行必须还在");
    }

    #[test]
    fn batch_audit_column_mismatch_never_advises_dropping_db() {
        let conn = Connection::open_in_memory().unwrap();
        // 少一列：`not_fetched` 缺
        conn.execute_batch(
            "CREATE TABLE batch_audit (batch_id TEXT PRIMARY KEY, recorded_at TEXT NOT NULL,
             dump_dir TEXT NOT NULL, files INTEGER NOT NULL, understood INTEGER NOT NULL,
             models INTEGER NOT NULL, source TEXT NOT NULL, reason TEXT, due INTEGER NOT NULL,
             written INTEGER NOT NULL, params_empty INTEGER NOT NULL, not_found INTEGER NOT NULL);",
        )
        .unwrap();
        let err = migrate(&conn).expect_err("列数不符必须拒").to_string();
        assert!(err.contains("upgrade_batch_audit_v9.py"), "append-only 表要给出可执行出路：{err}");
        assert!(!err.contains("请删库重导"), "不能建议删库：{err}");
    }

    fn registry() -> SlotRegistry {
        SlotRegistry::new().with("poe_budget_w", 2)
    }

    /// 造两个 SKU，供组合边外键用（型号全为中性占位 ID，R-03）。
    fn seed_two_skus(conn: &Connection) -> SqlResult<()> {
        conn.execute(
            "INSERT INTO quote_file (quote_file_id, brand, file_sha256, column_map_json)
             VALUES ('qf-t', 'neutral', 'sha-t', '{}')",
            [],
        )?;
        for id in ["PM-0001", "PM-0002"] {
            conn.execute(
                "INSERT INTO sku (sku_id, brand, role, price, quote_file_id)
                 VALUES (?1, 'neutral', 'finished', 1.0, 'qf-t')",
                params![id],
            )?;
        }
        Ok(())
    }

    fn insert_edge(conn: &Connection, edge_id: &str, group: Option<&str>) -> SqlResult<usize> {
        conn.execute(
            "INSERT INTO composition_edge
                (edge_id, parent_sku, child_sku, relation, part_kind, req_group,
                 evidence_ref, evidence_grade)
             VALUES (?1, 'PM-0001', 'PM-0002', 'requires', 'psu', ?2, '手册', 'E1')",
            params![edge_id, group],
        )
    }

    #[test]
    fn null_group_edge_is_unique_too() -> Result<(), Box<dyn std::error::Error>> {
        // C-94-1(a)：表级 UNIQUE 对 NULL 组不生效（NULL 互不相等），
        // 所以唯一性必须由表达式唯一索引 COALESCE(req_group,'') 保证。
        let db = Db::open_in_memory(&registry())?;
        let conn = db.connection();
        seed_two_skus(conn)?;
        insert_edge(conn, "e1", None)?;
        let second = insert_edge(conn, "e2", None);
        assert!(second.is_err(), "同一条无组边插第二次必须被拒，否则约束是假的");

        insert_edge(conn, "e3", Some("G1"))?;
        let dup_group = insert_edge(conn, "e4", Some("G1"));
        assert!(dup_group.is_err(), "同组边插第二次也必须被拒");

        // 新库里不许再留着那条「对 NULL 不生效」的表级 UNIQUE：
        // 只剩主键自动索引 1 个 + 表达式唯一索引 1 个。
        let uniq: i64 = conn.query_row(
            "SELECT count(*) FROM pragma_index_list('composition_edge') WHERE origin = 'u'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(uniq, 0, "表级 UNIQUE 必须已删（origin='u' 应为 0）");
        let named: i64 = conn.query_row(
            "SELECT count(*) FROM pragma_index_list('composition_edge')
              WHERE name = 'ux_composition_edge_key'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(named, 1, "表达式唯一索引必须在");
        Ok(())
    }

    #[test]
    fn v2_shaped_table_is_refused_even_if_columns_match() -> Result<(), Box<dyn std::error::Error>>
    {
        // C-95-1：v2 的 composition_edge 表体里留着表级 UNIQUE，列数与 v3 一样（13）。
        // 只查列数会放行、再给旧库盖上 user_version=3 —— 那就是拿版本戳撒谎。
        let conn = Connection::open_in_memory()?;
        for ddl in DDL {
            if ddl.contains("composition_edge") {
                continue;
            }
            conn.execute_batch(ddl)?;
        }
        // 把现在的 DDL 就地还原成 v2 形态（把表级 UNIQUE 加回表体）
        let v2 = include_str!("../../schema/composition.sql").replace(
            "FOREIGN KEY (parent_sku)",
            "UNIQUE (parent_sku, child_sku, relation, req_group),\n    FOREIGN KEY (parent_sku)",
        );
        conn.execute_batch(&v2)?;

        match migrate(&conn) {
            Err(DbError::Schema(msg)) => {
                assert!(
                    msg.contains("定义不同 table:composition_edge"),
                    "必须点名是表体定义不同：{msg}"
                );
            }
            other => panic!("v2 形态的库必须被拒开，实际：{other:?}"),
        }
        // 被拒之后不得偷偷写版本戳
        let v: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        assert_eq!(v, 0, "拒开后不得写 user_version");
        Ok(())
    }

    #[test]
    fn leftover_object_from_old_version_is_refused() -> Result<(), Box<dyn std::error::Error>> {
        // 旧版残留的视图 / 索引同样要被形态断言抓住（不是只认表）。
        let conn = Connection::open_in_memory()?;
        for ddl in DDL {
            conn.execute_batch(ddl)?;
        }
        conn.execute_batch("CREATE VIEW IF NOT EXISTS v_leftover_old AS SELECT 1;")?;
        match migrate(&conn) {
            Err(DbError::Schema(msg)) => assert!(
                msg.contains("多出对象 view:v_leftover_old"),
                "须报「多出对象」：{msg}"
            ),
            other => panic!("残留对象必须被拒：{other:?}"),
        }
        Ok(())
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
             ('quote_file','sku','param_field','sku_param','composition_edge','audit_log')",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(n, 6, "六张表都要建出来");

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

    /// C-85-2：空注册表必须在**写入层**被挡，而不是只靠 `import_params` 入口。
    /// 证伪方式：删掉 `import_params` 的入口判断，这条测试仍应绿；
    /// 若哪天它红了，说明护栏又跑回上层了。
    #[test]
    fn upsert_param_refuses_empty_registry_at_write_layer() -> Result<(), Box<dyn std::error::Error>> {
        let db = Db::open_in_memory(&registry())?;
        let conn = db.connection();
        let err = upsert_param(&conn, &base_param(), &SlotRegistry::new())
            .expect_err("空注册表必须拒写，不得放行后再判 E3");
        assert!(
            matches!(err, UpsertError::RegistryEmpty),
            "错误类型要能区分出来（调用方要映射成 REGISTRY_EMPTY），实际 {err:?}"
        );
        let n: i64 = conn.query_row("SELECT count(*) FROM sku_param", [], |r| r.get(0))?;
        assert_eq!(n, 0, "拒写必须是拒写，不能先写一行再报错");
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
    fn legacy_12_column_db_is_refused() -> Result<(), Box<dyn std::error::Error>> {
        // C-85-1 判 (a)：12 列 sku_param 是从未发布过的形态，不为它写 ALTER。
        // 旧行为「补一列就放行」是假升级——列补上了，三条 CHECK 与
        // `ux_sku_param_anchor` 仍然缺，库自称 v2 却拦不住不合规数据。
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
        let err = Db::open(&path, &registry()).expect_err("12 列旧库必须被拒，不得自动补列");
        let msg = format!("{err}");
        assert!(msg.contains("sku_param"), "错误要指名是哪张表：{msg}");
        assert!(msg.contains("13"), "错误要给期望列数：{msg}");
        let _ = std::fs::remove_file(&path);
        Ok(())
    }

    #[test]
    fn opens_old_db_only_after_taking_a_backup() -> Result<(), Box<dyn std::error::Error>> {
        // N-164-4：v3 库升级到当前版本前必须先留下 .bak-v3；内容要真的是升级前的库。
        let path = std::env::temp_dir().join(format!(
            "ictwb-bak-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        {
            let old = Connection::open(&path)?;
            old.execute_batch(DDL.join("\n").as_str())?;
            old.pragma_update(None, "user_version", 3)?;
        }
        let db = Db::open(&path, &registry())?;
        let v: i32 = db
            .connection()
            .query_row("PRAGMA user_version", [], |r| r.get(0))?;
        assert_eq!(v, SCHEMA_VERSION, "前置：升级已发生");

        let bak = path.with_file_name(format!(
            "{}.bak-v3",
            path.file_name().unwrap().to_string_lossy()
        ));
        assert!(bak.exists(), "升级前必须留下 {bak:?}");

        // 备份是升级前的形态：它自己的 user_version 仍是 3。
        let old_copy = Connection::open(&bak)?;
        let bak_v: i32 = old_copy.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        assert_eq!(bak_v, 3, "备份必须是升级前的库，不是升级后的");

        // 同版本再开一次：不得再产生第二份备份，也不得覆盖已有备份。
        let before = std::fs::metadata(&bak)?.modified()?;
        let _ = Db::open(&path, &registry())?;
        assert_eq!(std::fs::metadata(&bak)?.modified()?, before, "已有备份不得被覆盖");

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&bak);
        Ok(())
    }

    #[test]
    fn stale_empty_backup_is_renamed_and_redone() -> Result<(), Box<dyn std::error::Error>> {
        // N-166-2：上一版代码曾留下「版本对、结构完好、内容 0 行」的 .bak-v3。
        // 不覆盖是对的，但「不覆盖」不能等于「不检查」——坏备份改名留证，再重做一份。
        let path = temp_db_path("bak-stale");
        {
            let old = Connection::open(&path)?;
            old.execute_batch(DDL.join("\n").as_str())?;
            old.execute(
                "INSERT INTO quote_file (quote_file_id, brand, file_sha256, column_map_json, row_count)
                 VALUES ('q1', 'X', 'sha1', '{}', 1)",
                [],
            )?;
            old.pragma_update(None, "user_version", 3)?;
        }
        let bak = path.with_file_name(format!(
            "{}.bak-v3",
            path.file_name().unwrap().to_string_lossy()
        ));
        // 造一个空壳：结构齐、版本 3、0 行。
        {
            let fake = Connection::open(&bak)?;
            fake.execute_batch(DDL.join("\n").as_str())?;
            fake.pragma_update(None, "user_version", 3)?;
        }

        let _db = Db::open(&path, &registry())?;

        // 只认**本次**这颗库派生出来的坏备份：原来按「名字里含 bak-stale」全目录数，
        // 上一轮跑剩的残渣会一起数进来（本机攒到 1,400 多个时这条必然红），
        // 于是「有没有改名留证」这件事，测的其实是「临时目录干不干净」。
        let stem = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let bad: Vec<_> = std::fs::read_dir(std::env::temp_dir())?
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| {
                n.starts_with(stem.as_str()) && n.contains(".bak-v3.bad-")
            })
            .collect();
        assert_eq!(bad.len(), 1, "坏备份必须改名留证，而不是被静静沿用：{bad:?}");
        // 自己造的残渣自己带走（临时目录不留过夜）。
        for n in &bad {
            let _ = std::fs::remove_file(std::env::temp_dir().join(n));
        }

        let fresh = Connection::open(&bak)?;
        let rows: i64 = fresh.query_row("SELECT count(*) FROM quote_file", [], |r| r.get(0))?;
        assert_eq!(rows, 1, "重做的备份必须和活库一样新");

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&bak);
        for n in bad {
            let _ = std::fs::remove_file(std::env::temp_dir().join(n));
        }
        Ok(())
    }

    fn temp_db_path(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "ictwb-{tag}-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn backup_includes_rows_still_sitting_in_wal() -> Result<(), Box<dyn std::error::Error>> {
        // N-165-1：库是 WAL，已提交但没回写主文件的事务在 `-wal` 里。
        // 只 fs::copy 主文件会拷到「版本号对、内容空」的备份——它唯一的作用是救场。
        let path = temp_db_path("walbak");
        let writer = {
            let c = Connection::open(&path)?;
            c.pragma_update(None, "journal_mode", "WAL")?;
            // 只用 schema 里已有的表：migrate 会拒绝「多出对象」（指纹比对），
            // 自造表会让这条测试测到别的失败上去。
            c.execute_batch(DDL.join("\n").as_str())?;
            c.pragma_update(None, "user_version", 3)?;
            c.execute_batch(
                "INSERT INTO quote_file (quote_file_id, brand, file_sha256, column_map_json)
                 VALUES ('q1','PM','h1','{}'),('q2','PM','h2','{}'),('q3','PM','h3','{}'),
                        ('q4','PM','h4','{}'),('q5','PM','h5','{}');",
            )?;
            c // 故意不关：已提交事务留在 -wal
        };
        let wal = path.with_file_name(format!(
            "{}-wal",
            path.file_name().unwrap().to_string_lossy()
        ));
        assert!(wal.exists(), "前置：应当有 -wal 残留（否则这条测不到目标路径）");

        let db = Db::open(&path, &registry())?;
        let live: i64 = db
            .connection()
            .query_row("SELECT count(*) FROM quote_file", [], |r| r.get(0))?;
        assert_eq!(live, 5, "前置：活库看得到 5 行");

        let bak = path.with_file_name(format!(
            "{}.bak-v3",
            path.file_name().unwrap().to_string_lossy()
        ));
        let copy = Connection::open(&bak)?;
        let n: i64 = copy.query_row("SELECT count(*) FROM quote_file", [], |r| r.get(0))?;
        assert_eq!(n, 5, "备份必须和活库一样新（-wal 里的已提交行不许丢）");
        let v: i32 = copy.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        assert_eq!(v, 3, "备份仍是升级前的版本");

        drop(copy);
        drop(writer);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&bak);
        Ok(())
    }

    #[test]
    fn backup_refuses_when_another_writer_holds_the_db() -> Result<(), Box<dyn std::error::Error>> {
        // 拿不到一致快照就中止，且**不许留下半成品备份**（N-165-1 / N-165-3）。
        let path = temp_db_path("walbusy");
        let holder = {
            let c = Connection::open(&path)?;
            c.pragma_update(None, "journal_mode", "WAL")?;
            c.execute_batch(DDL.join("\n").as_str())?;
            c.pragma_update(None, "user_version", 3)?;
            c.execute_batch(
                "BEGIN IMMEDIATE;
                 INSERT INTO quote_file (quote_file_id, brand, file_sha256, column_map_json)
                 VALUES ('q1','PM','h1','{}');",
            )?;
            c
        };
        // 实测 `PRAGMA wal_checkpoint(TRUNCATE)` 在「另一连接持有写事务」时返回 busy=1，
        // 所以这里可以严格断言 Err，而不是「两种都行」——那等于不判。
        let err = Db::open(&path, &registry()).expect_err("有其它写事务时必须中止，不得拿半成品升级");
        let msg = format!("{err}");
        assert!(msg.contains("一致快照") || msg.contains("其它进程"), "{msg}");
        assert!(matches!(err, DbError::Backup(_)), "必须是 Backup 变体：{msg}");
        let bak = path.with_file_name(format!(
            "{}.bak-v3",
            path.file_name().unwrap().to_string_lossy()
        ));
        assert!(!bak.exists(), "中止时不得留下半成品备份");
        drop(holder);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&bak);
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

/// 参数注册表整体替换（D-410）：这是**配置镜像**，不是业务数据，所以先清后插、一个事务。
///
/// 为什么不做增删改单条：835 条的来源是「用户表 + 官网层级」的合并结果，
/// 任何一次都是整份重算；单条增删只会让「清单」与「算它的脚本」各说各话。
pub fn replace_param_fields(conn: &Connection, fields: &[ParamField]) -> SqlResult<usize> {
    let tx = conn.unchecked_transaction()?;
    tx.execute("DELETE FROM param_field", [])?;
    {
        let mut st = tx.prepare(
            "INSERT INTO param_field (field_id, target_space_version, nullable, important, label)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        for f in fields {
            st.execute(params![
                f.field_id,
                f.target_space_version,
                f.nullable as i32,
                f.important as i32,
                f.label
            ])?;
        }
    }
    tx.commit()?;
    Ok(fields.len())
}

/// 读回注册表（按 important 降序、field_id 升序，便于人工核对时重要的排在前面）。
pub fn load_param_fields(conn: &Connection) -> SqlResult<Vec<ParamField>> {
    let mut st = conn.prepare(
        "SELECT field_id, target_space_version, nullable, important, label
         FROM param_field ORDER BY important DESC, field_id ASC",
    )?;
    let rows = st.query_map([], |r| {
        Ok(ParamField {
            field_id: r.get(0)?,
            target_space_version: r.get(1)?,
            nullable: r.get::<_, i64>(2)? != 0,
            important: r.get::<_, i64>(3)? != 0,
            label: r.get(4)?,
        })
    })?;
    rows.collect()
}

/// 重要字段条数（验收口径 D-410：应为 835；D-411 明确它不是补参完成度的分母）。
pub fn count_important_fields(conn: &Connection) -> SqlResult<i64> {
    conn.query_row("SELECT count(*) FROM param_field WHERE important = 1", [], |r| r.get(0))
}

/// 解析注册表种子文件（`config/param-field-important.tsv`，D-410 合并结果）。
///
/// 7 列：`field_id / label / target_space_version / nullable / important / source / web_level`。
/// 后两列只用于人工核对来源，不进库；但**要求存在**——少一列就说明文件被改坏了，
/// 那时候宁可报错，也别让「来源不明」的 835 条静默进库。
pub fn parse_param_fields_tsv(text: &str) -> Result<Vec<ParamField>, String> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        if n == 0 || line.trim().is_empty() {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() != 7 {
            return Err(format!("第 {} 行应为 7 列，实际 {} 列", n + 1, cols.len()));
        }
        let v: u32 = cols[2]
            .parse()
            .map_err(|_| format!("第 {} 行 target_space_version 不是整数", n + 1))?;
        let nullable = match cols[3] {
            "0" => false,
            "1" => true,
            x => return Err(format!("第 {} 行 nullable 只能是 0/1（{x}）", n + 1)),
        };
        let important = match cols[4] {
            "0" => false,
            "1" => true,
            x => return Err(format!("第 {} 行 important 只能是 0/1（{x}）", n + 1)),
        };
        if cols[0].is_empty() {
            return Err(format!("第 {} 行 field_id 为空", n + 1));
        }
        out.push(ParamField {
            field_id: cols[0].to_string(),
            target_space_version: v,
            nullable,
            important,
            label: Some(cols[1].to_string()),
        });
    }
    if out.is_empty() {
        return Err("种子文件里没有数据行".to_string());
    }
    Ok(out)
}

/// 补参队列的一行（D-587）。**只放库里的原样值**，不算日期、不判「该不该跑」——
/// 排期口径在 `ictwb_spec_job::retry` / `schedule`，本 crate 只管存取（R-01/R-02 同族：
/// 判定不写进存储层）。`attempts` = 已经做过几次（含首次），`due_on` 是下限不是定时器。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecJobItem {
    pub sku_id: String,
    pub state: String,
    pub fail_reason: Option<String>,
    pub attempts: u32,
    pub first_failed_on: Option<String>,
    pub due_on: Option<String>,
    pub last_attempt_at: Option<String>,
    pub last_error: Option<String>,
    pub note: Option<String>,
}

fn spec_job_from_row(r: &rusqlite::Row<'_>) -> SqlResult<SpecJobItem> {
    Ok(SpecJobItem {
        sku_id: r.get(0)?,
        state: r.get(1)?,
        fail_reason: r.get(2)?,
        attempts: r.get::<_, i64>(3)? as u32,
        first_failed_on: r.get(4)?,
        due_on: r.get(5)?,
        last_attempt_at: r.get(6)?,
        last_error: r.get(7)?,
        note: r.get(8)?,
    })
}

const SPEC_JOB_COLS: &str =
    "sku_id, state, fail_reason, attempts, first_failed_on, due_on, last_attempt_at, last_error, note";

/// 读一行补参队列；没有就是 `None`（不造假行——「没排过」和「排了但到期」是两回事）。
pub fn load_spec_job_item(conn: &Connection, sku: &str) -> SqlResult<Option<SpecJobItem>> {
    let sql = format!("SELECT {SPEC_JOB_COLS} FROM spec_job_item WHERE sku_id = ?1");
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(params![sku])?;
    match rows.next()? {
        Some(r) => Ok(Some(spec_job_from_row(r)?)),
        None => Ok(None),
    }
}

/// 只认 `YYYY-MM-DD`（且月日合法）。**不抛「格式错误」以外的解释**，也不做修正——
/// 猜出来的日期比没有日期更坏：它会让 `due_on <= 今天` 的字符串比较静默算错一天。
fn is_iso_day(v: &str) -> bool {
    let b = v.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let (y, m, d) = match (v[0..4].parse::<i32>(), v[5..7].parse::<u32>(), v[8..10].parse::<u32>()) {
        // 年份收在 1900..=9999（review 371 nit）：`0000-01-01`、`-020-12-12` 也是「10 字符带两个横线」，
        // 放进去会让排期算到史前，且这种行只会被反复选中一次、`record` 后才自愈，不值得留。
        (Ok(y), Ok(m), Ok(d)) if (1900..=9999).contains(&y) => (y, m, d),
        _ => return false,
    };
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let dim = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=dim).contains(&d)
}

/// 整行写入（按 sku_id 覆盖）。`updated_at` 交给 DDL 默认值之外的显式赋值，
/// 让「改没改」在库里有痕：`updated_at = datetime('now')`。
///
/// 日期列在**写入口**校验（round 371，收 review 369 P3-1）：`due_on` 是裸串比较，
/// 一旦落进 `2026/12/12` 或带时刻的写法，该行此后永远不会被 `spec_job_due` 选中，
/// 也不报错——静默卡死比直接失败更危险。这里宁可让写入失败，也不收一个读不出来的日子。
pub fn upsert_spec_job_item(conn: &Connection, it: &SpecJobItem) -> SqlResult<()> {
    for (col, v) in [("due_on", &it.due_on), ("first_failed_on", &it.first_failed_on)] {
        if let Some(v) = v {
            if !is_iso_day(v) {
                return Err(rusqlite::Error::InvalidParameterName(format!(
                    "{col} 必须是 YYYY-MM-DD（收到 {v:?}）：补参排期按字典序比日期，非 ISO 会静默不跑"
                )));
            }
        }
    }
    conn.execute(
        "INSERT INTO spec_job_item
             (sku_id, state, fail_reason, attempts, first_failed_on, due_on,
              last_attempt_at, last_error, note)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT (sku_id) DO UPDATE SET
             state = excluded.state,
             fail_reason = excluded.fail_reason,
             attempts = excluded.attempts,
             first_failed_on = excluded.first_failed_on,
             due_on = excluded.due_on,
             last_attempt_at = excluded.last_attempt_at,
             last_error = excluded.last_error,
             note = excluded.note,
             updated_at = datetime('now')",
        params![
            it.sku_id,
            it.state,
            it.fail_reason,
            it.attempts as i64,
            it.first_failed_on,
            it.due_on,
            it.last_attempt_at,
            it.last_error,
            it.note,
        ],
    )?;
    Ok(())
}

/// 启动续跑要跑的那些行：还欠着（`pending` / `failed`）且 `due_on` 已到（`<= 今天`）。
/// `due_on IS NULL` 的 pending 也收——首次补参刚入队、还没算过日子的行不该被静默漏掉。
/// 排序固定（到期先后，再按 sku_id）：两次启动的跑序必须一样，否则「同一库两次跑出两种顺序」
/// 会让审计与 diff 全是假差异。
pub fn spec_job_due(conn: &Connection, today: &str) -> SqlResult<Vec<SpecJobItem>> {
    let sql = format!(
        "SELECT {SPEC_JOB_COLS} FROM spec_job_item
         WHERE state IN ('pending', 'failed')
           AND (due_on IS NULL OR due_on <= ?1)
         ORDER BY COALESCE(due_on, '') ASC, sku_id ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![today], |r| spec_job_row_owned(r))?;
    rows.collect()
}

/// 产品库要挂「补参失败、转人工」提示的那些行（三次自动尝试用完或确定性失败）。
pub fn spec_job_manual_required(conn: &Connection) -> SqlResult<Vec<SpecJobItem>> {
    let sql = format!(
        "SELECT {SPEC_JOB_COLS} FROM spec_job_item
         WHERE state = 'manual_required' ORDER BY sku_id ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |r| spec_job_row_owned(r))?;
    rows.collect()
}

fn spec_job_row_owned(r: &rusqlite::Row<'_>) -> SqlResult<SpecJobItem> {
    spec_job_from_row(r)
}
