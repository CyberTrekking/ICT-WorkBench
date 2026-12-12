//! D-587 接线（库表 + 排期）的机检：日期算术、三脚排期、顺延、确定性失败。
//!
//! 这些用例全部走**真库**（内存 SQLite + 真 `migrate`），不是桩：
//! 桩能过、真库过的概率不高——`due_on` 是 TEXT、`state` 有 CHECK、外键引用 `sku`，
//! 任何一处对不上，桩都不会告诉你。

use ictwb_db::{SpecJobItem, load_spec_job_item, migrate, upsert_spec_job_item};
use ictwb_spec_job::schedule::{self, AttemptResult};
use ictwb_spec_job::{FailReason, State};
use rusqlite::Connection;

fn fresh_db() -> Connection {
    let conn = Connection::open_in_memory().expect("内存库");
    conn.pragma_update(None, "foreign_keys", "ON").expect("外键");
    migrate(&conn).expect("迁移");
    conn.execute(
        "INSERT INTO quote_file (quote_file_id, brand, file_sha256, column_map_json, row_count)
         VALUES ('qf1', 'neutral', 'sha1', '{}', 1)",
        [],
    )
    .expect("报价单");
    for sku in ["MODEL-0273", "MODEL-0283", "MODEL-0288"] {
        conn.execute(
            "INSERT INTO sku (sku_id, brand, role, price, quote_file_id)
             VALUES (?1, 'neutral', 'finished', 100, 'qf1')",
            [sku],
        )
        .expect("sku");
    }
    conn
}

#[test]
fn today_is_a_valid_iso_day() {
    let conn = fresh_db();
    let t = schedule::today(&conn).expect("今天");
    assert_eq!(t.len(), 10, "必须是 YYYY-MM-DD");
    assert!(schedule::day_number(&t).is_some(), "today() 自己产出的日子必须能被 day_number 认");
}

#[test]
fn date_math_crosses_month_and_leap_year() {
    assert_eq!(schedule::add_days("2026-12-12", 1).as_deref(), Some("2026-12-13"));
    assert_eq!(schedule::add_days("2026-12-31", 1).as_deref(), Some("2027-01-01"));
    // 2028 是闰年：2/28 +1 必须落在 2/29，不是 3/1
    assert_eq!(schedule::add_days("2028-02-28", 1).as_deref(), Some("2028-02-29"));
    assert_eq!(schedule::add_days("2027-02-28", 1).as_deref(), Some("2027-03-01"));
    assert_eq!(schedule::add_days("2026-03-01", -1).as_deref(), Some("2026-02-28"));
    assert_eq!(schedule::add_days("2026-03-01", 0).as_deref(), Some("2026-03-01"));
    // 非法日期一律拒答，不猜
    assert_eq!(schedule::add_days("2026-13-01", 1), None);
    assert_eq!(schedule::add_days("2026-02-30", 1), None);
    assert_eq!(schedule::add_days("2026-2-3", 1), None);
    assert_eq!(schedule::add_days("", 1), None);
}

