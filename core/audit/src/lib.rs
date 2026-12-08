//! 审计落库（M1）：把 `spec_job::RunReport::audit_row()` 产出的 v=1 行写进 `audit_log`。
//!
//! 边界（D-101 / R-01 / R-02）：本 crate 只做「一行字符串 → 一次 INSERT」，
//! 不判级、不打分、不决定该不该抓。append-only 由库里的触发器兜底（不是靠这里自觉）。
//!
//! 为什么按 ` | ` 解析而不是让调用方传结构体（第 138 轮 X3 / 第 139 轮 Y3）：
//! `audit_row()` 是**已冻结的对外契约**，它有测试盯着格式。如果这里另收一份结构体，
//! 两份定义迟早漂移——审计行说 A、库里存 B，而且没人会发现。解析侧对未知段一律报错，
//! 让「加段忘了升版本」当场炸，而不是静默丢字段。

use rusqlite::{Connection, params};

/// 审计行版本。与 `spec_job::RunReport::audit_row()` 的 `v=` 必须一致。
pub const AUDIT_ROW_VERSION: i64 = 1;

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
}

/// 解析 `v=1 | sku=… | state=… | …` 形式的审计行。
///
/// 严格点（全部 fail-loud，不做「猜一下」）：
/// - 段分隔符固定 ` | `；段内 `key=value` 只按**第一个** `=` 切，值里允许再有 `=`（URL/错误串常见）；
/// - `v` 必须存在且等于 [`AUDIT_ROW_VERSION`]，更高版本报错（旧代码不猜新格式）；
/// - 未知 key / 重复 key / 缺 key 一律报错；
/// - 数字段必须是不带符号的十进制整数；
/// - `-` 视为空值（与 `audit_row()` 的占位一致），但 `sku` / `state` / `params_basis` 不许为空。
pub fn parse_audit_row(row: &str) -> Result<AuditRecord, String> {
    let mut v: Option<i64> = None;
    let mut sku: Option<String> = None;
    let mut state: Option<String> = None;
    let mut fail_reason: Option<String> = None;
    let mut params_basis: Option<String> = None;
    let mut params_written: Option<i64> = None;
    let mut attempts: Option<i64> = None;
    let mut fetch_calls: Option<i64> = None;
    let mut last_error: Option<String> = None;

    for seg in row.split(" | ") {
        let seg = seg.trim();
        if seg.is_empty() {
            return Err(format!("审计行出现空段：`{row}`"));
        }
        let (k, val) = match seg.split_once('=') {
            Some((k, val)) => (k.trim(), val.trim()),
            None => return Err(format!("审计段 `{seg}` 不是 key=value 形式")),
        };
        let once = |slot: &mut Option<String>, name: &str, val: &str| -> Result<(), String> {
            if slot.is_some() {
                return Err(format!("审计段 `{name}` 重复出现"));
            }
            *slot = Some(val.to_string());
            Ok(())
        };
        let num = |name: &str, val: &str| -> Result<i64, String> {
            val.parse::<i64>()
                .map_err(|_| format!("审计段 `{name}` 的值 `{val}` 不是整数"))
        };
        match k {
            "v" => {
                if v.is_some() {
                    return Err("审计段 `v` 重复出现".into());
                }
                let got = num("v", val)?;
                if got != AUDIT_ROW_VERSION {
                    return Err(format!(
                        "审计行版本 v={got} 不是本程序支持的 v={AUDIT_ROW_VERSION}（旧代码不猜新格式）"
                    ));
                }
                v = Some(got);
            }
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
            other => {
                return Err(format!(
                    "审计行出现未知段 `{other}`：加段必须同时升 v 并同步本解析器"
                ))
            }
        }
    }

    let v = v.ok_or_else(|| "审计行缺少版本段 `v=`".to_string())?;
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
             params_written, attempts, fetch_calls, last_error)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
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

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> String {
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
    fn parses_the_frozen_v1_row() {
        let r = parse_audit_row(&row()).unwrap();
        assert_eq!(r.schema_v, 1);
        assert_eq!(r.sku, "PM-0001");
        assert_eq!(r.state, "done");
        assert_eq!(r.fail_reason, None);
        assert_eq!(r.params_basis, "rows_only");
        assert_eq!(r.params_written, 12);
        assert_eq!(r.attempts, 1);
        assert_eq!(r.fetch_calls, 2);
        assert_eq!(r.last_error, None);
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
    fn newer_version_is_rejected() {
        let err = parse_audit_row(&row().replace("v=1", "v=2")).unwrap_err();
        assert!(err.contains("版本"), "更高版本必须拒收：{err}");
    }

    #[test]
    fn duplicate_and_missing_segments_are_rejected() {
        let dup = format!("{} | sku=PM-0002", row());
        assert!(parse_audit_row(&dup).unwrap_err().contains("重复"));
        let missing = "v=1 | sku=PM-0001 | state=done".to_string();
        assert!(parse_audit_row(&missing).unwrap_err().contains("params_basis"));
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
              params_written, attempts, fetch_calls, last_error) \
             VALUES (?1, 1, '2026-12-08 00:00:00', 'PM-0001', 'failed', NULL, 'rows_only', 0, 1, 1, NULL)",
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
