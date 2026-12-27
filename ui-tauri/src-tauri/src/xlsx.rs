//! B 版原生 XLSX 生成：不依赖系统 Python / openpyxl / 仓库脚本。
//!
//! 输入是 core `export_plan_excel_csv_with_refinement` 生成的九列 CSV；
//! 输出单页「汇总」：九列表头、明细行、空行、合计行。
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

pub const SUBSTITUTION_TEMPLATE_HEADER: [&str; 6] = [
    "原型号",
    "替代型号",
    "关系类型",
    "适用范围",
    "差异说明",
    "来源",
];

/// 与软件内「新增替代关系」弹窗选项严格一致；模板列 C / D 用下拉框限制。
pub const SUBSTITUTION_RELATION_OPTIONS: [&str; 4] = [
    "等价",
    "升级 / 后继",
    "停产（可填待定）",
    "友商对应",
];
pub const SUBSTITUTION_SCOPE_OPTIONS: [&str; 2] = ["自动替换", "仅做提示"];

fn substitution_template_sheet_xml() -> String {
    let widths = [22usize, 22, 18, 16, 30, 14];
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><cols>",
    );
    for (i, w) in widths.iter().enumerate() {
        xml.push_str(&format!(
            "<col min=\"{}\" max=\"{}\" width=\"{w}\" customWidth=\"1\"/>",
            i + 1,
            i + 1
        ));
    }
    xml.push_str("</cols><sheetData>");
    let header = SUBSTITUTION_TEMPLATE_HEADER;
    xml.push_str("<row r=\"1\">");
    for (ci, text) in header.iter().enumerate() {
        let r = format!("{}{}", col_letter(ci + 1), 1);
        xml.push_str(&format!(
            "<c r=\"{r}\" s=\"1\" t=\"inlineStr\"><is><t>{}</t></is></c>",
            xml_escape(text)
        ));
    }
    xml.push_str("</row><row r=\"2\">");
    let sample = ["示例原型号", "示例替代型号", "等价", "自动替换", "差异说明", "用户新增"];
    for (ci, text) in sample.iter().enumerate() {
        let r = format!("{}{}", col_letter(ci + 1), 2);
        xml.push_str(&format!(
            "<c r=\"{r}\" s=\"0\" t=\"inlineStr\"><is><t>{}</t></is></c>",
            xml_escape(text)
        ));
    }
    xml.push_str("</row></sheetData>");

    let relation_list = format!("\"{}\"", SUBSTITUTION_RELATION_OPTIONS.join(","));
    let scope_list = format!("\"{}\"", SUBSTITUTION_SCOPE_OPTIONS.join(","));
    xml.push_str("<dataValidations count=\"2\">");
    xml.push_str(&format!(
        "<dataValidation type=\"list\" allowBlank=\"1\" showInputMessage=\"1\" showErrorMessage=\"1\" errorTitle=\"填写有误\" error=\"请从下拉列表选择\" promptTitle=\"关系类型\" prompt=\"请选择：等价 / 升级 / 后继 / 停产 / 友商对应\" sqref=\"C2:C1000\"><formula1>{}</formula1></dataValidation>",
        xml_escape(&relation_list)
    ));
    xml.push_str(&format!(
        "<dataValidation type=\"list\" allowBlank=\"1\" showInputMessage=\"1\" showErrorMessage=\"1\" errorTitle=\"填写有误\" error=\"请从下拉列表选择\" promptTitle=\"适用范围\" prompt=\"请选择：自动替换 / 仅做提示\" sqref=\"D2:D1000\"><formula1>{}</formula1></dataValidation>",
        xml_escape(&scope_list)
    ));
    xml.push_str("</dataValidations></worksheet>");
    xml
}

/// 生成替代关系模板 XLSX（C / D 两列带下拉校验）。目标文件原子替换。
pub fn write_substitution_template(out_path: &Path) -> Result<(), String> {
    let sheet_name = vec!["替代关系模板".to_string()];
    let sheets = vec![substitution_template_sheet_xml()];
    let tmp = out_path.with_file_name(format!(
        "{}.tmp",
        out_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("template.xlsx")
    ));
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建模板目录失败：{e}"))?;
        }
    }
    let file = std::fs::File::create(&tmp).map_err(|e| format!("创建临时模板失败：{e}"))?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let write_entry = |zip: &mut ZipWriter<std::fs::File>, name: &str, body: &str| -> Result<(), String> {
        zip.start_file(name, opts).map_err(|e| format!("写入 {name} 失败：{e}"))?;
        zip.write_all(body.as_bytes()).map_err(|e| format!("写入 {name} 失败：{e}"))
    };
    let result = (|| -> Result<(), String> {
        write_entry(&mut zip, "[Content_Types].xml", &build_content_types(sheets.len()))?;
        write_entry(&mut zip, "_rels/.rels", ROOT_RELS)?;
        write_entry(&mut zip, "xl/workbook.xml", &build_workbook_xml(&sheet_name))?;
        write_entry(&mut zip, "xl/_rels/workbook.xml.rels", &build_workbook_rels(sheets.len()))?;
        write_entry(&mut zip, "xl/styles.xml", STYLES)?;
        for (i, sheet) in sheets.iter().enumerate() {
            write_entry(&mut zip, &format!("xl/worksheets/sheet{}.xml", i + 1), sheet)?;
        }
        zip.finish().map_err(|e| format!("完成模板打包失败：{e}"))?;
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if out_path.exists() {
        std::fs::remove_file(out_path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("无法覆盖旧模板 {}：{e}", out_path.display())
        })?;
    }
    std::fs::rename(&tmp, out_path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("保存模板失败：{e}")
    })?;
    Ok(())
}

const SOURCE_APPEND_HEADER: [&str; 8] = [
    "型号",
    "数量",
    "单价",
    "成本价",
    "金额",
    "满足情况",
    "偏离说明",
    "缺口处置",
];

fn norm_header_cell(s: &str) -> String {
    s.trim()
        .replace([' ', '\u{3000}', '\n', '\r'], "")
        .trim_end_matches(['*', '：', ':'])
        .to_string()
}

