//! B 版原生 XLSX 生成：不依赖系统 Python / openpyxl / 仓库脚本。
//!
//! 输入是 core `export_plan_excel_csv_with_refinement` 生成的九列 CSV；
//! 输出结构与原 `scripts/export_xlsx.py --view workbook` 对齐：
//! 一个「汇总」页 + 一个档位页，均为九列表头、明细行、空行、合计行。
//! 使用 zip(crate) 仅做 OOXML 打包，不引入业务数据或外部进程。

use std::io::Write;
use std::path::Path;

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

pub const WORKBOOK_HEADER: [&str; 9] = [
    "层",
    "型号",
    "数量",
    "单价",
    "成本价",
    "金额",
    "满足情况",
    "偏离说明",
    "缺口处置",
];

fn tier_label(tier_key: &str) -> &str {
    match tier_key {
        "economy" | "经济" => "经济档",
        "balanced" | "均衡" => "均衡档",
        "performance" | "性能" => "性能档",
        other => other,
    }
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if (c as u32) < 0x20 && c != '\t' && c != '\n' && c != '\r' => {}
            c => out.push(c),
        }
    }
    out
}

/// RFC 4180 CSV 解析（支持引号内逗号 / 换行 / 双引号转义）。
pub fn parse_csv(text: &str) -> Result<Vec<Vec<String>>, String> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if in_quotes => {
                if chars.peek() == Some(&'"') {
                    cell.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                }
            }
            '"' if cell.is_empty() => in_quotes = true,
            ',' if !in_quotes => {
                row.push(std::mem::take(&mut cell));
            }
            '\r' if !in_quotes => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                row.push(std::mem::take(&mut cell));
                if !(row.len() == 1 && row[0].is_empty()) {
                    rows.push(std::mem::take(&mut row));
                } else {
                    row.clear();
                }
            }
            '\n' if !in_quotes => {
                row.push(std::mem::take(&mut cell));
                if !(row.len() == 1 && row[0].is_empty()) {
                    rows.push(std::mem::take(&mut row));
                } else {
                    row.clear();
                }
            }
            other => cell.push(other),
        }
    }
    if in_quotes {
        return Err("CSV 引号未闭合".into());
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        if !(row.len() == 1 && row[0].is_empty()) {
            rows.push(row);
        }
    }
    Ok(rows)
}

fn col_letter(mut idx: usize) -> String {
    // idx 从 1 开始
    let mut s = String::new();
    while idx > 0 {
        let rem = (idx - 1) % 26;
        s.insert(0, (b'A' + rem as u8) as char);
        idx = (idx - 1) / 26;
    }
    s
}

#[derive(Clone)]
enum Cell {
    Text(String),
    Number(f64),
}

fn parse_num(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn sheet_xml(rows: &[Vec<Cell>], col_widths: &[usize], wrap_model_col: bool) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
    );
    xml.push_str("<cols>");
    for (i, w) in col_widths.iter().enumerate() {
        let width = (*w as f64 * 1.6).clamp(8.0, if i == 1 { 60.0 } else { 40.0 });
        xml.push_str(&format!(
            "<col min=\"{}\" max=\"{}\" width=\"{:.1}\" customWidth=\"1\"/>",
            i + 1,
            i + 1,
            width
        ));
    }
    xml.push_str("</cols><sheetData>");
    for (ri, row) in rows.iter().enumerate() {
        let rnum = ri + 1;
        xml.push_str(&format!("<row r=\"{rnum}\">"));
        for (ci, cell) in row.iter().enumerate() {
            let r = format!("{}{}", col_letter(ci + 1), rnum);
            let style = if ri == 0 {
                1
            } else if wrap_model_col && ci == 1 {
                2
            } else if matches!(cell, Cell::Text(t) if t == "合计") {
                3
            } else {
                0
            };
            match cell {
                Cell::Text(s) => {
                    xml.push_str(&format!(
                        "<c r=\"{r}\" s=\"{style}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
                        xml_escape(s)
                    ));
                }
                Cell::Number(v) => {
                    let text = if (v - v.round()).abs() < 1e-9 {
                        format!("{}", v.round() as i64)
                    } else {
                        format!("{v:.2}")
                    };
                    xml.push_str(&format!("<c r=\"{r}\" s=\"{style}\"><v>{text}</v></c>"));
                }
            }
        }
        xml.push_str("</row>");
    }
    xml.push_str("</sheetData></worksheet>");
    xml
}

fn col_widths(rows: &[Vec<Cell>]) -> Vec<usize> {
    let mut widths = vec![8usize; WORKBOOK_HEADER.len()];
    for row in rows {
        for (i, c) in row.iter().enumerate().take(widths.len()) {
            let len = match c {
                Cell::Text(s) => s.chars().count(),
                Cell::Number(v) => format!("{v}").chars().count(),
            };
            widths[i] = widths[i].max(len);
        }
    }
    widths
}

