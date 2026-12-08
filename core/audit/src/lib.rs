//! 审计落库（M1）：把 `spec_job::RunReport::audit_row()` 产出的审计行写进 `audit_log`。
//!
//! 边界（D-101 / R-01 / R-02）：本 crate 只做「一行字符串 → 一次 INSERT」，
//! 不判级、不打分、不决定该不该抓。append-only 由库里的触发器兜底（不是靠这里自觉）。
//!
//! 为什么按 ` | ` 解析而不是让调用方传结构体（第 138 轮 X3 / 第 139 轮 Y3）：
//! `audit_row()` 是**已冻结的对外契约**，它有测试盯着格式。如果这里另收一份结构体，
//! 两份定义迟早漂移——审计行说 A、库里存 B，而且没人会发现。解析侧对未知段一律报错，
//! 让「加段忘了升版本」当场炸，而不是静默丢字段。

use rusqlite::{Connection, params};

/// 当前审计行版本。与 `spec_job::RunReport::audit_row()` 的 `v=` 必须一致。
///
/// v1（9 段，无 `note`）已冻结：历史文本还能读，但新行一律出 v2。
/// v2 = v1 + `note`（第 163 轮 N-163-3：`RunReport.note` 此前从不入行，
/// 审计表只留枚举化的 `fail_reason`，复盘「为什么判成这一态」时缺一层原话）。
pub const AUDIT_ROW_VERSION: i64 = 2;
/// 仍可解析的最旧版本。**真的接在解析上**（`allowed_segments` 用它判下界）。
///
/// 抬它的判据（不是承诺）：`SELECT count(*) FROM audit_log WHERE schema_v < N` 连续为 0，
/// 且 `.local/` 没有该版本的文本归档，即可把下界抬到 N 并删掉对应臂（N-164-1）。
pub const AUDIT_ROW_VERSION_MIN: i64 = 1;

/// 版本 → 合法段集合。表驱动，是为了让 `MIN` / `MAX` 两个常量真的决定行为，
/// 而不是「声明了一个开关、代码里却硬编码 v1/v2」（N-164-1：零影响旋钮）。
const SEGMENTS: &[(i64, &[&str])] = &[
    (
        1,
        &[
            "v", "sku", "state", "fail_reason", "params_basis",
            "params_written", "attempts", "fetch_calls", "last_error",
        ],
    ),
    (
        2,
        &[
            "v", "sku", "state", "fail_reason", "params_basis",
            "params_written", "attempts", "fetch_calls", "last_error", "note",
        ],
    ),
];

/// 按版本取合法段集合。`min` 由调用方传入（生产用 [`AUDIT_ROW_VERSION_MIN`]），
/// 测试可以直接传更大的下界来证明「抬下界会让旧版本被拒」。
fn allowed_segments(v: i64, min: i64) -> Result<&'static [&'static str], String> {
    if v < min {
        return Err(format!(
            "审计行版本 v={v} 低于本程序保留的最旧版本 v={min}（更旧的行不再解析）"
        ));
    }
    match SEGMENTS.iter().find(|(ver, _)| *ver == v) {
        Some((_, segs)) => Ok(segs),
        None => Err(format!(
            "审计行版本 v={v} 不是本程序支持的 v={min}..={AUDIT_ROW_VERSION}（旧代码不猜新格式）"
        )),
    }
}

/// 一行审计的字段集，字段名与 `audit_log` 列一一对应。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditRecord {
    pub schema_v: i64,
    pub sku: String,
    pub state: String,
    pub fail_reason: Option<String>,
    pub params_basis: String,
    pub params_written: i64,
    pub attempts: i64,
    pub fetch_calls: i64,
    pub last_error: Option<String>,
    /// 改判说明（v2 起入行）。v1 行没有这一段，读出来是 `None`。
    pub note: Option<String>,
}

