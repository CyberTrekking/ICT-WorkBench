//! 离线回放统计：把一盘「step2 参数表响应」逐个过一遍解析层，只出计数，不写任何文件。
//!
//! 用法：cargo run -p ictwb-fetch --example replay_stats -- <dump 目录>
//! 目的：在写 `HttpFetcher` 之前，先证明解析层能吃下真实响应。**不联网、不改库**。

use std::path::PathBuf;

use ictwb_fetch::{parse_table, same_content_report, ParamRow, Table};

fn main() {
    let dir: PathBuf = match std::env::args().nth(1) {
        Some(d) => PathBuf::from(d),
        None => {
            eprintln!("用法：replay_stats <dump 目录>");
            std::process::exit(2);
        }
    };
    let mut files = 0usize;
    let mut params = 0usize;
    let mut rows_total = 0usize;
    let mut empty = 0usize;
    let mut bad_json = 0usize;
    let mut ambiguous = 0usize;
    let mut empty_files: Vec<String> = Vec::new();
    let mut per_sku: std::collections::BTreeMap<String, (Option<String>, Vec<ParamRow>)> =
        std::collections::BTreeMap::new();

    let mut entries: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("目录不可读")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    entries.sort();

    for p in entries {
        files += 1;
        let raw = match std::fs::read_to_string(&p) {
            Ok(s) => s,
            Err(_) => {
                bad_json += 1;
                continue;
            }
        };
        match parse_table(&raw) {
            Ok(Table::Params { rows, model }) => {
                params += 1;
                rows_total += rows.len();
                let sku = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
                per_sku.insert(sku, (model, rows));
            }
            Ok(Table::Empty) => {
                empty += 1;
                empty_files.push(p.file_name().unwrap_or_default().to_string_lossy().to_string());
            }
            Ok(Table::AmbiguousModels(_)) => ambiguous += 1,
            Err(_) => bad_json += 1,
        }
    }

    println!("文件 {files}");
    println!("有参数 {params}（参数行合计 {rows_total}）");
    println!("空结构 {empty}");
    println!("非 JSON {bad_json}");
    println!("多型号 {ambiguous}");
    let r = same_content_report(&per_sku);
    println!(
        "同内容：跨型号冲突 {} 组 / 无页面身份 {} 组 / 同型号重复 {} 组",
        r.conflicts.len(),
        r.no_identity.len(),
        r.duplicate_pages.len()
    );
    for g in r.conflicts.iter().take(5) {
        println!("  跨型号同内容：{} 台 → {:?}", g.len(), g);
    }
    for g in r.no_identity.iter().take(5) {
        println!("  无身份同内容：{} 台 → {:?}", g.len(), g);
    }
    if !empty_files.is_empty() {
        println!("空结构清单：{empty_files:?}");
    }
    if bad_json > 0 || empty > 0 {
        // 有坏样本不是失败，是信息：上层会按 StructureChanged 进人工，不静默丢。
        println!("注：坏/空样本一律落 StructureChanged → manual_required，不会静默丢参。");
    }
}