#[test]
fn three_attempts_land_on_day0_day1_day3_then_manual() {
    let conn = fresh_db();
    schedule::enqueue(&conn, "MODEL-0273", "2026-12-12").expect("入队");

    // 当天：入队即到期，启动就该跑
    assert_eq!(schedule::at_startup(&conn, "2026-12-12").unwrap(), vec!["MODEL-0273".to_string()]);

    // 第一次失败（超时）→ 次日再试
    let it = schedule::record(&conn, "MODEL-0273", "2026-12-12", AttemptResult::Failed(FailReason::Timeout)).unwrap();
    assert_eq!(it.state, State::Failed.as_str());
    assert_eq!(it.attempts, 1);
    assert_eq!(it.first_failed_on.as_deref(), Some("2026-12-12"));
    assert_eq!(it.due_on.as_deref(), Some("2026-12-13"), "第一次失败后是次日");
    assert!(schedule::at_startup(&conn, "2026-12-12").unwrap().is_empty(), "同一天不许连跑两脚");

    // 次日跑第二脚，失败 → 第三日（D+3，从首次失败日算）
    let it = schedule::record(&conn, "MODEL-0273", "2026-12-13", AttemptResult::Failed(FailReason::RateLimited)).unwrap();
    assert_eq!(it.attempts, 2);
    assert_eq!(it.due_on.as_deref(), Some("2026-12-15"), "第三日 = 12-12 + 3");
    assert!(schedule::at_startup(&conn, "2026-12-14").unwrap().is_empty(), "第三日那脚不能提前");

    // 第三日仍失败 → 转人工、不再排期
    let it = schedule::record(&conn, "MODEL-0273", "2026-12-15", AttemptResult::Failed(FailReason::Timeout)).unwrap();
    assert_eq!(it.state, State::ManualRequired.as_str());
    assert_eq!(it.attempts, 3);
    assert_eq!(it.due_on, None);
    assert!(schedule::at_startup(&conn, "2026-12-16").unwrap().is_empty(), "转人工后不许再自动跑");
    assert_eq!(schedule::manual_required(&conn).unwrap().len(), 1);
}

#[test]
fn missed_day_runs_on_next_launch_instead_of_skipping() {
    let conn = fresh_db();
    schedule::enqueue(&conn, "MODEL-0283", "2026-12-12").unwrap();
    schedule::record(&conn, "MODEL-0283", "2026-12-12", AttemptResult::Failed(FailReason::Timeout)).unwrap();

    // 第二天没开 App，第五天才开：次日那一脚仍算到期，要补跑
    assert_eq!(schedule::at_startup(&conn, "2026-12-17").unwrap(), vec!["MODEL-0283".to_string()]);
}

#[test]
fn deterministic_failure_goes_manual_immediately() {
    let conn = fresh_db();
    schedule::enqueue(&conn, "MODEL-0288", "2026-12-12").unwrap();
    let it = schedule::record(&conn, "MODEL-0288", "2026-12-12", AttemptResult::Failed(FailReason::StructureChanged)).unwrap();
    assert_eq!(it.state, State::ManualRequired.as_str());
    assert_eq!(it.due_on, None, "结构性失败不该排三天");
    assert!(schedule::at_startup(&conn, "2026-12-13").unwrap().is_empty());

    // 型号不存在同理（not_found 不是 auto_resumable）
    schedule::enqueue(&conn, "MODEL-0273", "2026-12-12").unwrap();
    let it = schedule::record(&conn, "MODEL-0273", "2026-12-12", AttemptResult::Failed(FailReason::NotFound)).unwrap();
    assert_eq!(it.state, State::ManualRequired.as_str());
}

#[test]
fn success_clears_schedule_and_enqueue_does_not_reset_progress() {
    let conn = fresh_db();
    schedule::enqueue(&conn, "MODEL-0273", "2026-12-12").unwrap();
    schedule::record(&conn, "MODEL-0273", "2026-12-12", AttemptResult::Failed(FailReason::Timeout)).unwrap();

    // 重复入库（同一型号再次出现在新报价单）不得把进度清零
    schedule::enqueue(&conn, "MODEL-0273", "2026-12-13").unwrap();
    let before = load_spec_job_item(&conn, "MODEL-0273").unwrap().unwrap();
    assert_eq!(before.attempts, 1);
    assert_eq!(before.due_on.as_deref(), Some("2026-12-13"));

    // 次日成功 → done、无 due，启动不再跑
    let it = schedule::record(&conn, "MODEL-0273", "2026-12-13", AttemptResult::ParamsWritten).unwrap();
    assert_eq!(it.state, State::Done.as_str());
    assert_eq!(it.due_on, None);
    assert_eq!(it.fail_reason, None);
    assert_eq!(it.attempts, 0, "成功即清预算：attempts 记的是连续失败次数");
    assert!(schedule::at_startup(&conn, "2026-12-14").unwrap().is_empty());
}

