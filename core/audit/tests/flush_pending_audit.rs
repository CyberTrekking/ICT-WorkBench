//! 欠账落库的胶水（N-168-6）：`pending_audit_rows()` → 写库成功 → 才销账。
//!
//! 这条测试要咬住的正是「看起来记了账」：先落库、后销账；库写失败时账必须还在。

use ictwb_audit::flush_pending_audit;
use ictwb_fetch::{FetchOutcome, Fetcher, SpecRequest};
use ictwb_spec_job::{Job, State};

struct Ok2;
impl Fetcher for Ok2 {
    fn fetch_once(&mut self, _req: &SpecRequest) -> FetchOutcome {
        FetchOutcome::Fetched {
            raw: r#"{"code":0,"data":{"specItems":[{"spec1":"a","val":"1"},{"spec1":"b","val":"2"}]}}"#
                .into(),
            requested_url: "https://x.invalid".into(),
            fetched_at: "2026-12-08T00:00:00Z".into(),
        }
    }
}

fn run_all(job: &mut Job) {
    let mut f = Ok2;
    while job.run_pending(&mut f, "https://x.invalid").is_some() {}
}

fn audit_rows(db: &ictwb_db::Db) -> i64 {
    db.connection()
        .query_row("SELECT count(*) FROM audit_log", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn flush_writes_then_marks_and_never_duplicates() {
    let db = ictwb_db::Db::open_in_memory(&ictwb_schema::SlotRegistry::new()).unwrap();
    let mut job = Job::new(&["A", "B", "C"], 2);
    run_all(&mut job);

    assert_eq!(audit_rows(&db), 0, "前置：还没落库");
    assert_eq!(job.pending_audit().len(), 3, "前置：三项都欠审计");

    assert_eq!(flush_pending_audit(db.connection(), &mut job).unwrap(), 3);
    assert_eq!(audit_rows(&db), 3, "库里必须真有三行");
    assert!(job.pending_audit().is_empty(), "落完就该销账");

    // 再冲一次：一行都不许多写（重复补账会把「一条记录」变成两条）。
    assert_eq!(flush_pending_audit(db.connection(), &mut job).unwrap(), 0);
    assert_eq!(audit_rows(&db), 3);

    // 库里的 sku 集合与内存里的一致。
    let mut skus: Vec<String> = db
        .connection()
        .prepare("SELECT sku FROM audit_log ORDER BY sku")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(|x| x.unwrap())
        .collect();
    skus.sort();
    assert_eq!(skus, vec!["A".to_string(), "B".to_string(), "C".to_string()]);
    assert_eq!(job.count(State::Done), 3);
}

#[test]
fn failed_write_keeps_the_debt() {
    let db = ictwb_db::Db::open_in_memory(&ictwb_schema::SlotRegistry::new()).unwrap();
    let mut job = Job::new(&["A", "B"], 2);
    run_all(&mut job);

    // 只读连接模拟「库写不进去」（磁盘满 / 锁 / 权限都长这样），不用动表结构。
    db.connection().pragma_update(None, "query_only", true).unwrap();
    let err = flush_pending_audit(db.connection(), &mut job).unwrap_err();
    assert!(!err.is_empty(), "失败要有原因");
    assert_eq!(job.pending_audit().len(), 2, "写失败时一条账都不许销");
    assert_eq!(audit_rows(&db), 0);

    // 恢复可写后重跑：必须把两条都补上（证明上面的失败没丢账）。
    db.connection().pragma_update(None, "query_only", false).unwrap();
    assert_eq!(flush_pending_audit(db.connection(), &mut job).unwrap(), 2);
    assert_eq!(audit_rows(&db), 2);
    assert!(job.pending_audit().is_empty());
}

#[test]
fn rebuilt_rows_say_they_are_rebuilt() {
    // 崩溃恢复补出来的行必须自报身份，否则读者会把 `note=-` 理解成「当时无需说明」。
    let db = ictwb_db::Db::open_in_memory(&ictwb_schema::SlotRegistry::new()).unwrap();
    let mut job = Job::new(&["A"], 2);
    run_all(&mut job);
    flush_pending_audit(db.connection(), &mut job).unwrap();
    let note: String = db
        .connection()
        .query_row("SELECT note FROM audit_log WHERE sku = 'A'", [], |r| r.get(0))
        .unwrap();
    assert!(note.contains("崩溃恢复补记"), "补账行要自报身份：{note}");
}
