//! 需求附件 → 需求 JSON（UI 壳「选择文件 / 拖拽」的真实落点）。
//!
//! 复用 CLI `parse_doc_table` 的同一套解析栈：AnyDoc（文档 → GFM Markdown 表格）→
//! `doc::tables_to_demand` → `doc::to_demand_json`；清晰表格图片走本地 OCR 并按坐标
//! 重建网格后再归槽；重建不出结构（照片/拓扑图/单列文字）才按 C 档拒答。

use std::path::Path;

use crate::{doc, ocr};

/// 附件解析结果（给 FFI 壳展示 + 交回 core 方案管线继续跑）。
#[derive(Debug, Clone)]
pub struct ParsedDemandFile {
    /// `doc::to_demand_json` 产出的需求 JSON（`lines[]` / `parse_notes` / `out_of_scope` / `context`）。
    pub demand_json: String,
    /// 给客户看的本地解析摘要（型号 / 台数 / 提示 / OCR 原文说明）。
    pub human: String,
    /// `parsed` 或 `refused`（C 档 / OCR 结构缺失）。
    pub status: String,
    pub parse_notes: Vec<String>,
    pub error: Option<String>,
    /// 上传表格的首张可认表格网格（JSON 二维数组），供「在原表上填写」导出复用；无表格为空。
    pub table_json: String,
}

/// 解析附件文件为需求 JSON。文件读不了 / OCR 失败 / 扫描 PDF 栅格化失败返回 `Err`。
fn pick_source_table(tables: &[doc::Table]) -> Vec<Vec<String>> {
    let alias = |s: &str| {
        let t = s.trim().replace([' ', '\u{3000}', '\n', '\r'], "").trim_end_matches(['*', '：', ':']).to_string();
        matches!(
            t.as_str(),
            "清单项目名称" | "设备名称" | "货物名称" | "产品名称" | "品名" | "物料名称" | "名称" | "工程名称"
        )
    };
    tables
        .iter()
        .find(|t| t.rows.iter().any(|r| r.iter().any(|c| alias(c))))
        .or_else(|| tables.iter().find(|t| t.rows.len() >= 2))
        .map(|t| t.rows.clone())
        .unwrap_or_default()
}

pub fn parse_demand_file(path: &Path) -> Result<ParsedDemandFile, String> {
    let mut ocr_text: Option<String> = None;
    let mut ocr_structured = false;
    let mut source_table: Vec<Vec<String>> = Vec::new();
    let demand = if ocr::is_supported_image(path) {
        let r = doc::ocr_image_document(path).map_err(|e| format!("本地 OCR 失败：{e:?}"))?;
        ocr_text = Some(r.text);
        ocr_structured = r.structured;
        r.demand
    } else {
        match anydoc::to_markdown(path) {
            Ok(md) => {
                let tables = doc::markdown_tables(&md);
                source_table = pick_source_table(&tables);
                doc::tables_to_demand(&tables)
            }
            Err(anydoc::ConvertError::NeedsOcr { .. }) => {
                let r = doc::ocr_pdf_document(path).map_err(|e| format!("本地 OCR / 栅格化失败：{e:?}"))?;
                ocr_text = Some(r.text);
                r.demand
            }
            Err(e) => return Err(format!("附件解析失败：{e}")),
        }
    };

    let (json, notes) = doc::to_demand_json(path, &demand);
    let parse_notes: Vec<String> = serde_json::from_str::<serde_json::Value>(&json)
        .ok()
        .and_then(|v| {
            v.get("parse_notes").and_then(|x| x.as_array()).map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(ToString::to_string))
                    .collect()
            })
        })
        .unwrap_or_default();
    let mut human_lines: Vec<String> = Vec::new();
    for m in &demand.models {
        let name = m.model.clone().unwrap_or_else(|| "未标注型号".to_string());
        match &m.qty {
            Some(q) => human_lines.push(format!("· {name}：数量 {q}，{} 项归槽", m.slots.len())),
            None => human_lines.push(format!("· {name}：{} 项归槽", m.slots.len())),
        }
    }
    if let Some(text) = ocr_text.as_deref() {
        if ocr_structured {
            human_lines.push("· 本地 OCR 已按文字坐标重建表格结构（OCR 可能有错字，请核对原文）".to_string());
        } else {
            human_lines.push("· 本地 OCR 未重建表格结构（照片/拓扑图/非表格文字不给结构化）".to_string());
        }
        if !text.trim().is_empty() {
            human_lines.push(text.trim().to_string());
        }
    }
    if human_lines.is_empty() {
        human_lines.push("· 附件未解析出可配单的设备行".to_string());
    }
    human_lines.extend(demand.notes.iter().cloned());
    let status = if demand.refused { "refused" } else { "parsed" }.to_string();
    let error = if demand.refused {
        Some(
            demand
                .notes
                .last()
                .cloned()
                .unwrap_or_else(|| "附件没有可归槽的表格结构（C 档）".to_string()),
        )
    } else {
        None
    };
    Ok(ParsedDemandFile {
        demand_json: json,
        human: human_lines.join("\n"),
        status,
        parse_notes: if parse_notes.is_empty() { notes } else { parse_notes },
        error,
        table_json: serde_json::to_string(&source_table).unwrap_or_else(|_| "[]".to_string()),
    })
}