#[test]
fn success_resets_budget_so_next_gap_gets_three_tries_again() {
    // 用户 2026-12-12 拍板「成功清零，只算连续失败」：
    // 失败两次 + 成功一次之后，下次再缺参必须重新有三次机会，而不是直接判「用满」。
    let conn = fresh_db();
    schedule::enqueue(&conn, "MODEL-0273", "2026-12-01").unwrap();
    schedule::record(&conn, "MODEL-0273", "2026-12-01", AttemptResult::Failed(FailReason::Timeout)).unwrap();
    schedule::record(&conn, "MODEL-0273", "2026-12-02", AttemptResult::Failed(FailReason::RateLimited)).unwrap();
    let it = schedule::record(&conn, "MODEL-0273", "2026-12-04", AttemptResult::ParamsWritten).unwrap();
    assert_eq!(it.state, State::Done.as_str());
    assert_eq!(it.attempts, 0, "成功要把连续失败计数清零");
    assert_eq!(it.first_failed_on, None, "原点也要清，否则下一次会锚到老日期");

    // 20 天后再缺参：重新从第 1 次算，排次日，而不是直接人工
    let it = schedule::record(&conn, "MODEL-0273", "2026-12-24", AttemptResult::Failed(FailReason::Timeout)).unwrap();
    assert_eq!(it.state, State::Failed.as_str(), "成功过之后不该被旧预算判死");
    assert_eq!(it.attempts, 1);
    assert_eq!(it.first_failed_on.as_deref(), Some("2026-12-24"));
    assert_eq!(it.due_on.as_deref(), Some("2026-12-25"));
    assert!(schedule::at_startup(&conn, "2026-12-25").unwrap().contains(&"MODEL-0273".to_string()));
}

#[test]
fn non_iso_dates_are_rejected_at_the_write_boundary() {
    // due_on 是裸串比较：斜杠/带时刻的写法会让该行永远不被选中且不报错，所以写入即拒。
    let conn = fresh_db();
    let base = SpecJobItem {
        sku_id: "MODEL-0273".to_string(),
        state: "pending".to_string(),
        fail_reason: None,
        attempts: 0,
        first_failed_on: None,
        due_on: None,
        last_attempt_at: None,
        last_error: None,
        note: None,
    };
    for bad in ["2026/12/12", "2026-12-12T09:00:00", "2026-13-01", "2026-02-30", "20261212"] {
        let mut it = base.clone();
        it.due_on = Some(bad.to_string());
        assert!(upsert_spec_job_item(&conn, &it).is_err(), "非 ISO 日期必须被拒：{bad}");
    }
    // 年份也要收口：`0000-01-01` / 负年同样是「10 字符带两个横线」，排期会算到史前（review 371 nit）
    for bad in ["0000-01-01", "-020-12-12"] {
        let mut it = base.clone();
        it.due_on = Some(bad.to_string());
        assert!(upsert_spec_job_item(&conn, &it).is_err(), "年域外的日期必须被拒：{bad}");
    }
    let mut ok = base.clone();
    ok.due_on = Some("2028-02-29".to_string());
    assert!(upsert_spec_job_item(&conn, &ok).is_ok(), "闰年 2/29 是合法日子");
}

#[test]
fn not_fetched_is_a_retryable_reason_not_a_permanent_one() {
    // 「这批没抓到」和「官网没有」是两件事：前者必须回队，后者直接转人工。
    // 借 timeout 表达时期备注与 fail_reason 打架（review 371 P3-1），本用例钉住新语义。
    let conn = fresh_db();
    schedule::enqueue(&conn, "MODEL-0273", "2026-12-12").unwrap();
    let item = schedule::record(&conn, "MODEL-0273", "2026-12-12", AttemptResult::Failed(FailReason::NotFetched)).unwrap();
    assert_eq!(item.state, "failed");
    assert_eq!(item.fail_reason.as_deref(), Some("not_fetched"));
    assert_eq!(item.due_on.as_deref(), Some("2026-12-13"));
    assert!(FailReason::NotFetched.auto_resumable());
    assert!(!FailReason::NotFound.auto_resumable(), "官网没有的不该回队");
}