fn source_name_header_matches(s: &str) -> bool {
    matches!(
        norm_header_cell(s).as_str(),
        "清单项目名称" | "设备名称" | "货物名称" | "产品名称" | "品名" | "物料名称" | "名称" | "工程名称"
    )
}

fn source_qty_header_matches(s: &str) -> bool {
    let t = norm_header_cell(s);
    t == "工程量"
        || t == "数量"
        || t == "台数"
        || t.starts_with("数量（")
        || t.starts_with("数量(")
}

fn plan_row_cells(plan: &[String]) -> [Cell; 8] {
    let qty = parse_num(&plan[2])
        .map(|v| Cell::Number(v.round()))
        .unwrap_or_else(|| Cell::Text(plan[2].clone()));
    let unit_price = parse_num(&plan[3])
        .map(Cell::Number)
        .unwrap_or_else(|| Cell::Text(plan[3].clone()));
    let unit_cost = parse_num(&plan[4])
        .map(Cell::Number)
        .unwrap_or_else(|| Cell::Text(plan[4].clone()));
    let amount = parse_num(&plan[5])
        .map(Cell::Number)
        .unwrap_or_else(|| Cell::Text(plan[5].clone()));
    [
        Cell::Text(plan[1].clone()),
        qty,
        unit_price,
        unit_cost,
        amount,
        Cell::Text(plan[6].clone()),
        Cell::Text(plan[7].clone()),
        Cell::Text(plan[8].clone()),
    ]
}