/// 解析 `v=2 | sku=… | state=… | … | note=…` 形式的审计行（v1 旧行仍可读）。
///
/// 严格点（全部 fail-loud，不做「猜一下」）：
/// - 段分隔符固定 ` | `；段内 `key=value` 只按**第一个** `=` 切，值里允许再有 `=`（URL/错误串常见）；
/// - `v` 必须存在且等于 1 或 2；更高版本报错（旧代码不猜新格式）；
/// - 段集合**按版本**校验：v1 只许 9 段，v2 多一个 `note`；未知 key / 重复 key / 缺 key 一律报错；
/// - 数字段必须是不带符号的十进制整数；
/// - `-` 视为空值（与 `audit_row()` 的占位一致），但 `sku` / `state` / `params_basis` 不许为空。
pub fn parse_audit_row(row: &str) -> Result<AuditRecord, String> {
    // 先切段：版本决定「哪些段合法」，所以不能边切边判。
    let mut segs: Vec<(&str, &str)> = Vec::new();
    for seg in row.split(" | ") {
        let seg = seg.trim();
        if seg.is_empty() {
            return Err(format!("审计行出现空段：`{row}`"));
        }
        match seg.split_once('=') {
            Some((k, val)) => segs.push((k.trim(), val.trim())),
            None => return Err(format!("审计段 `{seg}` 不是 key=value 形式")),
        }
    }

    let num = |name: &str, val: &str| -> Result<i64, String> {
        val.parse::<i64>()
            .map_err(|_| format!("审计段 `{name}` 的值 `{val}` 不是整数"))
    };

    let mut v: Option<i64> = None;
    for (k, val) in &segs {
        if *k == "v" {
            if v.is_some() {
                return Err("审计段 `v` 重复出现".into());
            }
            v = Some(num("v", val)?);
        }
    }
    let v = v.ok_or_else(|| "审计行缺少版本段 `v=`".to_string())?;
    let allowed = allowed_segments(v, AUDIT_ROW_VERSION_MIN)?;

    let mut sku: Option<String> = None;
    let mut state: Option<String> = None;
    let mut fail_reason: Option<String> = None;
    let mut params_basis: Option<String> = None;
    let mut params_written: Option<i64> = None;
    let mut attempts: Option<i64> = None;
    let mut fetch_calls: Option<i64> = None;
    let mut last_error: Option<String> = None;
    let mut note: Option<String> = None;

    for (k, val) in &segs {
        if !allowed.contains(k) {
            return Err(format!(
                "审计行(第 v={v})出现未知段 `{k}`：加段必须同时升 v 并同步本解析器"
            ));
        }
        let once = |slot: &mut Option<String>, name: &str, val: &str| -> Result<(), String> {
            if slot.is_some() {
                return Err(format!("审计段 `{name}` 重复出现"));
            }
            *slot = Some(val.to_string());
            Ok(())
        };
        match *k {
            "v" => {} // 上面已取
            "sku" => once(&mut sku, "sku", val)?,
            "state" => once(&mut state, "state", val)?,
            "fail_reason" => once(&mut fail_reason, "fail_reason", val)?,
            "params_basis" => once(&mut params_basis, "params_basis", val)?,
            "params_written" => {
                if params_written.is_some() {
                    return Err("审计段 `params_written` 重复出现".into());
                }
                params_written = Some(num("params_written", val)?);
            }
            "attempts" => {
                if attempts.is_some() {
                    return Err("审计段 `attempts` 重复出现".into());
                }
                attempts = Some(num("attempts", val)?);
            }
            "fetch_calls" => {
                if fetch_calls.is_some() {
                    return Err("审计段 `fetch_calls` 重复出现".into());
                }
                fetch_calls = Some(num("fetch_calls", val)?);
            }
            "last_error" => once(&mut last_error, "last_error", val)?,
            "note" => once(&mut note, "note", val)?,
            _ => unreachable!("allowed 已覆盖"),
        }
    }

    // 段必须齐全：可选段的值可以是 `-`，但**段本身必须出现**。
    // 只查「必需段」不够——生产方哪天把 note 段整个删掉而版本号还是 2，
    // 解析会静默补 None，和 N-163-3 修掉的那个 bug 长得一模一样（N-164-2）。
    for k in allowed {
        if !segs.iter().any(|(kk, _)| kk == k) {
            return Err(format!(
                "审计行(v={v})缺少段 `{k}`：可选段的值可以是 `-`，但段本身必须出现（缺段=格式漂移，不许静默补 None）"
            ));
        }
    }

    let required = |slot: Option<String>, name: &str| -> Result<String, String> {
        match slot {
            Some(s) if !s.is_empty() && s != "-" => Ok(s),
            _ => Err(format!("审计段 `{name}` 缺失或为空")),
        }
    };
    let dash = |slot: Option<String>| -> Option<String> {
        match slot {
            Some(s) if s == "-" || s.is_empty() => None,
            other => other,
        }
    };
    let sku = required(sku, "sku")?;
    let state = required(state, "state")?;
    let params_basis = required(params_basis, "params_basis")?;
    let params_written = params_written.ok_or_else(|| "审计行缺少 `params_written`".to_string())?;
    let attempts = attempts.ok_or_else(|| "审计行缺少 `attempts`".to_string())?;
    let fetch_calls = fetch_calls.ok_or_else(|| "审计行缺少 `fetch_calls`".to_string())?;
    if params_written < 0 || attempts < 0 || fetch_calls < 0 {
        return Err("审计行的计数字段不得为负".into());
    }

    Ok(AuditRecord {
        schema_v: v,
        sku,
        state,
        fail_reason: dash(fail_reason),
        params_basis,
        params_written,
        attempts,
        fetch_calls,
        last_error: dash(last_error),
        note: dash(note),
    })
}