#[test]
fn due_list_order_is_stable() {
    let conn = fresh_db();
    schedule::enqueue(&conn, "MODEL-0288", "2026-12-12").unwrap();
    schedule::enqueue(&conn, "MODEL-0273", "2026-12-12").unwrap();
    schedule::enqueue(&conn, "MODEL-0283", "2026-12-12").unwrap();
    // 同一天到期：按 sku_id 升序，两次调用必须同序（否则跑序随库内行序漂）
    let a = schedule::at_startup(&conn, "2026-12-12").unwrap();
    let b = schedule::at_startup(&conn, "2026-12-12").unwrap();
    assert_eq!(a, vec!["MODEL-0273".to_string(), "MODEL-0283".to_string(), "MODEL-0288".to_string()]);
    assert_eq!(a, b);
}

#[test]
fn table_is_in_schema_guard_set() {
    // 版本号 / 列数 / 指纹三者任一漏改，这里就该红：只加 DDL 不进 TABLE_COLUMNS 是「局部绿灯」。
    let conn = fresh_db();
    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM pragma_table_info('spec_job_item')", [], |r| r.get(0))
        .unwrap();
    let expect = ictwb_db::TABLE_COLUMNS
        .iter()
        .find(|(t, _)| *t == "spec_job_item")
        .map(|(_, n)| *n)
        .expect("TABLE_COLUMNS 里必须有 spec_job_item");
    assert_eq!(n, expect);
    // v10（round 387）：`batch_audit` 形状定稿必须升版本号，这里跟着版本走。
    assert_eq!(ictwb_db::SCHEMA_VERSION, 12, "加表/改表必须升版本号");
}

#[test]
fn running_is_written_and_swept_back_at_startup() {
    let conn = fresh_db();
    schedule::enqueue(&conn, "MODEL-0273", "2026-12-13").expect("入队");

    // `running` 的唯一写入点：写进去之后 due 查询（只选 pending/failed）就不再捞它。
    assert!(schedule::begin_attempt(&conn, "MODEL-0273", "2026-12-13").expect("置 running"));
    assert_eq!(load_spec_job_item(&conn, "MODEL-0273").unwrap().unwrap().state, "running");
    assert!(ictwb_db::spec_job_due(&conn, "2026-12-13").expect("due").is_empty());

    // 启动清扫：running → pending，due 不变、失败次数不动，随后能被启动列表捞到。
    assert_eq!(schedule::recover_running(&conn).expect("清扫"), 1);
    let it = load_spec_job_item(&conn, "MODEL-0273").unwrap().unwrap();
    assert_eq!(it.state, "pending");
    assert_eq!(it.attempts, 0);
    assert_eq!(it.due_on.as_deref(), Some("2026-12-13"));
    assert!(it.note.unwrap_or_default().contains("回收"));

    let startup = schedule::at_startup(&conn, "2026-12-13").expect("启动列表");
    assert_eq!(startup, vec!["MODEL-0273".to_string()], "回收后必须重新出现在启动列表里");
}

#[test]
fn recovery_keeps_failure_budget_and_due() {
    let conn = fresh_db();
    schedule::enqueue(&conn, "MODEL-0283", "2026-12-13").expect("入队");
    // 失败过两次、正等第三脚的行，被抓到一半进程被杀
    conn.execute(
        "UPDATE spec_job_item SET state='running', attempts=2, first_failed_on='2026-12-11',
         due_on='2026-12-13' WHERE sku_id='MODEL-0283'",
        [],
    )
    .expect("造 running");
    assert_eq!(schedule::recover_running(&conn).expect("清扫"), 1);
    let it = load_spec_job_item(&conn, "MODEL-0283").unwrap().unwrap();
    assert_eq!(it.state, "pending");
    assert_eq!(it.attempts, 2, "崩溃不是一次失败，不许消耗三次预算");
    assert_eq!(it.due_on.as_deref(), Some("2026-12-13"), "到期日不许漂");
}

