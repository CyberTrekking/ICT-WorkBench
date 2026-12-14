//! `parse_doc_table <文件>` —— 无头参数表反推（M3-3a，D-629）。
//!
//! 链路：AnyDoc 把 doc/docx/ppt/pptx/xls/xlsx/csv/文本 PDF 转成 GFM Markdown
//! → `doc::markdown_tables` 切行切格 → `doc::tables_to_demand` 按 A/B/C 三档归槽。
//!
//! 用法：
//!   ./target/debug/parse_doc_table "<xlsx|csv|docx|…>" [--json 输出路径] [--demand-out 需求JSON路径]
//!
//! `--demand-out`（round 521）把归槽结果转成 `plan_network --demand` 能吃的需求 JSON：
//! 清单里一行 = 一层（class 由名称判、台数由数量列、端口进硬约束、容量进期望项），
//! 这样「清单文件 → 方案页」才是一条真链路，而不是解析完就停在半路。
//!
//! 退出码：0 = 有归槽结果（B 档转人工不算失败）；1 = 整份文档 C 档（无任何归槽依据）；
//!         2 = 文件读不了 / AnyDoc 需要 OCR（扫描件，不在本路径）。

use std::path::PathBuf;

use ictwb_ingest::doc;

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next() else {
        eprintln!("用法：parse_doc_table <文件> [--json 输出路径]");
        std::process::exit(2);
    };
    let mut json_out: Option<PathBuf> = None;
    let mut demand_out: Option<PathBuf> = None;
    while let Some(a) = args.next() {
        if a == "--json" {
            json_out = args.next().map(PathBuf::from);
        }
        if a == "--demand-out" {
            demand_out = args.next().map(PathBuf::from);
        }
    }
    let md = match anydoc::to_markdown(&path) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("AnyDoc 解析失败（扫描件需要 OCR，不在本路径）：{e}");
            std::process::exit(2);
        }
    };
    let tables = doc::markdown_tables(&md);
    let d = doc::tables_to_demand(&tables);

    println!("【表格】{} 张，{} 行", tables.len(), tables.iter().map(|t| t.rows.len()).sum::<usize>());
    for m in &d.models {
        let name = m.model.clone().unwrap_or_else(|| "未标注型号".to_string());
        match &m.qty {
            Some(q) => println!("· {name}：{} 项归槽，数量 {q}", m.slots.len()),
            None => println!("· {name}：{} 项归槽", m.slots.len()),
        }
        for (slot, v) in &m.slots {
            println!("    - {slot} = {v}");
        }
        for u in &m.unresolved {
            println!("    · 待人工：{u}");
        }
    }
    for n in &d.notes {
        println!("· {n}");
    }
    // round 521（M3 端到端）：清单 → 需求 JSON。只做**搬运**，不在这里判类或改数：
    // class 看名称里的设备词，台数取数量列，端口进硬约束，交换容量/包转发率进期望项（D-525）。
    if let Some(p) = &demand_out {
        let (json, notes) = doc::to_demand_json(std::path::Path::new(&path), &d);
        if let Err(e) = std::fs::write(p, json) {
            eprintln!("需求 JSON 写不了：{e}");
            std::process::exit(2);
        }
        for n in notes {
            println!("{n}");
        }
    }
    if let Some(p) = json_out {
        let mut buf = String::from("{\"models\":[");
        for (i, m) in d.models.iter().enumerate() {
            if i > 0 {
                buf.push(',');
            }
            let slots: Vec<String> = m
                .slots
                .iter()
                .map(|(k, v)| format!("{{\"slot\":\"{k}\",\"value\":\"{}\"}}", v.replace('"', "\\\"")))
                .collect();
            buf.push_str(&format!(
                "{{\"model\":{},\"qty\":{},\"slots\":[{}],\"unresolved\":{}}}",
                m.model
                    .as_ref()
                    .map(|s| format!("\"{}\"", s.replace('"', "\\\"")))
                    .unwrap_or_else(|| "null".to_string()),
                m.qty
                    .as_ref()
                    .map(|q| format!("\"{q}\""))
                    .unwrap_or_else(|| "null".to_string()),
                slots.join(","),
                m.unresolved.len()
            ));
        }
        buf.push_str("],\"notes\":[");
        buf.push_str(
            &d.notes
                .iter()
                .map(|s| format!("\"{}\"", s.replace('"', "\\\"")))
                .collect::<Vec<_>>()
                .join(","),
        );
        buf.push_str("]}");
        if let Err(e) = std::fs::write(&p, buf) {
            eprintln!("写不了 {}：{e}", p.display());
            std::process::exit(2);
        }
        println!("已写入 {}", p.display());
    }
    if d.refused {
        std::process::exit(1);
    }
}
