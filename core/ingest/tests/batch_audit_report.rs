//! 批次账两处落必须逐字段相等（review 383 §3②）：`--report` 里的 `batch_audit`
//! 与库表 `batch_audit` 那一行同源，任何一边单独再统计都会早晚打架。

use std::path::{Path, PathBuf};
use std::process::Command;

use rusqlite::Connection;

const REGISTRY: &str = "core/registry/slot-registry.yaml";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn report_batch_audit_equals_db_row_field_by_field() {
    let root = repo_root();
    let tmp = std::env::temp_dir().join(format!("ictwb-ba-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(tmp.join("dump")).unwrap();
    let db = tmp.join("t.db");

    // 一行到期型号 + 一份能让它写进参数的 dump，保证四个去向里至少有两个非零
    {
        let conn = Connection::open(&db).unwrap();
        ictwb_db::migrate(&conn).unwrap();
        conn.execute(
            "INSERT INTO quote_file (quote_file_id, brand, file_sha256, column_map_json)
             VALUES ('qf1','neutral','s1','{}')",
            [],
        )
        .unwrap();
        for sku in ["MODEL-0273", "MODEL-0283"] {
            conn.execute(
                "INSERT INTO sku (sku_id, brand, role, price, quote_file_id)
                 VALUES (?1,'neutral','finished',100,'qf1')",
                [sku],
            )
            .unwrap();
        }
        let today = ictwb_spec_job::schedule::today(&conn).unwrap();
        ictwb_spec_job::schedule::enqueue(&conn, "MODEL-0273", &today).unwrap();
        ictwb_spec_job::schedule::enqueue(&conn, "MODEL-0283", &today).unwrap();
    }
    std::fs::write(
        tmp.join("dump/MODEL-0273.json"),
        r#"{"data":{"specItems":[{"title":"千兆电口","val":"24"}]}}"#,
    )
    .unwrap();

    let report = tmp.join("r.json");
    let out = Command::new(env!("CARGO_BIN_EXE_import_spec_dump"))
        .current_dir(&root)
        .args([
            "--db",
            db.to_str().unwrap(),
            "--dump",
            tmp.join("dump").to_str().unwrap(),
            "--report",
            report.to_str().unwrap(),
            "--complete",
            "--expect",
            "1",
        ])
        .output()
        .expect("跑 bin");
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert!(
        !String::from_utf8_lossy(&out.stderr).contains("不按全量"),
        "干净批不许被拒：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = REGISTRY;

    let text = std::fs::read_to_string(&report).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let ra = &v["batch_audit"];
    let conn = Connection::open(&db).unwrap();
    let row: (String, String, String, i64, i64, i64, String, Option<String>, i64, i64, i64, i64, i64) =
        conn.query_row(
            "SELECT batch_id, recorded_at, dump_dir, files, understood, models, source, reason, \
             due, written, params_empty, not_found, not_fetched FROM batch_audit",
            [],
            |r| {
                Ok((
                    r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?,
                    r.get(7)?, r.get(8)?, r.get(9)?, r.get(10)?, r.get(11)?, r.get(12)?,
                ))
            },
        )
        .expect("批次账应有一行");

    assert_eq!(ra["batch_id"].as_str().unwrap(), row.0);
    // batch_id 与 recorded_at 同源（review 385 §3③：不许再出现同 id 两个日期）
    assert_eq!(ra["batch_id"], ra["recorded_at"]);
    assert_eq!(ra["recorded_at"].as_str().unwrap(), row.1);
    assert_eq!(ra["dump_dir"].as_str().unwrap(), row.2);
    assert_eq!(ra["files"].as_u64().unwrap() as i64, row.3);
    assert_eq!(ra["understood"].as_u64().unwrap() as i64, row.4);
    assert_eq!(ra["models"].as_u64().unwrap() as i64, row.5);
    assert_eq!(ra["source"].as_str().unwrap(), row.6);
    assert_eq!(ra["reason"].as_str(), row.7.as_deref());
    assert_eq!(ra["due"].as_u64().unwrap() as i64, row.8);
    assert_eq!(ra["written"].as_u64().unwrap() as i64, row.9);
    assert_eq!(ra["params_empty"].as_u64().unwrap() as i64, row.10);
    assert_eq!(ra["not_found"].as_u64().unwrap() as i64, row.11);
    assert_eq!(ra["not_fetched"].as_u64().unwrap() as i64, row.12);

    // 这组数据的语义：MODEL-0273 写了参数（written=1），MODEL-0283 在声明全量的批次里缺席（not_found=1）
    assert_eq!(
        (row.8, row.9, row.11),
        (2, 1, 1),
        "到期 2、写入 1、官网没有 1：due={} written={} not_found={}",
        row.8,
        row.9,
        row.11
    );
    assert_eq!(row.6, "flag");
    let _ = std::fs::remove_dir_all(&tmp);
}