/// 用户拍板：上传表格要在原表上填写，不另做「汇总」表。
/// 输入是原表网格（旧 .xls 解析后的二维数组）和 core 九列 workbook CSV：
/// 原表已有列与行原样保留，右侧追加「型号/数量/单价/成本价/金额/满足情况/偏离说明/缺口处置」，
/// 引擎补充的原表没有的设备行接在同表最后一行下面。输出始终为 .xlsx（旧 .xls 转 xlsx 再填）。
pub fn write_filled_original_workbook(
    csv_text: &str,
    table_json: &str,
    source_name: &str,
    out_path: &Path,
) -> Result<(), String> {
    let scrubbed = csv_text.trim_start_matches('\u{feff}');
    let plan_rows = parse_csv(scrubbed)?;
    if plan_rows.is_empty() {
        return Err("导出数据为空".into());
    }
    let plan_header: Vec<String> = plan_rows[0].iter().map(|s| s.trim().to_string()).collect();
    if plan_header != WORKBOOK_HEADER {
        return Err(format!("导出表头不符合九列：{plan_header:?}"));
    }
    for (i, r) in plan_rows[1..].iter().enumerate() {
        if r.len() != WORKBOOK_HEADER.len() {
            return Err(format!("CSV 第 {} 行列数不对：{}（应为 9）", i + 2, r.len()));
        }
    }
    let table_rows: Vec<Vec<String>> =
        serde_json::from_str(table_json).map_err(|e| format!("原表网格数据读不了：{e}"))?;
    if table_rows.is_empty() {
        return Err("原表网格为空，无法在原表上填写".into());
    }
    let header_idx = table_rows
        .iter()
        .position(|r| r.iter().any(|c| source_name_header_matches(c)))
        .ok_or_else(|| "上传原表里没认出名称列（支持：清单项目名称 / 设备名称 / 货物名称 / 产品名称 / 品名 / 物料名称 / 名称 / 工程名称）".to_string())?;
    let name_col = table_rows[header_idx]
        .iter()
        .position(|c| source_name_header_matches(c))
        .unwrap();
    let qty_col = table_rows[header_idx]
        .iter()
        .position(|c| source_qty_header_matches(c));
    let orig_cols = table_rows
        .iter()
        .map(|r| r.len())
        .max()
        .unwrap_or(0)
        .max(name_col + 1);
    let total_cols = orig_cols + SOURCE_APPEND_HEADER.len();
    let last_nonempty = table_rows
        .iter()
        .rposition(|r| r.iter().any(|c| !c.trim().is_empty()))
        .unwrap_or(header_idx)
        .max(header_idx);
    let width = table_rows.iter().map(|r| r.len()).max().unwrap_or(0).max(total_cols);
    let mut out_rows: Vec<Vec<String>> = table_rows[..=last_nonempty]
        .iter()
        .map(|r| {
            let mut v = r.clone();
            v.resize(width, String::new());
            v
        })
        .collect();
    for (j, h) in SOURCE_APPEND_HEADER.iter().enumerate() {
        out_rows[header_idx][orig_cols + j] = (*h).to_string();
    }
    let mut used: Vec<bool> = vec![false; out_rows.len()];
    let mut supplemental: Vec<Vec<String>> = Vec::new();
    for plan in &plan_rows[1..] {
        let layer = plan[0].trim();
        let key = norm_header_cell(layer);
        let hits: Vec<usize> = (header_idx + 1..out_rows.len())
            .filter(|&ri| !used[ri] && norm_header_cell(&out_rows[ri][name_col]) == key)
            .collect();
        if hits.len() == 1 {
            let ri = hits[0];
            used[ri] = true;
            for (j, cell) in plan_row_cells(plan).into_iter().enumerate() {
                out_rows[ri][orig_cols + j] = match cell {
                    Cell::Text(s) => s,
                    Cell::Number(v) => {
                        if (v - v.round()).abs() < 1e-9 {
                            format!("{}", v.round() as i64)
                        } else {
                            format!("{v:.2}")
                        }
                    }
                };
            }
            continue;
        }
        let mut row = vec![String::new(); width];
        row[name_col] = layer.to_string();
        if let Some(qc) = qty_col {
            if qc < orig_cols {
                row[qc] = plan[2].clone();
            }
        }
        let vals = [
            plan[1].clone(),
            plan[2].clone(),
            plan[3].clone(),
            plan[4].clone(),
            plan[5].clone(),
            plan[6].clone(),
            plan[7].clone(),
            plan[8].clone(),
        ];
        for (j, v) in vals.into_iter().enumerate() {
            row[orig_cols + j] = v;
        }
        supplemental.push(row);
    }
    out_rows.extend(supplemental);

    let cells: Vec<Vec<Cell>> = out_rows
        .into_iter()
        .enumerate()
        .map(|(ri, r)| {
            r.into_iter()
                .enumerate()
                .map(|(ci, s)| {
                    // 追加列的数量/价格/金额按数字写入，原表已有单元格保留文本不改。
                    if ri > header_idx && ci >= orig_cols && matches!(ci - orig_cols, 1 | 2 | 3 | 4) {
                        parse_num(&s).map(Cell::Number).unwrap_or(Cell::Text(s))
                    } else {
                        Cell::Text(s)
                    }
                })
                .collect()
        })
        .collect();
    let widths = col_widths(&cells);
    let sheet = sheet_xml(&cells, &widths, false);
    let mut sheet_name: String = std::path::Path::new(source_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("报价单")
        .chars()
        .filter(|c| !matches!(c, '[' | ']' | ':' | '*' | '?' | '/' | '\\'))
        .take(31)
        .collect();
    if sheet_name.trim().is_empty() {
        sheet_name = "报价单".into();
    }
    let sheet_names = vec![sheet_name];
    let sheets = vec![sheet];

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


// ============================================================================
// 原表保护（D-770 / D-771 / D-926）：直接编辑上传的 .xlsx 包内第一张工作表
// ============================================================================

fn build_fill_table(
    csv_text: &str,
    table_json: &str,
) -> Result<(Vec<Vec<String>>, usize, usize, usize, Option<usize>, usize), String> {
    let scrubbed = csv_text.trim_start_matches('\u{feff}');
    let plan_rows = parse_csv(scrubbed)?;
    if plan_rows.is_empty() {
        return Err("导出数据为空".into());
    }
    let plan_header: Vec<String> = plan_rows[0].iter().map(|s| s.trim().to_string()).collect();
    if plan_header != WORKBOOK_HEADER {
        return Err(format!("导出表头不符合九列：{plan_header:?}"));
    }
    for (i, r) in plan_rows[1..].iter().enumerate() {
        if r.len() != WORKBOOK_HEADER.len() {
            return Err(format!("CSV 第 {} 行列数不对：{}（应为 9）", i + 2, r.len()));
        }
    }
    let table_rows: Vec<Vec<String>> =
        serde_json::from_str(table_json).map_err(|e| format!("原表网格数据读不了：{e}"))?;
    if table_rows.is_empty() {
        return Err("原表网格为空，无法在原表上填写".into());
    }
    let header_idx = table_rows
        .iter()
        .position(|r| r.iter().any(|c| source_name_header_matches(c)))
        .ok_or_else(|| "上传原表里没认出名称列（支持：清单项目名称 / 设备名称 / 货物名称 / 产品名称 / 品名 / 物料名称 / 名称 / 工程名称）".to_string())?;
    let name_col = table_rows[header_idx]
        .iter()
        .position(|c| source_name_header_matches(c))
        .unwrap();
    let qty_col = table_rows[header_idx]
        .iter()
        .position(|c| source_qty_header_matches(c));
    let orig_cols = table_rows
        .iter()
        .map(|r| r.len())
        .max()
        .unwrap_or(0)
        .max(name_col + 1);
    let last_nonempty = table_rows
        .iter()
        .rposition(|r| r.iter().any(|c| !c.trim().is_empty()))
        .unwrap_or(header_idx)
        .max(header_idx);
    let width = table_rows.iter().map(|r| r.len()).max().unwrap_or(0).max(orig_cols + SOURCE_APPEND_HEADER.len());
    let mut out_rows: Vec<Vec<String>> = table_rows[..=last_nonempty]
        .iter()
        .map(|r| {
            let mut v = r.clone();
            v.resize(width, String::new());
            v
        })
        .collect();
    for (j, h) in SOURCE_APPEND_HEADER.iter().enumerate() {
        out_rows[header_idx][orig_cols + j] = (*h).to_string();
    }
    let mut used: Vec<bool> = vec![false; out_rows.len()];
    let mut supplemental: Vec<Vec<String>> = Vec::new();
    for plan in &plan_rows[1..] {
        let layer = plan[0].trim();
        let key = norm_header_cell(layer);
        let hits: Vec<usize> = (header_idx + 1..out_rows.len())
            .filter(|&ri| !used[ri] && norm_header_cell(&out_rows[ri][name_col]) == key)
            .collect();
        if hits.len() == 1 {
            let ri = hits[0];
            used[ri] = true;
            for (j, cell) in plan_row_cells(plan).into_iter().enumerate() {
                out_rows[ri][orig_cols + j] = match cell {
                    Cell::Text(s) => s,
                    Cell::Number(v) => {
                        if (v - v.round()).abs() < 1e-9 {
                            format!("{}", v.round() as i64)
                        } else {
                            format!("{v:.2}")
                        }
                    }
                };
            }
            continue;
        }
        let mut row = vec![String::new(); width];
        row[name_col] = layer.to_string();
        if let Some(qc) = qty_col {
            if qc < orig_cols {
                row[qc] = plan[2].clone();
            }
        }
        let vals = [
            plan[1].clone(),
            plan[2].clone(),
            plan[3].clone(),
            plan[4].clone(),
            plan[5].clone(),
            plan[6].clone(),
            plan[7].clone(),
            plan[8].clone(),
        ];
        for (j, v) in vals.into_iter().enumerate() {
            row[orig_cols + j] = v;
        }
        supplemental.push(row);
    }
    out_rows.extend(supplemental);
    Ok((out_rows, header_idx, orig_cols, name_col, qty_col, last_nonempty))
}

#[derive(Clone)]
struct SheetCell {
    col: usize,
    style: Option<String>,
    value: Cell,
}

fn col_index_from_ref(r: &str) -> Option<usize> {
    let letters: String = r.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    if letters.is_empty() {
        return None;
    }
    let mut idx = 0usize;
    for c in letters.chars() {
        idx = idx * 26 + (c.to_ascii_uppercase() as u8 - b'A' + 1) as usize;
    }
    Some(idx)
}

fn attr_value(tag: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let pos = tag.find(&needle)? + needle.len();
    let rest = &tag[pos..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn style_from_tag(tag: &str) -> Option<String> {
    attr_value(tag, "s")
}

fn make_cell_xml(r: &str, cell: &SheetCell) -> String {
    let style = cell.style.as_deref().map(|s| format!(" s=\"{s}\"")).unwrap_or_default();
    match &cell.value {
        Cell::Text(t) if t.is_empty() => String::new(),
        Cell::Text(t) => format!(
            "<c r=\"{r}\"{style} t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
            xml_escape(t)
        ),
        Cell::Number(v) => {
            let num = if (v - v.round()).abs() < 1e-9 {
                format!("{}", v.round() as i64)
            } else {
                format!("{v:.10}").trim_end_matches('0').trim_end_matches('.').to_string()
            };
            format!("<c r=\"{r}\"{style}><v>{num}</v></c>")
        }
    }
}

fn edit_row_xml(row: &str, row_num: usize, cells: &[SheetCell]) -> String {
    // 去掉旧 spans，避免列扩展后范围过窄。
    let mut open_end = row.find('>').unwrap_or(row.len());
    let self_closing = row[..=open_end.min(row.len() - 1)].trim_end().ends_with("/>");
    let mut tag = if self_closing && open_end > 0 {
        let mut t = row[..open_end].trim_end().trim_end_matches('/').trim_end().to_string();
        t.push('>');
        t
    } else {
        row[..=open_end].to_string()
    };
    if let Some(sp) = tag.find(" spans=\"") {
        if let Some(end_rel) = tag[sp + 7..].find('"') {
            let end = sp + 7 + end_rel + 1;
            tag.replace_range(sp..end, "");
        }
    }
    let inner = if self_closing {
        String::new()
    } else {
        let end = row.rfind("</row>").unwrap_or(row.len());
        row[open_end + 1..end].to_string()
    };
    // 切出已有单元格。
    let mut items: Vec<(usize, String, Option<String>, String)> = Vec::new(); // col, full xml, style, ref
    let mut pos = 0usize;
    while let Some(rel) = inner[pos..].find("<c ") {
        let start = pos + rel;
        let Some(gt_rel) = inner[start..].find('>') else { break };
        let gt = start + gt_rel;
        let start_tag = &inner[start..=gt];
        let self_c = start_tag.ends_with("/>");
        let end = if self_c {
            gt + 1
        } else {
            inner[gt + 1..]
                .find("</c>")
                .map(|e| gt + 1 + e + 4)
                .unwrap_or(inner.len())
        };
        let full = inner[start..end].to_string();
        let r = attr_value(start_tag, "r").unwrap_or_default();
        if let Some(col) = col_index_from_ref(&r) {
            items.push((col, full, style_from_tag(start_tag), r));
        }
        pos = end;
    }
    for cell in cells {
        if let Some(existing) = items.iter_mut().find(|it| it.0 == cell.col) {
            let r = format!("{}{}", col_letter(cell.col), row_num);
            let mut c = cell.clone();
            if c.style.is_none() {
                c.style = existing.2.clone();
            }
            let xml = make_cell_xml(&r, &c);
            if !xml.is_empty() {
                existing.1 = xml;
            }
        } else {
            let r = format!("{}{}", col_letter(cell.col), row_num);
            let xml = make_cell_xml(&r, cell);
            if !xml.is_empty() {
                items.push((cell.col, xml, cell.style.clone(), r));
            }
        }
    }
    items.sort_by_key(|it| it.0);
    let body: String = items.into_iter().map(|it| it.1).collect();
    format!("{tag}{body}</row>")
}

struct RowSpan {
    row_num: usize,
    start: usize,
    end: usize,
    xml: String,
}

fn parse_sheet_rows(sheet: &str) -> (usize, usize, Vec<RowSpan>) {
    let sd_start = sheet.find("<sheetData").map(|p| {
        sheet[p..].find('>').map(|q| p + q + 1).unwrap_or(p)
    }).unwrap_or(0);
    let sd_end = sheet.find("</sheetData>").unwrap_or(sheet.len());
    let mut rows = Vec::new();
    let data = &sheet[sd_start..sd_end];
    let mut pos = 0usize;
    while let Some(rel) = data[pos..].find("<row") {
        let start = pos + rel;
        // ensure it's <row  or <row>
        let after = &data[start + 4..];
        if !after.starts_with(' ') && !after.starts_with('>') && !after.starts_with('/') {
            pos = start + 4;
            continue;
        }
        let Some(gt_rel) = data[start..].find('>') else { break };
        let gt = start + gt_rel;
        let self_c = data[start..=gt].ends_with("/>");
        let end = if self_c {
            gt + 1
        } else {
            data[gt + 1..]
                .find("</row>")
                .map(|e| gt + 1 + e + 6)
                .unwrap_or(data.len())
        };
        let xml = data[start..end].to_string();
        let open = data[start..=gt].to_string();
        if let Some(r) = attr_value(&open, "r").and_then(|v| v.parse::<usize>().ok()) {
            rows.push(RowSpan {
                row_num: r,
                start: sd_start + start,
                end: sd_start + end,
                xml,
            });
        }
        pos = end;
    }
    (sd_start, sd_end, rows)
}

fn update_dimension(sheet: &str, max_row: usize, max_col: usize) -> String {
    let Some(pos) = sheet.find("<dimension") else { return sheet.to_string() };
    let Some(rel_end) = sheet[pos..].find("/>") else { return sheet.to_string() };
    let end = pos + rel_end + 2;
    let tag = &sheet[pos..end];
    let Some(old_ref) = attr_value(tag, "ref") else { return sheet.to_string() };
    let (start_ref, end_ref) = old_ref.split_once(':').map(|(a, b)| (a, b)).unwrap_or((old_ref.as_str(), old_ref.as_str()));
    let start_col = col_index_from_ref(start_ref).unwrap_or(1);
    let end_col = col_index_from_ref(end_ref).unwrap_or(start_col).max(max_col);
    let start_row: usize = start_ref.chars().filter(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(1);
    let end_row: usize = end_ref.chars().filter(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(1);
    let new_ref = format!(
        "{}{}:{}{}",
        col_letter(start_col),
        start_row,
        col_letter(end_col),
        end_row.max(max_row)
    );
    let new_tag = tag.replacen(&format!("ref=\"{old_ref}\""), &format!("ref=\"{new_ref}\""), 1);
    format!("{}{}{}", &sheet[..pos], new_tag, &sheet[end..])
}

fn first_sheet_entry_name(entries: &[(String, Vec<u8>)]) -> String {
    let get = |name: &str| entries.iter().find(|(n, _)| n == name).map(|(_, b)| String::from_utf8_lossy(b).to_string());
    let wb = get("xl/workbook.xml").unwrap_or_default();
    let rels = get("xl/_rels/workbook.xml.rels").unwrap_or_default();
    let mut rid = None;
    if let Some(pos) = wb.find("<sheet") {
        let end = wb[pos..].find('>').map(|q| pos + q + 1).unwrap_or(wb.len());
        rid = attr_value(&wb[pos..end], "r:id").or_else(|| attr_value(&wb[pos..end], "id"));
    }
    if let Some(rid) = rid {
        let needle = format!("Id=\"{rid}\"");
        if let Some(p) = rels.find(&needle) {
            let tag_start = rels[..p].rfind("<Relationship").unwrap_or(p);
            if let Some(tag_end) = rels[tag_start..].find("/>") {
                let tag = &rels[tag_start..tag_start + tag_end + 2];
                if let Some(target) = attr_value(tag, "Target") {
                    let t = target.trim_start_matches('/').replace('\\', "/");
                    return if t.starts_with("xl/") { t } else { format!("xl/{t}") };
                }
            }
        }
    }
    "xl/worksheets/sheet1.xml".into()
}

fn risky_parts(entries: &[(String, Vec<u8>)]) -> Vec<String> {
    let mut hits = Vec::new();
    for (name, _) in entries {
        let n = name.to_ascii_lowercase();
        let hit = if n.starts_with("xl/charts/") || n.starts_with("xl/chartsheets/") {
            Some("图表")
        } else if n.starts_with("xl/drawings/") || n.starts_with("xl/media/") {
            Some("图片/绘图对象")
        } else if n.starts_with("xl/embeddings/") || n.contains("vbaproject.bin") {
            Some("嵌入对象/宏")
        } else if n.starts_with("xl/activex/") || n.starts_with("xl/ctrlprops/") {
            Some("ActiveX 控件")
        } else if n.starts_with("xl/pivottables/") || n.starts_with("xl/pivotcache/") || n.starts_with("xl/pivotcaches/") {
            Some("数据透视表")
        } else if n.starts_with("xl/comments") || n.starts_with("xl/threadedcomments/") {
            Some("批注")
        } else if n.starts_with("xl/tables/") {
            Some("表格对象")
        } else {
            None
        };
        if let Some(kind) = hit {
            if !hits.iter().any(|h| h == kind) {
                hits.push(kind.to_string());
            }
        }
    }
    hits
}

/// 在原 .xlsx 上直接写入追加列与补充行：保留原样式、公式、合并单元格与其他部件；
/// 原表含图表/图片/透视表/批注/ActiveX 等按 D-771 明确阻断，不静默破坏。
pub fn write_filled_original_workbook_preserving(
    csv_text: &str,
    table_json: &str,
    original_bytes: &[u8],
    out_path: &Path,
) -> Result<(), String> {
    use std::io::Read;
    let (out_rows, header_idx, orig_cols, name_col, qty_col, last_nonempty) =
        build_fill_table(csv_text, table_json)?;
    let cursor = std::io::Cursor::new(original_bytes);
    let mut archive = zip::ZipArchive::new(cursor)
        .map_err(|e| format!("上传的 Excel 不是有效的 .xlsx 文件：{e}"))?;
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    for i in 0..archive.len() {
        let mut f = archive.by_index(i).map_err(|e| format!("读取原 Excel 内文件失败：{e}"))?;
        let name = f.name().map_err(|e| format!("读取原 Excel 文件名失败：{e}"))?.to_string();
        let mut buf = Vec::new();
        f.read_to_end(&mut buf).map_err(|e| format!("读取原 Excel 内容失败：{e}"))?;
        entries.push((name, buf));
    }
    if entries.iter().any(|(n, _)| n == "xl/workbook.bin") {
        return Err("上传的是二进制工作簿（.xlsb），当前只支持 .xlsx 原表保留；请另存为 .xlsx 后再试".into());
    }
    let risks = risky_parts(&entries);
    if !risks.is_empty() {
        return Err(format!(
            "上传原表含{}；按原表保护口径不能直接改写（可能破坏这些内容）。请在 Excel 中另存一份不含这些元素的副本后再上传导出",
            risks.join("、")
        ));
    }
    let sheet_name = first_sheet_entry_name(&entries);
    let sheet_idx = entries
        .iter()
        .position(|(n, _)| n == &sheet_name)
        .or_else(|| {
            let mut cands: Vec<usize> = entries
                .iter()
                .enumerate()
                .filter(|(_, (n, _))| n.starts_with("xl/worksheets/sheet") && n.ends_with(".xml"))
                .map(|(i, _)| i)
                .collect();
            cands.sort();
            cands.first().copied()
        })
        .ok_or_else(|| "原 Excel 里找不到工作表".to_string())?;
    let sheet_xml = String::from_utf8(entries[sheet_idx].1.clone())
        .map_err(|_| "原 Excel 工作表不是 UTF-8 XML，无法安全改写".to_string())?;
    let (sd_start, sd_end, rows) = parse_sheet_rows(&sheet_xml);
    let max_existing_row = rows.iter().map(|r| r.row_num).max().unwrap_or(0);
    let max_col = orig_cols + SOURCE_APPEND_HEADER.len();
    let start_supp = max_existing_row.max(last_nonempty + 1) + 1; // 1-based

    // 收集修改：对已有行做局部改写；补充行统一追加。
    let mut edits: Vec<(usize, Vec<SheetCell>)> = Vec::new(); // index in rows, cells
    let find_row_idx = |row_num: usize| rows.iter().position(|r| r.row_num == row_num);
    let row_style = |row_num: usize, col: usize| -> Option<String> {
        let r = rows.iter().find(|r| r.row_num == row_num)?;
        let r_inner = &r.xml;
        let target = format!("{}{}", col_letter(col), row_num);
        let pos = r_inner.find(&format!("r=\"{target}\""))?;
        let tag_start = r_inner[..pos].rfind("<c ").unwrap_or(0);
        let tag_end = r_inner[pos..].find('>').map(|q| pos + q + 1).unwrap_or(r_inner.len());
        style_from_tag(&r_inner[tag_start..tag_end])
    };
    let header_row_num = header_idx + 1;
    let header_style = row_style(header_row_num, name_col + 1);
    let last_data_row_num = last_nonempty + 1;
    let data_style = row_style(last_data_row_num, name_col + 1).or_else(|| header_style.clone());

    // 1) 表头追加列
    {
        let mut cells = Vec::new();
        for (j, h) in SOURCE_APPEND_HEADER.iter().enumerate() {
            let col = orig_cols + j + 1;
            cells.push(SheetCell {
                col,
                style: header_style.clone(),
                value: Cell::Text((*h).to_string()),
            });
        }
        match find_row_idx(header_row_num) {
            Some(ri) => edits.push((ri, cells)),
            None => {
                // 表头行理论上存在；若表头在合并行等情况找不到，则新建行
                let ri_insert = rows.iter().position(|r| r.row_num > header_row_num).unwrap_or(rows.len());
                let _ = ri_insert;
                edits.push((usize::MAX, cells));
            }
        }
    }
    // 2) 已有匹配行的追加列（仅写非空，原表已有单元格不动）
    for ri in 0..=last_nonempty {
        let row_num = ri + 1;
        if row_num == header_row_num {
            continue;
        }
        let mut cells = Vec::new();
        let base_style = row_style(row_num, name_col + 1).or_else(|| header_style.clone());
        for j in 0..SOURCE_APPEND_HEADER.len() {
            let data_col = orig_cols + j;
            let s = out_rows.get(ri).and_then(|r| r.get(data_col)).cloned().unwrap_or_default();
            if s.is_empty() {
                continue;
            }
            let val = if matches!(j, 1 | 2 | 3 | 4) {
                parse_num(&s).map(Cell::Number).unwrap_or_else(|| Cell::Text(s.clone()))
            } else {
                Cell::Text(s.clone())
            };
            cells.push(SheetCell { col: data_col + 1, style: base_style.clone(), value: val });
        }
        if !cells.is_empty() {
            if let Some(idx) = find_row_idx(row_num) {
                edits.push((idx, cells));
            }
        }
    }
    // 3) 补充行（接在最后一行下面）
    let mut new_rows_xml = String::new();
    for (k, ri) in (last_nonempty + 1..out_rows.len()).enumerate() {
        let row_num = start_supp + k;
        let mut cells = Vec::new();
        for (col, s) in out_rows[ri].iter().enumerate() {
            if s.is_empty() {
                continue;
            }
            if col != name_col && Some(col) != qty_col && col < orig_cols {
                continue;
            }
            let is_num = (col >= orig_cols && matches!(col - orig_cols, 1 | 2 | 3 | 4))
                || (Some(col) == qty_col && parse_num(s).is_some());
            let value = if is_num {
                parse_num(s).map(Cell::Number).unwrap_or_else(|| Cell::Text(s.clone()))
            } else {
                Cell::Text(s.clone())
            };
            cells.push(SheetCell { col: col + 1, style: data_style.clone(), value });
        }
        let row_tag = format!("<row r=\"{row_num}\">");
        new_rows_xml.push_str(&edit_row_xml(
            &format!("{row_tag}</row>"),
            row_num,
            &cells,
        ));
    }

    // 应用已有行编辑（从后往前，避免偏移）
    edits.sort_by(|a, b| b.0.cmp(&a.0));
    let mut new_sheet = sheet_xml.clone();
    for (ri, cells) in edits {
        if ri == usize::MAX {
            // 找不到表头行时，插到 sheetData 末尾不覆盖任何现有行；追加列仍可被识别
            let row_num = max_existing_row + 1 + out_rows.len();
            new_rows_xml.insert_str(
                0,
                &edit_row_xml(&format!("<row r=\"{row_num}\"></row>"), row_num, &cells),
            );
            continue;
        }
        let span = &rows[ri];
        let new_row = edit_row_xml(&span.xml, span.row_num, &cells);
        new_sheet.replace_range(span.start..span.end, &new_row);
    }
    if !new_rows_xml.is_empty() {
        if let Some(pos) = new_sheet.rfind("</sheetData>") {
            new_sheet.insert_str(pos, &new_rows_xml);
        } else {
            return Err("原 Excel 工作表缺少 sheetData，无法写入".into());
        }
    }
    let _ = sd_start;
    let _ = sd_end;
    let final_max_row = rows.iter().map(|r| r.row_num).max().unwrap_or(0)
        .max(last_nonempty + 1)
        .max(start_supp + out_rows.len().saturating_sub(last_nonempty + 2));
    new_sheet = update_dimension(&new_sheet, final_max_row, max_col);
    entries[sheet_idx].1 = new_sheet.into_bytes();

    // 写临时文件并原子替换
    let tmp = out_path.with_file_name(format!(
        "{}.tmp",
        out_path.file_name().and_then(|s| s.to_str()).unwrap_or("export.xlsx")
    ));
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建导出目录失败：{e}"))?;
        }
    }
    {
        let file = std::fs::File::create(&tmp).map_err(|e| format!("创建临时 Excel 失败：{e}"))?;
        let mut zip = ZipWriter::new(file);
        for (name, body) in &entries {
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            zip.start_file(name, opts).map_err(|e| format!("写入 {name} 失败：{e}"))?;
            zip.write_all(body).map_err(|e| format!("写入 {name} 失败：{e}"))?;
        }
        zip.finish().map_err(|e| format!("完成 Excel 打包失败：{e}"))?;
    }
    // 写后核对：除被编辑的工作表外，原包内所有部件必须逐字节保留。
    {
        let bytes = std::fs::read(&tmp).map_err(|e| format!("读回导出的 Excel 失败：{e}"))?;
        let mut check = zip::ZipArchive::new(std::io::Cursor::new(bytes))
            .map_err(|e| format!("校验导出的 Excel 失败：{e}"))?;
        for (name, body) in &entries {
            if name == &entries[sheet_idx].0 {
                continue;
            }
            let mut buf = Vec::new();
            check
                .by_name(name)
                .map_err(|_| format!("校验失败：导出后缺少原表部件 {name}"))?
                .read_to_end(&mut buf)
                .map_err(|e| format!("校验读取 {name} 失败：{e}"))?;
            if buf != *body {
                let _ = std::fs::remove_file(&tmp);
                return Err(format!("校验失败：原表部件 {name} 在导出后发生变化，已中止"));
            }
        }
    }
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

/// 把 core 的九列 workbook CSV 写成 XLSX。目标文件原子替换，失败不留半成品。
pub fn write_workbook_from_csv(csv_text: &str, _tier_key: &str, out_path: &Path) -> Result<(), String> {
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
    for (i, r) in body.iter().enumerate() {
        if r.len() != WORKBOOK_HEADER.len() {
            return Err(format!("CSV 第 {} 行列数不对：{}（应为 9）", i + 2, r.len()));
        }
    }
    // 单页「汇总」：表头+转换后的数值列明细+空行+合计
    let mut combined = vec![header.clone()];
    combined.extend(body.iter().cloned());
    let summary_rows = to_summary_rows(&combined)?;

    let sheet_names = vec!["汇总".to_string()];
    let sheets = vec![sheet_xml(&summary_rows, &col_widths(&summary_rows), true)];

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
    fn writes_substitution_template_with_dropdowns() {
        let dir = std::env::temp_dir().join(format!("ictwb-sub-tpl-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("tpl.xlsx");
        write_substitution_template(&out).unwrap();
        let f = std::fs::File::open(&out).unwrap();
        let mut archive = zip::ZipArchive::new(f).unwrap();
        let mut s = String::new();
        use std::io::Read;
        archive.by_name("xl/worksheets/sheet1.xml").unwrap().read_to_string(&mut s).unwrap();
        assert!(s.contains("<dataValidations count=\"2\">"));
        assert!(s.contains("sqref=\"C2:C1000\""));
        assert!(s.contains("sqref=\"D2:D1000\""));
        for label in SUBSTITUTION_RELATION_OPTIONS.iter().chain(SUBSTITUTION_SCOPE_OPTIONS.iter()) {
            assert!(s.contains(label), "模板缺少下拉选项：{label}");
        }
        assert!(!s.contains("showDropDown=\"1\""), "showDropDown=1 会隐藏下拉箭头");
        let _ = std::fs::remove_dir_all(&dir);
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
        let mut wb = String::new();
        use std::io::Read;
        archive.by_name("xl/workbook.xml").unwrap().read_to_string(&mut wb).unwrap();
        assert!(wb.contains("name=\"汇总\""));
        assert!(!wb.contains("经济档") && !wb.contains("均衡档"));
        assert!(archive.by_name("xl/worksheets/sheet1.xml").is_ok());
        assert!(archive.by_name("xl/worksheets/sheet2.xml").is_err());
        let mut s = String::new();
        archive.by_name("xl/worksheets/sheet1.xml").unwrap().read_to_string(&mut s).unwrap();
        assert!(s.contains("2000") && s.contains("合计"));
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn writes_filled_original_workbook_same_sheet_with_appended_rows() {
        let table = serde_json::json!([
            ["", "", "", "", "", "", ""],
            ["清单编码", "清单项目名称", "清单项目特征描述", "单位", "工程量", "含税单价", "合价"],
            ["RD04.1", "8口POE千兆交换机", "极简管理交换机 9电1光 125W", "台", "7", "", ""],
            ["RD04.2", "24口千兆交换机", "24口千兆", "台", "46", "", ""]
        ]).to_string();
        let csv = "层,型号,数量,单价,成本价,金额,满足情况,偏离说明,缺口处置\n\
8口POE千兆交换机,MODEL-0370,7,1450.00,399.00,10150.00,偏离,[偏离] 电口少1个；PoE总功率少5W,\n\
24口千兆交换机,MODEL-0497,46,3184.00,796.00,146464.00,满足,,\n\
出口网关,MODEL-0322,1,1800.00,1200.00,1800.00,满足,,\n";
        let dir = std::env::temp_dir().join(format!("ictwb-fill-orig-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("filled.xlsx");
        write_filled_original_workbook(csv, &table, "山厦智能化(1)(1).xls", &out).unwrap();
        let f = std::fs::File::open(&out).unwrap();
        let mut archive = zip::ZipArchive::new(f).unwrap();
        let names: Vec<String> = archive.file_names().filter_map(|s| s.ok().map(|x| x.to_string())).collect();
        assert!(names.iter().filter(|n| n.starts_with("xl/worksheets/sheet")).count() == 1, "只能是同一张表，不另做汇总工作表");
        let mut s = String::new();
        use std::io::Read;
        archive.by_name("xl/worksheets/sheet1.xml").unwrap().read_to_string(&mut s).unwrap();
        assert!(s.contains("清单项目名称"), "原表表头保留");
        assert!(s.contains("8口POE千兆交换机") && s.contains("24口千兆交换机"), "原表行保留");
        for h in SOURCE_APPEND_HEADER { assert!(s.contains(h), "缺少追加表头 {h}"); }
        assert!(s.contains("MODEL-0370") && s.contains("399"), "型号与成本价写入原表");
        assert!(s.contains("电口少1个") && s.contains("PoE总功率少5W"), "偏离说明写入原表");
        assert!(s.contains("MODEL-0322"), "补充设备接在同一张表最后");
        // 补充行在 24口千兆行之后
        let a = s.find("MODEL-0497").unwrap();
        let b = s.find("MODEL-0322").unwrap();
        assert!(a < b, "补充设备应在原表最后一行下面");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn minimal_source_xlsx(extra_entries: Vec<(&str, &[u8])>) -> Vec<u8> {
        let sheet = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><dimension ref="A1:G3"/><sheetData>
<row r="1"><c r="A1" s="1" t="inlineStr"><is><t>名称</t></is></c><c r="B1" s="1" t="inlineStr"><is><t>数量</t></is></c><c r="C1" s="1" t="inlineStr"><is><t>单价</t></is></c><c r="D1" s="1" t="inlineStr"><is><t>备注1</t></is></c><c r="E1" s="1" t="inlineStr"><is><t>备注2</t></is></c><c r="F1" s="1" t="inlineStr"><is><t>备注3</t></is></c><c r="G1" s="1" t="inlineStr"><is><t>备注4</t></is></c></row>
<row r="2"><c r="A2" t="inlineStr"><is><t>8口POE千兆交换机</t></is></c><c r="B2"><v>7</v></c><c r="C2"><f>SUM(B2:B2)</f><v>7</v></c><c r="D2" s="2" t="inlineStr"><is><t>原备注</t></is></c></row>
<row r="3"><c r="A3" t="inlineStr"><is><t>24口千兆交换机</t></is></c><c r="B3"><v>46</v></c></row>
</sheetData><mergeCells count="1"><mergeCell ref="C1:D1"/></mergeCells></worksheet>"#;
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            let mut put = |name: &str, body: &[u8]| {
                zip.start_file(name, opts).unwrap();
                zip.write_all(body).unwrap();
            };
            put("[Content_Types].xml", build_content_types(1).as_bytes());
            put("_rels/.rels", ROOT_RELS.as_bytes());
            put("xl/workbook.xml", build_workbook_xml(&["原表".to_string()]).as_bytes());
            put("xl/_rels/workbook.xml.rels", build_workbook_rels(1).as_bytes());
            put("xl/styles.xml", STYLES.as_bytes());
            put("xl/worksheets/sheet1.xml", sheet.as_bytes());
            for (n, b) in extra_entries { put(n, b); }
            zip.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn preserves_original_xlsx_styles_formulas_merges_and_appends() {
        use std::io::Read;
        let bytes = minimal_source_xlsx(vec![]);
        let table = serde_json::json!([
            ["名称", "数量", "单价", "备注1", "备注2", "备注3", "备注4"],
            ["8口POE千兆交换机", "7", "", "原备注", "", "", ""],
            ["24口千兆交换机", "46", "", "", "", "", ""]
        ]).to_string();
        let csv = "层,型号,数量,单价,成本价,金额,满足情况,偏离说明,缺口处置\n\
8口POE千兆交换机,MODEL-0370,7,1450.00,399.00,10150.00,偏离,[偏离] 电口少1个,\n\
24口千兆交换机,MODEL-0497,46,3184.00,796.00,146464.00,满足,,\n\
出口网关,MODEL-0322,1,1800.00,1200.00,1800.00,满足,,\n";
        let dir = std::env::temp_dir().join(format!("ictwb-preserve-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("preserved.xlsx");
        write_filled_original_workbook_preserving(csv, &table, &bytes, &out).unwrap();
        let mut archive = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
        let mut sheet = String::new();
        archive.by_name("xl/worksheets/sheet1.xml").unwrap().read_to_string(&mut sheet).unwrap();
        assert!(sheet.contains("<f>SUM(B2:B2)</f>"), "原公式保留: {sheet}");
        assert!(sheet.contains("<mergeCell ref=\"C1:D1\"/>"), "合并单元格保留");
        assert!(sheet.contains("s=\"1\""), "原样式保留");
        assert!(sheet.contains("MODEL-0370") && sheet.contains("399"), "型号与成本价写入原行");
        assert!(sheet.contains("MODEL-0322"), "补充行写入同表末尾");
        assert!(sheet.contains("型号") && sheet.contains("成本价") && sheet.contains("缺口处置"));
        let a = sheet.find("24口千兆交换机").unwrap();
        let b = sheet.find("MODEL-0322").unwrap();
        assert!(a < b);
        let mut styles = Vec::new();
        archive.by_name("xl/styles.xml").unwrap().read_to_end(&mut styles).unwrap();
        assert_eq!(styles, STYLES.as_bytes(), "样式部件逐字节保留");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn blocks_original_xlsx_with_tables() {
        let bytes = minimal_source_xlsx(vec![("xl/tables/table1.xml", b"<table/>")]);
        let table = serde_json::json!([["名称", "数量"], ["8口POE千兆交换机", "7"]]).to_string();
        let csv = "层,型号,数量,单价,成本价,金额,满足情况,偏离说明,缺口处置\n8口POE千兆交换机,MODEL-0370,7,1450,399,10150,满足,,\n";
        let out = std::env::temp_dir().join(format!("ictwb-block-table-test-{}.xlsx", std::process::id()));
        let err = write_filled_original_workbook_preserving(csv, &table, &bytes, &out).unwrap_err();
        assert!(err.contains("表格对象"), "{err}");
        assert!(!out.exists(), "阻断时不得写新文件");
    }

    #[test]
    fn blocks_original_xlsx_with_drawings() {
        let bytes = minimal_source_xlsx(vec![("xl/drawings/drawing1.xml", b"<xdr:wsDr/>")]);
        let table = serde_json::json!([["名称", "数量"], ["8口POE千兆交换机", "7"]]).to_string();
        let csv = "层,型号,数量,单价,成本价,金额,满足情况,偏离说明,缺口处置\n8口POE千兆交换机,MODEL-0370,7,1450,399,10150,满足,,\n";
        let out = std::env::temp_dir().join(format!("ictwb-block-test-{}.xlsx", std::process::id()));
        let err = write_filled_original_workbook_preserving(csv, &table, &bytes, &out).unwrap_err();
        assert!(err.contains("图片/绘图对象"), "{err}");
        assert!(!out.exists(), "阻断时不得写新文件");
    }

}