/// 按字节解析附件（粘贴图片 / 拖拽内存数据）：写唯一临时文件后走同一个 `parse_demand_file`，用完即删。
pub fn parse_demand_file_bytes(name: &str, bytes: &[u8]) -> Result<ParsedDemandFile, String> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or("bin");
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "ictwb-attach-{}-{}.{}",
        std::process::id(),
        seq,
        ext
    ));
    if let Err(e) = std::fs::write(&path, bytes) {
        return Err(format!("附件临时文件写入失败：{e}"));
    }
    let result = parse_demand_file(&path);
    let _ = std::fs::remove_file(&path);
    result
}

/// 合并多个附件解析出的需求 JSON（同一次需求接入可以拖入多份文件）。
pub fn merge_demand_jsons(raws: &[String]) -> Result<ParsedDemandFile, String> {
    if raws.is_empty() {
        return Err("没有可合并的附件需求".to_string());
    }
    let mut lines: Vec<serde_json::Value> = Vec::new();
    let mut parse_notes: Vec<String> = Vec::new();
    let mut out_of_scope: Vec<String> = Vec::new();
    let mut beyond_capacity: Vec<String> = Vec::new();
    let mut context = serde_json::Map::new();
    for raw in raws {
        let v: serde_json::Value =
            serde_json::from_str(raw).map_err(|e| format!("附件需求 JSON 格式不对：{e}"))?;
        if let Some(arr) = v.get("lines").and_then(serde_json::Value::as_array) {
            lines.extend(arr.iter().cloned());
        }
        for (key, target) in [
            ("parse_notes", &mut parse_notes),
            ("out_of_scope", &mut out_of_scope),
            ("beyond_capacity", &mut beyond_capacity),
        ] {
            if let Some(arr) = v.get(key).and_then(serde_json::Value::as_array) {
                for item in arr {
                    if let Some(s) = item.as_str() {
                        if !target.iter().any(|x| x == s) {
                            target.push(s.to_string());
                        }
                    }
                }
            }
        }
        if let Some(ctx) = v.get("context").and_then(serde_json::Value::as_object) {
            for (k, val) in ctx {
                // 多份附件各自写了光模块数量时按合计相加，不能后一份把前一份覆盖掉。
                if k.starts_with("module_") && k.ends_with("_qty") {
                    let prev = context
                        .get(k)
                        .and_then(|v| v.as_str())
                        .and_then(|s| s.parse::<u32>().ok())
                        .unwrap_or(0);
                    let add = val
                        .as_str()
                        .and_then(|s| s.parse::<u32>().ok())
                        .unwrap_or(0);
                    if add > 0 {
                        context.insert(k.clone(), serde_json::json!((prev + add).to_string()));
                    }
                    continue;
                }
                context.entry(k.clone()).or_insert_with(|| val.clone());
            }
        }
    }
    let n = raws.len();
    let mut merged = serde_json::json!({
        "title": format!("附件需求（合并 {n} 份）"),
        "lines": lines,
        "parse_notes": parse_notes,
    });
    if !out_of_scope.is_empty() {
        merged["out_of_scope"] = serde_json::json!(out_of_scope);
    }
    if !beyond_capacity.is_empty() {
        merged["beyond_capacity"] = serde_json::json!(beyond_capacity);
    }
    if !context.is_empty() {
        merged["context"] = serde_json::Value::Object(context);
    }
    let has_lines = !lines.is_empty();
    let human = if has_lines {
        format!("已合并 {n} 份附件：共 {} 层设备行", lines.len())
    } else {
        format!("{n} 份附件都没有解析出可配单的设备行")
    };
    Ok(ParsedDemandFile {
        demand_json: merged.to_string(),
        human,
        status: if has_lines { "parsed" } else { "refused" }.to_string(),
        parse_notes: Vec::new(),
        error: if has_lines {
            None
        } else {
            Some("附件需求没有可配单的设备行".to_string())
        },
        table_json: "[]".to_string(),
    })
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_attachment_becomes_demand_json() {
        let dir = std::env::temp_dir().join(format!(
            "ictwb-demfile-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("清单.csv");
        std::fs::write(&file, "设备名称,数量,规格参数\n接入交换机,2,24个千兆电口\n").unwrap();
        let out = parse_demand_file(&file);
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_dir_all(&dir);
        let r = out.expect("CSV 清单应能走 AnyDoc 解析");
        assert_eq!(r.status, "parsed", "human={}", r.human);
        let v: serde_json::Value = serde_json::from_str(&r.demand_json).expect("需求 JSON 可解析");
        assert!(v["lines"].as_array().is_some_and(|a| !a.is_empty()));
        assert!(r.human.contains("接入交换机"));
        let table: Vec<Vec<String>> = serde_json::from_str(&r.table_json).expect("原表网格 JSON 可解析");
        assert!(table.iter().any(|row| row.iter().any(|c| c == "接入交换机")), "原表网格要保留上传表格内容：{table:?}");
    }

    #[test]
    fn missing_attachment_returns_error() {
        let err = parse_demand_file(std::path::Path::new("/definitely/not/here.xlsx")).unwrap_err();
        assert!(!err.is_empty());
    }

    #[test]
    fn bytes_and_merge_helpers_work() {
        let csv = "设备名称,数量,规格参数\n接入交换机,2,24个千兆电口\n".as_bytes();
        let a = parse_demand_file_bytes("a.csv", csv).expect("csv bytes");
        assert_eq!(a.status, "parsed");
        let v1: serde_json::Value = serde_json::from_str(&a.demand_json).unwrap();
        let raw1 = serde_json::json!({"title":"a","lines":[{"label":"无线覆盖","class":"ap","qty":126}],"context":{"scene":"hotel"}}).to_string();
        let raw2 = serde_json::json!({"title":"b","lines":[{"label":"接入交换机","class":"switch","qty":2}],"parse_notes":["n1"]}).to_string();
        let merged = merge_demand_jsons(&[raw1, raw2]).expect("merge");
        let v: serde_json::Value = serde_json::from_str(&merged.demand_json).unwrap();
        assert_eq!(v["lines"].as_array().unwrap().len(), 2);
        assert_eq!(v["context"]["scene"], "hotel");
        assert_eq!(merged.status, "parsed");
        let _ = v1;
    }
}
