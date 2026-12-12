//! 批次账（`batch_audit`）的库层契约：13 列可读回、`due` 不变量、append-only 三条触发器。

use ictwb_spec_job::batch_audit::{append, BatchAuditRecord};
use rusqlite::Connection;

fn fresh_db() -> Connection {
    let conn = Connection::open_in_memory().expect("内存库");
    conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
    ictwb_db::migrate(&conn).expect("建库");
    conn
}

fn rec(id: &str) -> BatchAuditRecord {
    BatchAuditRecord {
        batch_id: id.to_string(),
        recorded_at: "2026-12-13T02:00:00.000Z".to_string(),
        dump_dir: ".local/spec-dump".to_string(),
        files: 337,
        understood: 336,
        models: 335,
        source: "flag".to_string(),
        reason: None,
        due: 3,
        written: 1,
        params_empty: 1,
        not_found: 1,
        not_fetched: 0,
    }
}

#[test]
fn roundtrip_thirteen_columns() {
    let conn = fresh_db();
    append(&conn, &rec("b1")).expect("写账");
    let row: (String, String, String, i64, i64, i64, String, Option<String>, i64, i64, i64, i64, i64) =
        conn.query_row(
            "SELECT batch_id, recorded_at, dump_dir, files, understood, models, source, reason, \
             due, written, params_empty, not_found, not_fetched FROM batch_audit WHERE batch_id='b1'",
            [],
            |r| {
                Ok((
                    r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?,
                    r.get(7)?, r.get(8)?, r.get(9)?, r.get(10)?, r.get(11)?, r.get(12)?,
                ))
            },
        )
        .expect("读回");
    assert_eq!(row.0, "b1");
    assert_eq!(row.3, 337);
    assert_eq!(row.4, 336);
    assert_eq!(row.5, 335);
    assert_eq!(row.6, "flag");
    assert_eq!(row.8, 3);
    assert_eq!((row.9, row.10, row.11, row.12), (1, 1, 1, 0));
}

#[test]
fn due_must_equal_four_buckets() {
    let conn = fresh_db();
    let mut bad = rec("b2");
    bad.not_fetched = 1; // 1+1+1+1 = 4 ≠ due 3
    let err = append(&conn, &bad).expect_err("统计漏一格必须拒");
    assert!(err.contains("不变量不成立"), "{err}");
    let n: i64 = conn.query_row("SELECT count(*) FROM batch_audit", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 0, "拒掉的行不许半截落库");
    // 库层 CHECK 也能挡（绕过 API 直接 INSERT 的情形）
    let raw = conn.execute(
        "INSERT INTO batch_audit (batch_id, recorded_at, dump_dir, files, understood, models, \
         source, due, written, params_empty, not_found, not_fetched) \
         VALUES ('b3','t','d',1,1,1,'flag',3,1,0,0,0)",
        [],
    );
    assert!(raw.is_err(), "库层 CHECK 必须与 API 同挡");
}

#[test]
fn append_only_rejects_update_delete_replace() {
    let conn = fresh_db();
    append(&conn, &rec("b4")).expect("写账");
    assert!(conn.execute("UPDATE batch_audit SET due=0 WHERE batch_id='b4'", []).is_err(), "UPDATE 必须拒");
    assert!(conn.execute("DELETE FROM batch_audit WHERE batch_id='b4'", []).is_err(), "DELETE 必须拒");
    assert!(conn.execute("INSERT OR REPLACE INTO batch_audit (batch_id, recorded_at, dump_dir, files, understood, models, due, written, params_empty, not_found, not_fetched) VALUES ('b4','t2','d',1,1,1,0,0,0,0,0)", []).is_err(), "REPLACE 覆盖必须拒");
}

#[test]
fn source_enum_and_strict_types_enforced() {
    let conn = fresh_db();
    let mut bad = rec("b6");
    bad.source = "FLAG".into();
    let e = append(&conn, &bad).expect_err("枚举外 source 必须拒");
    assert!(e.contains("source 只能是"), "{e}");
    // STRICT + 枚举：绕过 API 直插也挡（'abc' 进不了 INTEGER；'FLAG' 进不了 CHECK）
    assert!(conn
        .execute(
            "INSERT INTO batch_audit (batch_id, recorded_at, dump_dir, files, understood, models, \
             source, due, written, params_empty, not_found, not_fetched) \
             VALUES ('b7','t','d','abc',1,1,'flag',0,0,0,0,0)",
            []
        )
        .is_err());
    assert!(conn
        .execute(
            "INSERT INTO batch_audit (batch_id, recorded_at, dump_dir, files, understood, models, \
             source, due, written, params_empty, not_found, not_fetched) \
             VALUES ('b8','t','d',1,1,1,'FLAG',0,0,0,0,0)",
            []
        )
        .is_err());
    // 被拒批写 'none' 允许，且查询不必担心 NULL
    let mut none = rec("b9");
    none.source = "none".into();
    append(&conn, &none).expect("none 合法");
    let n: i64 = conn
        .query_row("SELECT count(*) FROM batch_audit WHERE source IS NULL", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0, "被拒写 'none'，表里不许有 NULL source");
}

#[test]
fn empty_id_or_time_rejected() {
    let conn = fresh_db();
    let mut a = rec("  ");
    assert!(append(&conn, &a).is_err());
    a.batch_id = "b5".into();
    a.recorded_at = "".into();
    assert!(append(&conn, &a).is_err());
}