#[test]
fn begin_attempt_on_missing_row_reports_false() {
    let conn = fresh_db();
    assert!(!schedule::begin_attempt(&conn, "NOT-IN-QUEUE", "2026-12-13").expect("置 running"));
}

#[test]
fn backfill_enqueues_only_unparameterized_finished_skus() {
    let conn = fresh_db();
    // MODEL-0273 已有参数（有值就够）→ 不该被重抓；MODEL-0283 空 → 该入队；MODEL-0288 已在队列 → 不动
    conn.execute(
        "INSERT INTO sku_param (sku_model, slot_id, normalization_target_version, param_value_raw,
         norm_value, source_type, verified, evidence_grade, source_count, source_domains)
         VALUES ('MODEL-0273','poe_budget_w',2,'370','370','official_field',1,'E1',1,'[\"example.invalid\"]')",
        [],
    )
    .expect("参数");
    schedule::enqueue(&conn, "MODEL-0288", "2026-12-12").expect("先入队");
    let n = schedule::backfill_missing(&conn, "2026-12-13").expect("回填");
    assert_eq!(n, 1);
    assert_eq!(load_spec_job_item(&conn, "MODEL-0283").unwrap().unwrap().due_on.as_deref(), Some("2026-12-13"));
    assert!(load_spec_job_item(&conn, "MODEL-0273").unwrap().is_none(), "有参数的不许重抓");
    let c = load_spec_job_item(&conn, "MODEL-0288").unwrap().unwrap();
    assert_eq!(c.due_on.as_deref(), Some("2026-12-12"), "已在队列的到期日不许被改");
    // 再跑一次：没有新增（幂等）
    assert_eq!(schedule::backfill_missing(&conn, "2026-12-13").expect("二次回填"), 0);
}

#[test]
fn backfill_does_not_resurrect_manual_required_rows() {
    let conn = fresh_db();
    schedule::enqueue(&conn, "MODEL-0283", "2026-12-13").expect("入队");
    schedule::record(&conn, "MODEL-0283", "2026-12-13", AttemptResult::Failed(FailReason::StructureChanged))
        .expect("确定性失败转人工");
    assert_eq!(load_spec_job_item(&conn, "MODEL-0283").unwrap().unwrap().state, "manual_required");
    // 回填会入队 MODEL-0273 / MODEL-0288（这两个是空的），但 MODEL-0283 已转人工必须原样不动
    schedule::backfill_missing(&conn, "2026-12-13").expect("回填");
    let b = load_spec_job_item(&conn, "MODEL-0283").unwrap().unwrap();
    assert_eq!(b.state, "manual_required");
    assert_eq!(b.due_on, None, "转人工的行不许被回填塞回排期");
}

#[test]
fn dry_run_count_equals_enqueued_count() {
    // 干跑与实跑共用 backfill_candidates：两者的数字必须永远相等（round 390 自报的重复点）。
    let conn = fresh_db();
    let preview = schedule::backfill_candidates(&conn).expect("干跑列表");
    let n = schedule::backfill_missing(&conn, "2026-12-13").expect("回填");
    assert_eq!(preview.len(), n, "干跑报多少就必须入队多少");
    assert!(schedule::backfill_candidates(&conn).expect("二次干跑").is_empty());
}