fn to_summary_rows(rows: &[Vec<String>]) -> Result<Vec<Vec<Cell>>, String> {
    let mut out: Vec<Vec<Cell>> = Vec::new();
    let mut total = 0.0f64;
    for (i, r) in rows.iter().enumerate() {
        if r.len() != WORKBOOK_HEADER.len() {
            return Err(format!("CSV 第 {} 行列数不对：{}（应为 9）", i + 1, r.len()));
        }
        if i == 0 {
            out.push(r.iter().cloned().map(Cell::Text).collect());
            continue;
        }
        let qty = parse_num(&r[2]).map(|v| Cell::Number(v.round())).unwrap_or_else(|| Cell::Text(r[2].clone()));
        let unit_price = parse_num(&r[3]).map(Cell::Number).unwrap_or_else(|| Cell::Text(r[3].clone()));
        let unit_cost = parse_num(&r[4]).map(Cell::Number).unwrap_or_else(|| Cell::Text(r[4].clone()));
        let amount = parse_num(&r[5]);
        if let Some(v) = amount {
            total += v;
        }
        out.push(vec![
            Cell::Text(r[0].clone()),
            Cell::Text(r[1].clone()),
            qty,
            unit_price,
            unit_cost,
            match amount {
                Some(v) => Cell::Number(v),
                None => Cell::Text(String::new()),
            },
            Cell::Text(r[6].clone()),
            Cell::Text(r[7].clone()),
            Cell::Text(r[8].clone()),
        ]);
    }
    // 汇总末尾：空行 + 合计（金额在第 6 列）
    out.push(Vec::new());
    let mut foot = vec![Cell::Text(String::new()); WORKBOOK_HEADER.len()];
    foot[0] = Cell::Text("合计".into());
    foot[5] = Cell::Number((total * 100.0).round() / 100.0);
    out.push(foot);
    Ok(out)
}

fn build_workbook_xml(sheet_names: &[String]) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" \
         xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>",
    );
    for (i, name) in sheet_names.iter().enumerate() {
        xml.push_str(&format!(
            "<sheet name=\"{}\" sheetId=\"{}\" r:id=\"rId{}\"/>",
            xml_escape(name),
            i + 1,
            i + 1
        ));
    }
    xml.push_str("</sheets></workbook>");
    xml
}

fn build_workbook_rels(n: usize) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    );
    for i in 1..=n {
        xml.push_str(&format!(
            "<Relationship Id=\"rId{i}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{i}.xml\"/>"
        ));
    }
    xml.push_str(&format!(
        "<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>",
        n + 1
    ));
    xml.push_str("</Relationships>");
    xml
}

fn build_content_types(n: usize) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
         <Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\
         <Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>",
    );
    for i in 1..=n {
        xml.push_str(&format!(
            "<Override PartName=\"/xl/worksheets/sheet{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"
        ));
    }
    xml.push_str("</Types>");
    xml
}

const ROOT_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;

const STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
<fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><name val="Calibri"/></font></fonts>
<fills count="3"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill><fill><patternFill patternType="solid"><fgColor rgb="FFEEF3FA"/><bgColor indexed="64"/></patternFill></fill></fills>
<borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>
<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
<cellXfs count="4">
<xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
<xf numFmtId="0" fontId="1" fillId="2" borderId="0" xfId="0" applyFont="1" applyFill="1" applyAlignment="1"><alignment horizontal="center"/></xf>
<xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0" applyAlignment="1"><alignment wrapText="1" vertical="top"/></xf>
<xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/>
</cellXfs>
<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles>
</styleSheet>"#;

