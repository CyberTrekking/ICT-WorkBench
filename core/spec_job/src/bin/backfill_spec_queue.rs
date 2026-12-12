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
    let pending: i64 = conn
        .query_row(
            "SELECT count(*) FROM spec_job_item WHERE state IN ('pending','failed')",
            [],
            |r| r.get(0),
        )
        .unwrap_or(-1);

    if dry_run {
        // 干跑只数不写：回填是会改库的动作，先让人看一眼规模。
        let n: i64 = conn
            .query_row(
                "SELECT count(*) FROM sku s
                  WHERE s.role='finished'
                    AND NOT EXISTS (SELECT 1 FROM sku_param p WHERE p.sku_model=s.sku_id)
                    AND NOT EXISTS (SELECT 1 FROM spec_job_item j WHERE j.sku_id=s.sku_id)",
                [],
                |r| r.get(0),
            )
            .unwrap_or(-1);
        println!("dry-run：将入队 {n} 个型号（今天 {today}，队列现有待跑 {pending}）");
        return ExitCode::SUCCESS;
    }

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