#[test]
fn terminal_rows_cannot_enter_running() {
    // round 396（P3-389-1）：`done` / `manual_required` / `not_found` 都不许被手工补参推进 `running`。
    // 否则一旦进程崩，`recover_running` 会把它回收成 `pending` 重新进自动队列——
    // 绕过「转人工后不许再自动跑」与 D-411。
    let conn = fresh_db();
    // 排队中的行照旧能进
    schedule::enqueue(&conn, "MODEL-0288", "2026-12-13").expect("入队");
    assert!(schedule::begin_attempt(&conn, "MODEL-0288", "2026-12-13").expect("置 running"));
    schedule::recover_running(&conn).expect("收回");

    for (sku, state) in [("MODEL-0273", "done"), ("MODEL-0283", "manual_required"), ("MODEL-0288", "not_found")] {
        schedule::enqueue(&conn, sku, "2026-12-13").expect("入队");
        conn.execute(
            "UPDATE spec_job_item SET state = ?2, due_on = NULL, note = '人写的备注' WHERE sku_id = ?1",
            rusqlite::params![sku, state],
        )
        .expect("造终局行");
        assert!(
            !schedule::begin_attempt(&conn, sku, "2026-12-13").expect("尝试置 running"),
            "{state} 不该能进 running"
        );
        let it = load_spec_job_item(&conn, sku).unwrap().unwrap();
        assert_eq!(it.state, state, "{state} 的状态不许被改");
        assert_eq!(it.note.as_deref(), Some("人写的备注"), "备注也不许动");
    }
}

#[test]
fn recovery_appends_note_instead_of_overwriting() {
    // 人写的备注是转人工时唯一的线索，清扫只许追加
    let conn = fresh_db();
    schedule::enqueue(&conn, "MODEL-0273", "2026-12-13").expect("入队");
    conn.execute(
        "UPDATE spec_job_item SET state='running', note='等客户确认型号' WHERE sku_id='MODEL-0273'",
        [],
    )
    .expect("造 running + 人备注");
    assert_eq!(schedule::recover_running(&conn).expect("清扫"), 1);
    let note = load_spec_job_item(&conn, "MODEL-0273").unwrap().unwrap().note.unwrap_or_default();
    assert!(note.contains("等客户确认型号"), "人写的备注被抹了：{note}");
    assert!(note.contains("回收"), "要追加回收说明：{note}");
}

#[test]
fn failed_result_does_not_pull_manual_rows_back() {
    // round 397：已转人工的行，不该因为一次「可自动重试」的失败降回自动队列。
    let conn = fresh_db();
    schedule::enqueue(&conn, "MODEL-0283", "2026-12-13").expect("入队");
    schedule::record(
        &conn,
        "MODEL-0283",
        "2026-12-13",
        AttemptResult::Failed(FailReason::StructureChanged),
    )
    .expect("确定性失败");
    let manual = schedule::record(
        &conn,
        "MODEL-0283",
        "2026-12-14",
        AttemptResult::Failed(FailReason::Timeout),
    )
    .expect("可重试失败");
    assert_eq!(manual.state, "manual_required", "转人工是状态跃迁，不许降回自动队列");
    assert!(manual.due_on.is_none());

    // 反面：`done` 的行再报失败 = 参数又缺了，必须能重新排队（成功清零口径，用户已拍板）
    schedule::enqueue(&conn, "MODEL-0273", "2026-12-13").expect("入队");
    schedule::record(&conn, "MODEL-0273", "2026-12-13", AttemptResult::ParamsWritten).expect("成功");
    let regap = schedule::record(&conn, "MODEL-0273", "2026-12-24", AttemptResult::Failed(FailReason::Timeout))
        .expect("再缺参");
    assert_eq!(regap.state, "failed", "done 之后再缺参要能回队列");
    assert_eq!(regap.attempts, 1);
    assert_eq!(regap.due_on.as_deref(), Some("2026-12-25"));
}

#[test]
fn sweep_leaves_running_without_due_alone() {
    // round 400：`running` 只可能来自排队行，而排队行必有 `due_on`。
    // 手工拖进 running 的终局行（due_on 为 NULL）不该被「回收」成 pending 重新入自动队列。
    let conn = fresh_db();
    schedule::enqueue(&conn, "MODEL-0283", "2026-12-13").expect("先有排队行");
    conn.execute(
        "UPDATE spec_job_item SET state='manual_required', due_on=NULL, note='等客户确认型号' WHERE sku_id='MODEL-0283'",
        [],
    )
    .expect("造终局行");
    conn.execute("UPDATE spec_job_item SET state='running' WHERE sku_id='MODEL-0283'", [])
        .expect("手工塞 running");

    assert_eq!(schedule::recover_running(&conn).expect("清扫"), 0, "没有 due_on 的行不归清扫管");
    let it = load_spec_job_item(&conn, "MODEL-0283").unwrap().unwrap();
    assert_eq!(it.state, "running");
    assert_eq!(it.note.as_deref(), Some("等客户确认型号"), "不动它，也就不会改写它的备注");
}