/// 把 core 的九列 workbook CSV 写成 XLSX。目标文件原子替换，失败不留半成品。
pub fn write_workbook_from_csv(csv_text: &str, tier_key: &str, out_path: &Path) -> Result<(), String> {
    let scrubbed = csv_text.trim_start_matches('\u{feff}');
    let rows = parse_csv(scrubbed)?;
    if rows.is_empty() {
        return Err("导出数据为空".into());
    }
    let header: Vec<String> = rows[0].iter().map(|s| s.trim().to_string()).collect();
    if header != WORKBOOK_HEADER {
        return Err(format!("导出表头不符合 D-830 九列：{header:?}"));
    }
    let body = &rows[1..];
    let label = tier_label(tier_key).to_string();

    // 档位页：表头+原始明细字符串+空行+合计
    let mut tier_rows: Vec<Vec<Cell>> = body
        .iter()
        .map(|r| r.iter().cloned().map(Cell::Text).collect())
        .collect();
    let mut amount_sum = 0.0f64;
    for r in body {
        if r.len() != WORKBOOK_HEADER.len() {
            return Err(format!("CSV 明细行列数不对：{}（应为 9）", r.len()));
        }
        if let Some(v) = parse_num(&r[5]) {
            amount_sum += v;
        }
    }
    let header_cells: Vec<Cell> = WORKBOOK_HEADER.iter().map(|s| Cell::Text((*s).into())).collect();
    let mut tier_sheet = vec![header_cells.clone()];
    tier_sheet.append(&mut tier_rows);
    tier_sheet.push(Vec::new());
    let mut foot = vec![Cell::Text(String::new()); WORKBOOK_HEADER.len()];
    foot[0] = Cell::Text("合计".into());
    foot[5] = Cell::Number((amount_sum * 100.0).round() / 100.0);
    tier_sheet.push(foot);

    // 汇总页：表头+转换后的数值列明细+空行+合计
    let mut combined = vec![header.clone()];
    combined.extend(body.iter().cloned());
    let summary_rows = to_summary_rows(&combined)?;

    let sheet_names = vec!["汇总".to_string(), label.clone()];
    let sheets = vec![
        sheet_xml(&summary_rows, &col_widths(&summary_rows), true),
        sheet_xml(&tier_sheet, &col_widths(&tier_sheet), true),
    ];

    let tmp = out_path.with_file_name(format!(
        "{}.tmp",
        out_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("export.xlsx")
    ));
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建导出目录失败：{e}"))?;
        }
    }
    let file = std::fs::File::create(&tmp).map_err(|e| format!("创建临时 Excel 失败：{e}"))?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let write_entry = |zip: &mut ZipWriter<std::fs::File>, name: &str, body: &str| -> Result<(), String> {
        zip.start_file(name, opts).map_err(|e| format!("写入 {name} 失败：{e}"))?;
        zip.write_all(body.as_bytes()).map_err(|e| format!("写入 {name} 失败：{e}"))
    };
    let result = (|| -> Result<(), String> {
        write_entry(&mut zip, "[Content_Types].xml", &build_content_types(sheets.len()))?;
        write_entry(&mut zip, "_rels/.rels", ROOT_RELS)?;
        write_entry(&mut zip, "xl/workbook.xml", &build_workbook_xml(&sheet_names))?;
        write_entry(&mut zip, "xl/_rels/workbook.xml.rels", &build_workbook_rels(sheets.len()))?;
        write_entry(&mut zip, "xl/styles.xml", STYLES)?;
        for (i, sheet) in sheets.iter().enumerate() {
            write_entry(&mut zip, &format!("xl/worksheets/sheet{}.xml", i + 1), sheet)?;
        }
        zip.finish().map_err(|e| format!("完成 Excel 打包失败：{e}"))?;
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    // Windows rename 不覆盖已有文件：先移除同名旧文件，再原子改名。
    if out_path.exists() {
        std::fs::remove_file(out_path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("无法覆盖旧文件 {}：{e}", out_path.display())
        })?;
    }
    std::fs::rename(&tmp, out_path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("保存 Excel 失败：{e}")
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quoted_csv() {
        let rows = parse_csv("a,b\n\"x,1\",\"he said \"\"hi\"\"\"\n").unwrap();
        assert_eq!(rows, vec![vec!["a".to_string(), "b".into()], vec!["x,1".into(), "he said \"hi\"".into()]]);
    }

    #[test]
    fn writes_valid_zip_workbook() {
        let dir = std::env::temp_dir().join(format!("ictwb-xlsx-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("out.xlsx");
        let csv = "层,型号,数量,单价,成本价,金额,满足情况,偏离说明,缺口处置\n接入,SKU-A（单台含子件：BOARD-A×2）,2,1000.00,700.00,2000.00,满足,,\n接入,SKU-B,1,300.00,未知（报价单无成本价）,300.00,偏离,上联速率不足,待确认\n";
        write_workbook_from_csv(csv, "economy", &out).unwrap();
        let f = std::fs::File::open(&out).unwrap();
        let mut archive = zip::ZipArchive::new(f).unwrap();
        assert!(archive.by_name("xl/workbook.xml").is_ok());
        assert!(archive.by_name("xl/worksheets/sheet1.xml").is_ok());
        assert!(archive.by_name("xl/worksheets/sheet2.xml").is_ok());
        let mut s = String::new();
        use std::io::Read;
        archive.by_name("xl/worksheets/sheet2.xml").unwrap().read_to_string(&mut s).unwrap();
        assert!(s.contains("2000.00") && s.contains("合计") && s.contains("经济档") == false);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
