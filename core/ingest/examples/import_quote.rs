//! M1 验收用最小入口：把 CSV 报价单导进 SQLite，打印实际写入结果。
//!
//! 用法：
//!   cargo run -p ictwb-ingest --example import_quote -- \
//!     --db .local/ictwb.db --brand brand-neutral file1.csv file2.csv ...
//!
//! 只做「解析 → 入库 → 打印计数」，不含任何选型 / 判级逻辑（R-01）。

use std::collections::HashSet;
use std::path::PathBuf;

use sha2_free_hash::fingerprint;

fn main() {
    let mut args = std::env::args().skip(1);
    let mut db_path = PathBuf::from(".local/ictwb.db");
    let mut brand = "brand-neutral".to_string();
    let mut files = Vec::new();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--db" => db_path = PathBuf::from(args.next().expect("--db 需要路径")),
            "--brand" => brand = args.next().expect("--brand 需要值"),
            other => files.push(PathBuf::from(other)),
        }
    }
    if files.is_empty() {
        eprintln!("用法：--db <path> [--brand <name>] <file.csv>...");
        std::process::exit(2);
    }
    if let Some(dir) = db_path.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    // 槽位注册表：判级要用（锚点在册 ∧ 版本一致），也给 Db 的启动自检用。
    // 没注册表就不开库——空表会让所有参数判成 E3，再把 R 算成 0（规格 §八 REGISTRY_EMPTY）。
    let reg_path = std::env::var("ICTWB_SLOT_REGISTRY")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("core/registry/slot-registry.yaml"));
    let registry = match ictwb_registry::Registry::load(&reg_path) {
        Ok(r) => r.to_schema(),
        Err(e) => {
            eprintln!("加载槽位注册表失败（{}）：{e}", reg_path.display());
            std::process::exit(1);
        }
    };
    let db = match ictwb_db::Db::open(&db_path, &registry) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("打开数据库失败：{e}");
            std::process::exit(1);
        }
    };
    let conn = db.connection();

    let mut seen_sha: HashSet<String> = HashSet::new();
    let mut total_rows = 0usize;
    let mut total_dupes = 0usize;
    for (i, f) in files.iter().enumerate() {
        let text = match std::fs::read_to_string(f) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("{}: 读取失败 {e}", f.display());
                std::process::exit(1);
            }
        };
        let parsed = match ictwb_ingest::parse_csv(&text) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("{}: {e}", f.display());
                std::process::exit(1);
            }
        };
        let sha = fingerprint(&text);
        if !seen_sha.insert(sha.clone()) {
            println!("{}: 同内容已导入过，跳过", f.display());
            continue;
        }
        let qf_id = format!("qf-{}", &sha[..12]);
        match ictwb_ingest::import_quote(
            &conn,
            &qf_id,
            &brand,
            &sha,
            None,
            "{\"note\":\"m1-example\"}",
            &parsed,
        ) {
            Ok(rep) => {
                println!(
                    "{}: 行={} 去重覆盖={} 跳过={} 写入={} quote_file={}",
                    f.display(),
                    parsed.rows.len() + parsed.dropped_duplicates + parsed.skipped.len(),
                    parsed.dropped_duplicates,
                    parsed.skipped.len(),
                    rep.inserted,
                    qf_id
                );
                if rep.merged_identical > 0 {
                    println!("    跨文件同价合并 {} 条", rep.merged_identical);
                }
                for s in &parsed.skipped {
                    println!("    跳过第 {} 行：{}", s.line, s.reason);
                }
                total_rows += rep.inserted;
                total_dupes += parsed.dropped_duplicates;
            }
            Err(e) => {
                eprintln!("{}: {e}", f.display());
                std::process::exit(1);
            }
        }
        let _ = i;
    }

    let skus: i64 = conn.query_row("SELECT count(*) FROM sku", [], |r| r.get(0)).unwrap_or(-1);
    let by_role: Vec<(String, i64)> = conn
        .prepare("SELECT role, count(*) FROM sku GROUP BY role ORDER BY role")
        .and_then(|mut s| {
            let rows = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect()
        })
        .unwrap_or_default();
    println!("合计：本次写入 {total_rows} 行，批内去重 {total_dupes}；库内 sku={skus}");
    for (role, n) in by_role {
        println!("  角色 {role}: {n}");
    }
}

/// 极简指纹：只为「同文件不重复导入」，不承担安全语义。
mod sha2_free_hash {
    pub fn fingerprint(text: &str) -> String {
        // FNV-1a 64 位，够用于本地去重；不是密码学哈希。
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in text.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        format!("{h:016x}{:08x}", text.len() as u32)
    }
}
