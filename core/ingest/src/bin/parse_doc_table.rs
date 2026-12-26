//! `parse_doc_table <文件>` —— 无头参数表反推（M3-3a，D-629）。
//!
//! 链路：AnyDoc 把 doc/docx/ppt/pptx/xls/xlsx/csv/文本 PDF 转成 GFM Markdown
//! → `doc::markdown_tables` 切行切格 → `doc::tables_to_demand` 按 A/B/C 三档归槽。
//! 图片（png/jpg/jpeg/bmp/tif/tiff/webp/pnm）走本地 OCR（三端首选随包 PP-OCRv6；
//! 模型缺失时回退本地 Tesseract；无网络 / 无 Token / 无云端兜底）：
//! 能按文字坐标重建出网格表就交现有归槽；照片/拓扑图/单列文字重建不出结构时按
//! 「结构缺失」整份 C 档 `E_NO_HEAD_TABLE`。
//! 扫描 PDF 命中 AnyDoc `NeedsOcr` 时，用纯 Rust hayro 逐页内存栅格化后交本地 OCR
//! （同样只出原文、整份 C 档 `E_NO_HEAD_TABLE`；页图不落盘；D-765）。
//!
//! 用法：
//!   ./target/debug/parse_doc_table "<xlsx|csv|docx|…|png|jpg>" [--json 输出路径] [--demand-out 需求JSON路径]
//!
//! `--demand-out`（round 521）把归槽结果转成 `plan_network --demand` 能吃的需求 JSON：
//! 清单里一行 = 一层（class 由名称判、台数由数量列、端口进硬约束、容量进期望项），
//! 这样「清单文件 → 方案页」才是一条真链路，而不是解析完就停在半路。
//!
//! 退出码：0 = 有归槽结果（B 档转人工不算失败）；1 = 整份文档 C 档（无任何归槽依据，
//!         含图片 / 扫描 PDF 的 OCR 只有原始文本、没有表格结构）；2 = 文件读不了 /
//!         本地 OCR 失败（随包模型缺失/损坏且无其它本地引擎）/ 扫描 PDF 栅格化失败，
//!         不会改用云端 OCR。

use std::path::{Path, PathBuf};

use ictwb_ingest::{doc, ocr};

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
    let path = PathBuf::from(path);
    let mut ocr_text: Option<String> = None;
    let mut ocr_structured = false;
    let d = if ocr::is_supported_image(&path) {
        match doc::ocr_image_document(&path) {
            Ok(r) => {
                if r.structured {
                    println!("【本地 OCR】已按文字坐标重建表格结构（本机离线；可能有错字，请核对原文）");
                    ocr_structured = true;
                } else {
                    println!("【本地 OCR】未重建出表格结构，仅输出原文（照片/拓扑图/非表格文字不自动结构化）");
                }
                ocr_text = Some(r.text);
                r.demand
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    } else {
        match anydoc::to_markdown(&path) {
            Ok(md) => {
                let tables = doc::markdown_tables(&md);
                let d = doc::tables_to_demand(&tables);
                println!(
                    "【表格】{} 张，{} 行",
                    tables.len(),
                    tables.iter().map(|t| t.rows.len()).sum::<usize>()
                );
                d
            }
            Err(anydoc::ConvertError::NeedsOcr { .. }) => match doc::ocr_pdf_document(&path) {
                Ok(r) => {
                    println!(
                        "【本地 OCR】扫描 PDF 逐页栅格化（hayro，纯 Rust；本地 PP-OCR），只识别原始文字、不重建单元格结构"
                    );
                    ocr_text = Some(r.text);
                    r.demand
                }
                Err(ocr_err) => {
                    eprintln!("{ocr_err}");
                    std::process::exit(2);
                }
            },
            Err(e) => {
                eprintln!("AnyDoc 解析失败：{e}");
                std::process::exit(2);
            }
        }
    };

    if let Some(text) = &ocr_text {
        if ocr_structured {
            println!("【OCR 重建后的表格文字（按行，仅供人工核对）】");
        } else {
            println!("【OCR 原文（未重建单元格/表格结构，仅供人工核对）】");
        }
        if text.is_empty() {
            println!("（空）");
        } else {
            println!("{text}");
        }
        println!("【OCR 结束】");
    }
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
        let (json, notes) = doc::to_demand_json(Path::new(&path), &d);
        if let Err(e) = std::fs::write(p, json) {
            eprintln!("需求 JSON 写不了：{e}");
            std::process::exit(2);
        }
        for n in notes {
            println!("{n}");
        }
    }
    if let Some(p) = json_out {
        // round 527（D-664）：拼装搬到 `doc::models_json`，带 `unresolved_items` 清单；
        // 搬出 bin 的唯一原因是这里有单测拿不到——拼错一个引号整份 JSON 就废了。
        let buf = doc::models_json(&d);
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
