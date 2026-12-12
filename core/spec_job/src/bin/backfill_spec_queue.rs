//! 存量补参回填：给「参数表为空、还没进队列」的成品型号排一次今天的补参。
//!
//! 为什么要有独立入口（round 390）：`enqueue` 只在**新产品入库**时被调用，537 个存量型号
//! 是补参队列建表之前导进来的，`spec_job_item` 至今 0 行——没有这个入口，「自动补参」
//! 对存量型号永远不启动，只能靠人逐个点「官网补参」。
//!
//! 用法：
//!   backfill_spec_queue --db .local/ictwb.db [--dry-run]
//!
//! 口径（见 `schedule::backfill_missing`）：只挑 `role='finished'` 且 `sku_param` 一行都没有、
//! 且不在 `spec_job_item` 里的型号；有值的不重抓，已转人工的不复活，重复跑幂等。
use std::process::ExitCode;

use rusqlite::Connection;

fn main() -> ExitCode {
    let mut db: Option<String> = None;
    let mut dry_run = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--db" => match args.next() {
                Some(v) => db = Some(v),
                None => {
                    eprintln!("--db 需要一个路径");
                    return ExitCode::from(2);
                }
            },
            "--dry-run" => dry_run = true,
            other => {
                eprintln!("未知参数：{other}");
                return ExitCode::from(2);
            }
        }
    }
    let Some(db) = db else {
        eprintln!("用法：backfill_spec_queue --db <库路径> [--dry-run]");
        return ExitCode::from(2);
    };

    let conn = match Connection::open(&db) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("打不开库 {db}：{e}");
            return ExitCode::from(1);
        }
    };
    if let Err(e) = ictwb_db::migrate(&conn) {
        eprintln!("库结构不匹配：{e}");
        return ExitCode::from(1);
    }
    let today = match ictwb_spec_job::schedule::today(&conn) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("取不到今天：{e}");
            return ExitCode::from(1);
        }
    };
    // round 411：数不出来就**别报数**。原来 `unwrap_or(-1)` 会把一次 SQL 失败伪装成
    // 「队列里待跑 -1 个」——人看到 `-1` 会以为是个显示 bug，继续往下跑；真要是表结构
    // 变了/库坏了，这条 `-1` 恰恰是唯一的告警，却被当成噪声。
    let pending: i64 = match conn.query_row(
        "SELECT count(*) FROM spec_job_item WHERE state IN ('pending','failed')",
        [],
        |r| r.get(0),
    ) {
        Ok(n) => n,
        Err(e) => {
            eprintln!("数不出队列待跑条数：{e}（不猜，先修库）");
            return ExitCode::from(1);
        }
    };

    if dry_run {
        // 干跑只数不写：回填是会改库的动作，先让人看一眼规模。判据与实跑共用同一个函数，
        // 不许在这里再写一份 SQL（写两份就会有一天干跑说 8、实跑入队 7）。
        match ictwb_spec_job::schedule::backfill_candidates(&conn) {
            Ok(ids) => {
                println!("dry-run：将入队 {} 个型号（今天 {today}，队列现有待跑 {pending}）", ids.len());
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("干跑失败：{e}");
                ExitCode::from(1)
            }
        }
    } else {

        match ictwb_spec_job::schedule::backfill_missing(&conn, &today) {
            Ok(n) => {
                println!("回填完成：新入队 {n} 个型号（今天 {today}）；此前待跑 {pending}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("回填失败：{e}");
                ExitCode::from(1)
            }
        }
    }
}