/// 追加一行审计，返回 `audit_id`。
///
/// 只 INSERT，不读历史、不更新、不删除；`audit_log` 的两条触发器会把任何 UPDATE/DELETE
/// 直接 ABORT（append-only 的保证在库里，不在这段代码里）。
pub fn append_audit(conn: &Connection, rec: &AuditRecord) -> Result<i64, String> {
    conn.execute(
        "INSERT INTO audit_log
            (schema_v, sku, state, fail_reason, params_basis,
             params_written, attempts, fetch_calls, last_error, note)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            rec.schema_v,
            rec.sku,
            rec.state,
            rec.fail_reason,
            rec.params_basis,
            rec.params_written,
            rec.attempts,
            rec.fetch_calls,
            rec.last_error,
            rec.note,
        ],
    )
    .map_err(|e| format!("audit_log 写入失败：{e}"))?;
    Ok(conn.last_insert_rowid())
}

/// 字符串直通：解析 + 追加。解析失败即整体失败，不写半行。
pub fn append_audit_row(conn: &Connection, row: &str) -> Result<i64, String> {
    let rec = parse_audit_row(row)?;
    append_audit(conn, &rec)
}

/// 把任务队列里「欠着的审计行」逐条落库，**落一条才销一条账**。
///
/// 顺序是有意的（N-167-2 / N-168-6）：先 `append_audit_row` 成功，再 `mark_audit_emitted`。
/// 反过来写，一旦库写失败，那条审计就永久消失、而状态显示「已记账」——这正是本项目
/// 反复防的那类「看起来有」。中途失败时：已写的已销账，没写的不销，重跑只会补剩下的。
pub fn flush_pending_audit(
    conn: &Connection,
    job: &mut ictwb_spec_job::Job,
) -> Result<usize, String> {
    let rows = job.pending_audit_rows();
    let mut written = 0;
    for (idx, row) in rows {
        append_audit_row(conn, &row)?;
        job.mark_audit_emitted(idx);
        written += 1;
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> String {
        format!(
            "v=2 | sku=PM-0001 | state=done | fail_reason=- | params_basis=rows_only \
             | params_written=12 | attempts=1 | fetch_calls=2 | last_error=- | note=-"
        )
    }

    /// v1 旧行（9 段、无 `note`）：历史文本还会被回放，必须继续可读。
    fn legacy_v1_row() -> String {
        "v=1 | sku=PM-0001 | state=done | fail_reason=- | params_basis=rows_only \
         | params_written=12 | attempts=1 | fetch_calls=2 | last_error=-"
            .to_string()
    }

    fn mem() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("../../schema/sql/audit_log.sql"))
            .unwrap();
        conn
    }

    #[test]
    fn parses_the_current_v2_row() {
        let r = parse_audit_row(&row()).unwrap();
        assert_eq!(r.schema_v, 2);
        assert_eq!(r.sku, "PM-0001");
        assert_eq!(r.state, "done");
        assert_eq!(r.fail_reason, None);
        assert_eq!(r.params_basis, "rows_only");
        assert_eq!(r.params_written, 12);
        assert_eq!(r.attempts, 1);
        assert_eq!(r.fetch_calls, 2);
        assert_eq!(r.last_error, None);
        assert_eq!(r.note, None);
    }

    #[test]
    fn legacy_v1_row_still_parses_without_note() {
        let r = parse_audit_row(&legacy_v1_row()).unwrap();
        assert_eq!(r.schema_v, 1);
        assert_eq!(r.note, None, "v1 没有 note 段，只能读成 None，不能编一个");
        assert_eq!(r.params_written, 12);
    }

    #[test]
    fn note_carries_the_reason_in_v2() {
        let r = parse_audit_row(&row().replace("note=-", "note=参数表里没有有值的行")).unwrap();
        assert_eq!(r.note.as_deref(), Some("参数表里没有有值的行"));
    }

    #[test]
    fn note_is_only_allowed_from_v2_on() {
        // v1 行里塞 note 段 = 用旧版本号写新格式，必须拒（否则「加段不升 v」会溜进来）。
        let err = parse_audit_row(&format!("{} | note=x", legacy_v1_row())).unwrap_err();
        assert!(err.contains("未知段"), "v1 不得带 note：{err}");
    }

    #[test]
    fn keeps_equals_signs_inside_values() {
        let r = parse_audit_row(&row().replace("last_error=-", "last_error=HTTP 500 ?a=b")).unwrap();
        assert_eq!(r.last_error.as_deref(), Some("HTTP 500 ?a=b"));
    }

    #[test]
    fn unknown_segment_is_rejected_not_ignored() {
        let err = parse_audit_row(&format!("{} | new_field=x", row())).unwrap_err();
        assert!(err.contains("未知段"), "未知段必须拒收：{err}");
    }

    #[test]
    fn min_version_constant_is_wired_not_decorative() {
        // N-164-1：`AUDIT_ROW_VERSION_MIN` 必须真的决定下界。
        // 传 min=2 时 v1 必须被拒；若仍 Ok，说明常量只是摆设。
        assert!(allowed_segments(1, 2).is_err(), "抬下界后 v1 必须被拒");
        assert!(allowed_segments(2, 2).is_ok());
        assert!(allowed_segments(1, AUDIT_ROW_VERSION_MIN).is_ok(), "默认下界仍保留 v1");
        let err = allowed_segments(0, 1).unwrap_err();
        assert!(err.contains("最旧版本"), "{err}");
    }

    #[test]
    fn newer_version_is_rejected() {
        let err = parse_audit_row(&row().replace("v=2", "v=3")).unwrap_err();
        assert!(err.contains("版本"), "更高版本必须拒收：{err}");
    }

    #[test]
    fn duplicate_and_missing_segments_are_rejected() {
        let dup = format!("{} | sku=PM-0002", row());
        assert!(parse_audit_row(&dup).unwrap_err().contains("重复"));
        let missing = "v=2 | sku=PM-0001 | state=done".to_string();
        let err = parse_audit_row(&missing).unwrap_err();
        assert!(err.contains("缺少段"), "缺段必须点名：{err}");

        // 缺「可选段」也必须报：值可以是 `-`，但段本身不许消失（N-164-2）。
        let no_note = row().replace(" | note=-", "");
        let err = parse_audit_row(&no_note).unwrap_err();
        assert!(err.contains("缺少段 `note`"), "缺 note 段不得静默补 None：{err}");
    }

    #[test]
    fn non_integer_counter_is_rejected() {
        let bad = row().replace("attempts=1", "attempts=one");
        assert!(parse_audit_row(&bad).unwrap_err().contains("不是整数"));
    }

    #[test]
    fn append_then_update_delete_and_replace_are_aborted() {
        let conn = mem();
        let id = append_audit_row(&conn, &row()).unwrap();
        assert!(id > 0);
        let n: i64 = conn
            .query_row("SELECT count(*) FROM audit_log", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);

        let upd = conn.execute("UPDATE audit_log SET state='failed' WHERE audit_id=?1", params![id]);
        assert!(upd.is_err(), "audit_log 必须拒绝 UPDATE");
        let del = conn.execute("DELETE FROM audit_log WHERE audit_id=?1", params![id]);
        assert!(del.is_err(), "audit_log 必须拒绝 DELETE");

        // REPLACE 冲突解决默认不走 DELETE 触发器（recursive_triggers=0 时隐式删除静默进行），
        // 所以单独一条审计触发器挡「同 id 覆盖」。
        let rep = conn.execute(
            "INSERT OR REPLACE INTO audit_log \
             (audit_id, schema_v, recorded_at, sku, state, fail_reason, params_basis, \
              params_written, attempts, fetch_calls, last_error, note) \
             VALUES (?1, 2, '2026-12-08 00:00:00', 'PM-0001', 'failed', NULL, 'rows_only', 0, 1, 1, NULL, NULL)",
            params![id],
        );
        assert!(rep.is_err(), "audit_log 必须拒绝 INSERT OR REPLACE 覆盖历史行");

        let state: String = conn
            .query_row("SELECT state FROM audit_log WHERE audit_id=?1", params![id], |r| r.get(0))
            .unwrap();
        assert_eq!(state, "done", "历史行不得被改动");
    }

    #[test]
    fn replace_guard_does_not_block_normal_appends() {
        // 守卫写成 `WHEN NEW.audit_id IS NOT NULL` 会把所有正常插入挡掉（BEFORE INSERT 里
        // SQLite 已把 rowid 填进 NEW.audit_id）。这里固定「只挡已存在 id」这一语义。
        let conn = mem();
        let a = append_audit_row(&conn, &row()).unwrap();
        let b = append_audit_row(&conn, &row()).unwrap();
        assert!(b > a, "正常追加必须继续可用，且 id 递增");
        let n: i64 = conn
            .query_row("SELECT count(*) FROM audit_log", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2);
        let states: Vec<String> = {
            let mut st = conn.prepare("SELECT state FROM audit_log ORDER BY audit_id").unwrap();
            st.query_map([], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect()
        };
        assert_eq!(states, vec!["done".to_string(), "done".to_string()]);
    }
}

