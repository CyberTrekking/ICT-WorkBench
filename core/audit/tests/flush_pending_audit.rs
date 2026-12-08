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

/// 时间戳为空 → 会被改判并写上「为什么」的原话（NOTE_TIMESTAMP_EMPTY）。
struct NoTimestamp;
impl Fetcher for NoTimestamp {
    fn fetch_once(&mut self, _req: &SpecRequest) -> FetchOutcome {
        FetchOutcome::Fetched {
            raw: r#"{"code":0,"data":{"specItems":[{"spec1":"a","val":"1"}]}}"#.into(),
            requested_url: "https://x.invalid".into(),
            fetched_at: String::new(),
        }
    }
}

#[test]
fn normal_path_flush_keeps_the_real_note() {
    // N-169-1（T12 P4 的可证伪预测）：正常路径（没有崩溃）经 flush 落库的行，
    // `note` 必须是**现场那句原话**，不许被「崩溃恢复补记」盖掉。
    let db = ictwb_db::Db::open_in_memory(&ictwb_schema::SlotRegistry::new()).unwrap();
    let mut job = Job::new(&["A"], 2);
    let mut f = NoTimestamp;
    let rep = job.run_pending(&mut f, "https://x.invalid").expect("A 应被调度");
    let live_note = rep.note.clone().expect("空时间戳必须带一句说明");
    assert!(live_note.contains("时间戳为空"), "前置：现场确实有话要说：{live_note}");

    flush_pending_audit(db.connection(), &mut job).unwrap();
    let note: String = db
        .connection()
        .query_row("SELECT note FROM audit_log WHERE sku = 'A'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(note, live_note, "落库的 note 必须与现场一字不差");
    assert!(!note.contains("崩溃恢复补记"), "正常路径不许自称崩溃补记：{note}");
}

#[test]
fn silent_item_stores_no_note_instead_of_a_fake_one() {
    // 另一头：现场确实无话可说时，库里就写 NULL（读出来是 `-`），
    // 而不是贴一句「未随快照保存」——那是给没发生的事编理由。
    let db = ictwb_db::Db::open_in_memory(&ictwb_schema::SlotRegistry::new()).unwrap();
    let mut job = Job::new(&["A"], 2);
    run_all(&mut job);
    flush_pending_audit(db.connection(), &mut job).unwrap();
    let note: Option<String> = db
        .connection()
        .query_row("SELECT note FROM audit_log WHERE sku = 'A'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(note, None, "无话可说就是 NULL，不许编");
}

#[test]
fn crash_then_resume_then_flush_writes_exactly_the_debt() {
    // N-169-3 的等价端到端：跑一项 → 快照（模拟进程在这里被杀）→ 换进程 restore
    // → 补账落库 → 断言「库里行数 == 内存账 == 欠账数」。
    // 真 SIGKILL 只多验一件事（快照是否落盘），那件事已有 kill9.rs 覆盖；
    // 这里要验的是「恢复之后补出来的行数对不对」。
    let db = ictwb_db::Db::open_in_memory(&ictwb_schema::SlotRegistry::new()).unwrap();
    let mut job = Job::new(&["A", "B", "C"], 2);
    let mut f = Ok2;
    let _ = job.run_pending(&mut f, "https://x.invalid"); // A 落结果，未落审计
    let snap = job.snapshot();
    drop(job);

    let mut job = Job::restore(&snap).expect("快照必须能恢复");
    assert_eq!(job.pending_audit().len(), 1, "恢复后知道自己还欠一条");
    assert_eq!(job.total_fetch_calls(), 1, "已完成的项不得重抓");

    let n = flush_pending_audit(db.connection(), &mut job).unwrap();
    assert_eq!(n, 1);
    assert_eq!(audit_rows(&db), 1, "库里必须真的有一行");
    assert!(job.pending_audit().is_empty(), "补完就销账");
    // 接着跑完剩下两项，最终库行数应等于三项各一条。
    run_all(&mut job);
    assert_eq!(flush_pending_audit(db.connection(), &mut job).unwrap(), 2);
    assert_eq!(audit_rows(&db), 3);
    assert_eq!(job.pending_audit().len(), 0);
}

#[test]
fn latest_per_sku_collapses_retries() {
    // D-412 的落点：同一型号「失败落库 → 人工重试 → 成功落库」后物理上两行，
    // 消费侧取最新只能拿到一行，且是最后一次的结论。
    let db = ictwb_db::Db::open_in_memory(&ictwb_schema::SlotRegistry::new()).unwrap();
    let mut job = Job::new(&["A"], 2);

    struct Timeout;
    impl Fetcher for Timeout {
        fn fetch_once(&mut self, _req: &SpecRequest) -> FetchOutcome {
            FetchOutcome::Timeout { ms: 5 }
        }
    }
    let mut t = Timeout;
    let _ = job.run_pending(&mut t, "https://x.invalid");
    flush_pending_audit(db.connection(), &mut job).unwrap();
    assert_eq!(audit_rows(&db), 1, "第一行：失败结论");

    assert!(job.manual_retry("A"));
    let mut ok = Ok2;
    let _ = job.run_pending(&mut ok, "https://x.invalid");
    flush_pending_audit(db.connection(), &mut job).unwrap();
    assert_eq!(audit_rows(&db), 2, "两行都是各自时刻的最终结论（append-only 不改不删）");

    let latest = ictwb_audit::latest_per_sku(db.connection()).unwrap();
    assert_eq!(latest.len(), 1, "按型号取最新只能剩一条");
    assert_eq!(latest[0].0, "A");
    assert_eq!(latest[0].2, "done", "最新结论应是最后一次的成功");
    assert_eq!(latest[0].3, None, "成功结论没有失败原因");
    // N-171-2：失败结论必须自带原因，不必再按 audit_id 回查一次。
    let failed_only = {
        let db2 = ictwb_db::Db::open_in_memory(&ictwb_schema::SlotRegistry::new()).unwrap();
        let mut j = Job::new(&["A"], 2);
        let mut t2 = Timeout;
        let _ = j.run_pending(&mut t2, "https://x.invalid");
        flush_pending_audit(db2.connection(), &mut j).unwrap();
        ictwb_audit::latest_per_sku(db2.connection()).unwrap()
    };
    assert_eq!(failed_only[0].3.as_deref(), Some("timeout"), "失败原因要带上");
}