#[test]
fn repeated_crashes_do_not_grow_note_without_bound() {
    // round 400：同一行反复崩，回收句不能无限叠。
    let conn = fresh_db();
    schedule::enqueue(&conn, "MODEL-0273", "2026-12-13").expect("入队");
    for _ in 0..12 {
        conn.execute("UPDATE spec_job_item SET state='running' WHERE sku_id='MODEL-0273'", [])
            .expect("置 running");
        assert_eq!(schedule::recover_running(&conn).expect("清扫"), 1);
    }
    let note = load_spec_job_item(&conn, "MODEL-0273").unwrap().unwrap().note.unwrap_or_default();
    assert!(note.chars().count() <= 400, "回收句最多留 400 字，实际 {}", note.chars().count());
    assert!(note.ends_with("不计失败次数"), "截断保尾，最新那句要完整");
}

#[test]
fn done_row_with_params_survives_a_retry_failure() {
    // round 401：`done` 的行被手工重抓、这次失败——参数还在，就只记这一笔错，不踢出 done。
    let conn = fresh_db();
    schedule::enqueue(&conn, "MODEL-0273", "2026-12-13").expect("入队");
    conn.execute(
        "INSERT INTO sku_param (sku_model, slot_id, normalization_target_version, param_value_raw,
             source_type, verified, evidence_grade)
         VALUES ('MODEL-0273', 'port_count', 1, '24', 'official_page_text', 1, 'E1')",
        [],
    )
    .expect("写一条参数");
    schedule::record(&conn, "MODEL-0273", "2026-12-13", AttemptResult::ParamsWritten).expect("先成功");

    let it = schedule::record(&conn, "MODEL-0273", "2026-12-14", AttemptResult::Failed(FailReason::Timeout))
        .expect("再失败");
    assert_eq!(it.state, "done", "参数还在，不该被踢出 done");
    assert_eq!(it.attempts, 0, "也不该占失败预算");
    assert_eq!(it.due_on, None, "更不该排下一次");
    assert!(it.note.unwrap_or_default().contains("保持 done"));
    assert_eq!(it.last_error.as_deref(), Some("timeout"));
}

#[test]
fn done_row_without_params_goes_back_to_queue_on_failure() {
    // 反方向：`done` 但参数被清空（=「参数又缺了」）→ 仍应回队列试三次，别被上一个守卫挡死。
    let conn = fresh_db();
    schedule::enqueue(&conn, "MODEL-0288", "2026-12-13").expect("入队");
    conn.execute(
        "INSERT INTO sku_param (sku_model, slot_id, normalization_target_version, param_value_raw,
             source_type, verified, evidence_grade)
         VALUES ('MODEL-0288', 'port_count', 1, '24', 'official_page_text', 1, 'E1')",
        [],
    )
    .expect("写一条参数");
    schedule::record(&conn, "MODEL-0288", "2026-12-13", AttemptResult::ParamsWritten).expect("先成功");
    conn.execute("DELETE FROM sku_param WHERE sku_model='MODEL-0288'", []).expect("参数被清空");

    let it = schedule::record(&conn, "MODEL-0288", "2026-12-14", AttemptResult::Failed(FailReason::Timeout))
        .expect("再失败");
    assert_eq!(it.state, "failed");
    assert_eq!(it.attempts, 1);
    // 首次失败 = 第 1 脚，下一脚按 `RETRY_OFFSET_DAYS[1]` 排在次日（不是当天重试）。
    assert_eq!(it.due_on.as_deref(), Some("2026-12-15"));
}
