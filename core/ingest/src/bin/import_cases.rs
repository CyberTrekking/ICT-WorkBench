//! 把案例行写进 `case_lib`（D-446）。
//!
//! 输入 `.local/case-rows.csv`（`scripts/gen_cases.py` 产出）。
//! 只搬运不判定：裁定人写在 `source` 里，渠道（verified/audit）照抄，不在这里升级或降级。
//!
//! 重复执行按 `case_id` 覆盖，不清其他来源——将来另有一批「客户实际成交方案」的案例
//! 会共用这张表，清空就等于把它们删了。

use std::path::PathBuf;

use ictwb_db::Db;

fn arg(flag: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
}

/// 极简 CSV：需求原文里可能有逗号，这里按引号处理——有引号就整段读、双引号转义。
fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let mut cells = Vec::new();
        let mut cur = String::new();
        let mut inq = false;
        let mut it = line.chars().peekable();
        while let Some(c) = it.next() {
            match c {
                '"' if inq && it.peek() == Some(&'"') => {
                    cur.push('"');
                    it.next();
                }
                '"' => inq = !inq,
                ',' if !inq => {
                    cells.push(cur.trim().to_string());
                    cur.clear();
                }
                _ => cur.push(c),
            }
        }
        cells.push(cur.trim().to_string());
        out.push(cells);
    }
    out
}

fn main() {
    let db_path = arg("--db").unwrap_or_else(|| ".local/ictwb.db".into());
    let rows_path = arg("--rows").unwrap_or_else(|| ".local/case-rows.csv".into());
    let registry =
        ictwb_registry::Registry::load(PathBuf::from("core/registry/slot-registry.yaml"))
            .expect("槽位登记表必须可读");
    let db = Db::open(&db_path, &registry.to_schema()).expect("开库失败");

    let text = std::fs::read_to_string(&rows_path).expect("案例行文件读不到");
    let rows = parse_csv(&text);
    if rows.len() < 2 {
        eprintln!("没有数据行：{rows_path}");
        std::process::exit(2);
    }
    let head = &rows[0];
    let col = |name: &str| head.iter().position(|h| h == name);
    let (Some(i_id), Some(i_scene), Some(i_demand), Some(i_sol), Some(i_ch)) = (
        col("case_id"),
        col("scene"),
        col("demand_text"),
        col("solution"),
        col("channel"),
    ) else {
        eprintln!("表头缺列：{head:?}");
        std::process::exit(2);
    };
    let i_lv = col("level");
    let i_src = col("source");

    let dry_run = std::env::args().any(|a| a == "--dry-run");
    let conn = db.connection();
    let mut n = 0usize;
    let mut skipped = 0usize;
    let tx_ok = conn.execute_batch("BEGIN").is_ok();
    for r in rows.iter().skip(1) {
        let get = |i: usize| r.get(i).cloned().unwrap_or_default();
        let id = get(i_id);
        let demand = get(i_demand);
        let ch = get(i_ch);
        if id.is_empty() || demand.is_empty() {
            skipped += 1;
            continue;
        }
        if !matches!(ch.as_str(), "verified" | "weak" | "audit") {
            eprintln!("渠道非法，跳过 {id}：{ch}");
            skipped += 1;
            continue;
        }
        let lv: i64 = i_lv.and_then(|i| get(i).parse().ok()).unwrap_or(0);
        let src = i_src.map(&get).unwrap_or_default();
        if dry_run {
            println!("OK {id}  {ch}  {}", demand.chars().take(36).collect::<String>());
            n += 1;
            continue;
        }
        let ok = conn
            .execute(
                "INSERT INTO case_lib
                   (case_id, scene, demand_text, solution, channel, level, source, adopted, created_at)
                 VALUES (?1, ?2, ?3, NULLIF(?4, ''), ?5, ?6, ?7, 0, datetime('now'))
                 ON CONFLICT(case_id) DO UPDATE SET
                   scene = excluded.scene,
                   demand_text = excluded.demand_text,
                   solution = excluded.solution,
                   channel = excluded.channel,
                   level = excluded.level,
                   source = excluded.source",
                rusqlite::params![id, get(i_scene), demand, get(i_sol), ch, lv, src],
            )
            .is_ok();
        if ok {
            n += 1;
        } else {
            eprintln!("写失败：{id}");
            skipped += 1;
        }
    }
    if tx_ok {
        let _ = conn.execute_batch("COMMIT");
    }

    let verified: i64 = conn
        .query_row("SELECT count(*) FROM case_lib WHERE channel = 'verified'", [], |r| r.get(0))
        .unwrap_or(0);
    let total: i64 = conn
        .query_row("SELECT count(*) FROM case_lib", [], |r| r.get(0))
        .unwrap_or(0);
    if dry_run {
        println!("试运行：{n} 行通过校验、{skipped} 行会被跳过；**没有写库**（库内仍是 {total} 行）");
    } else {
        println!("入库 {n} 行，跳过 {skipped}；库内共 {total} 行，其中 verified {verified}");
    }
}