/// 每个型号的**最新一条**审计结论（D-412 的消费口径）。
///
/// 为什么需要它：B 案把「一行 = 一个型号的最终结论」写死了，但 append-only 表
/// 在「失败→落库→重试→再落库」之后物理上会有两行，两行都曾是当时的最终结论。
/// 直查 `SELECT * FROM audit_log` 会拿到历史行，读的人若按行数统计就会重复计入。
/// 所以取「最新」这件事必须有落点，不能只写在文档里让人自己记得。
///
/// 返回 `(sku, audit_id, state, fail_reason, note)`，按 sku 升序。
///
/// **前提假定（R2，2026-12-09 T12 裁定须写死）**：本查询用 `MAX(audit_id)` 当「最后结论」。
/// 这成立的前提是——单机单进程、`audit_log` 只有一个写者，所以自增 id 序 = 判定顺序。
/// 将来若允许多进程写同一库，id 序不再等于判定序，必须改成 `(recorded_at, audit_id)` 复合序。
/// 这个假定不写成代码断言（它取决于部署形态，不是数据不变量），但必须写在这里，不能只留在人脑里。
///
/// 为什么带 `fail_reason`（N-171-2）：只回 `state=failed` 分不出 timeout / rate_limited，
/// 消费方还得按 `audit_id` 再查一次；把原因带上，一次查询就能判事。
pub fn latest_per_sku(
    conn: &Connection,
) -> Result<Vec<(String, i64, String, Option<String>, Option<String>)>, String> {
    let mut st = conn
        .prepare(
            "SELECT a.sku, a.audit_id, a.state, a.fail_reason, a.note
             FROM audit_log a
             JOIN (SELECT sku, MAX(audit_id) AS mx FROM audit_log GROUP BY sku) m
               ON a.sku = m.sku AND a.audit_id = m.mx
             ORDER BY a.sku",
        )
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
        .map_err(|e| e.to_string())?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())
}
