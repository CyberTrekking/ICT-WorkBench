//! 报价单文件（CSV / XLSX）→ 解析结果（UI「导入报价单」的真实落点）。
//!
//! 复用 M1 的 `parse_csv`：xlsx 先用 AnyDoc 转 GFM 表格再转成 CSV；列语义仍只认
//! `map_columns` 的精确别名，不按列序号猜（R-05）。不写库由调用方交给 `import_quote`。

use std::path::Path;

use crate::doc::markdown_tables;
use crate::{IngestError, ParsedQuote, QuoteRow, SkippedRow};

fn csv_cell(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.trim().to_string()
    }
}

fn table_to_csv(rows: &[Vec<String>]) -> String {
    rows.iter()
        .map(|r| r.iter().map(|c| csv_cell(c)).collect::<Vec<_>>().join(","))
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Debug, Clone, Copy)]
struct UiColumnMap {
    model: usize,
    series: Option<usize>,
    user_price: usize,
    cost_price: Option<usize>,
    description: Option<usize>,
    category: Option<usize>,
    channel_price: Option<usize>,
    column_count: usize,
}

/// 界面导入的列名别名：不要求用户使用固定模板，按表头文字认列，不猜列序号。
/// 排在前面的别名优先（例如同时有「产品描述」和「名称」时优先用「产品描述」）。
fn ui_aliases(name: &str) -> &'static [&'static str] {
    match name {
        "model" => &["产品型号", "型号", "设备型号", "设备名称", "model"],
        "series" => &["产品系列", "系列", "系列名称", "series"],
        "user_price" => &[
            "用户参考价", "单价", "售价", "销售价", "报价", "价格", "用户价", "参考价", "user_price", "price",
        ],
        "cost_price" => &[
            "工程商参考价", "普通渠道参考价", "成本价", "成本参考价", "采购价", "进货价", "成本", "cost_price", "cost",
        ],
        "description" => &[
            "产品描述", "描述", "产品名称", "设备名称", "名称", "说明", "description", "name",
        ],
        "category" => &["类别", "分类", "类型", "category"],
        "channel_price" => &[
            "核心分销渠道参考价", "分销渠道参考价", "渠道价", "分销价", "channel_price",
        ],
        _ => &[],
    }
}

fn norm_header(s: &str) -> String {
    s.trim()
        .trim_matches('"')
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '\u{feff}' && *c != '\u{3000}')
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn find_col(headers: &[String], name: &str) -> Option<usize> {
    for alias in ui_aliases(name) {
        let want = norm_header(alias);
        if let Some(i) = headers.iter().position(|h| norm_header(h) == want) {
            return Some(i);
        }
    }
    None
}

fn map_ui_columns(headers: &[String]) -> Result<UiColumnMap, String> {
    let model = find_col(headers, "model");
    let user_price = find_col(headers, "user_price");
    match (model, user_price) {
        (None, None) => return Err("没认出型号列和单价列".to_string()),
        (None, Some(_)) => return Err("没认出型号列".to_string()),
        (Some(_), None) => return Err("没认出单价列".to_string()),
        _ => {}
    }
    Ok(UiColumnMap {
        model: model.unwrap(),
        user_price: user_price.unwrap(),
        series: find_col(headers, "series"),
        cost_price: find_col(headers, "cost_price"),
        description: find_col(headers, "description"),
        category: find_col(headers, "category"),
        channel_price: find_col(headers, "channel_price"),
        column_count: headers.len(),
    })
}

/// 从整张表里定位表头（允许表头前有标题/空行），再逐行读取报价数据。
fn parse_ui_table(raw_rows: &[Vec<String>]) -> Result<(ParsedQuote, UiColumnMap), String> {
    let mut last_err = String::from("报价单为空");
    let mut header_at = None;
    for (idx, row) in raw_rows.iter().enumerate().take(30) {
        if row.iter().all(|c| c.trim().is_empty()) {
            continue;
        }
        match map_ui_columns(row) {
            Ok(map) => {
                header_at = Some((idx, map));
                break;
            }
            Err(e) => last_err = e,
        }
    }
    let Some((header_idx, map)) = header_at else {
        return Err(format!(
            "表头里至少要能认出“型号”和“单价”两列（{last_err}），请检查报价单表头"
        ));
    };
    let headers = &raw_rows[header_idx];
    let rows_raw = &raw_rows[header_idx + 1..];
    let mut rows: Vec<QuoteRow> = Vec::new();
    let mut skipped: Vec<SkippedRow> = Vec::new();
    let mut dropped = 0usize;
    for (offset, cells) in rows_raw.iter().enumerate() {
        let line = header_idx + offset + 2;
        if cells.iter().all(|c| c.trim().is_empty()) {
            continue;
        }
        let get = |i: usize| cells.get(i).map(|c| c.trim().to_string()).unwrap_or_default();
        let opt = |s: String| if s.is_empty() { None } else { Some(s) };
        let model = get(map.model);
        if model.is_empty() {
            skipped.push(SkippedRow { line, reason: "型号为空（页脚/小计/空行）" });
            continue;
        }
        let price = crate::parse_money(&get(map.user_price), line, "user_price")
            .map_err(|e| e.to_string())?;
        let cost = match map.cost_price {
            Some(i) => crate::parse_optional_money(&get(i), line, "cost_price")
                .map_err(|e| e.to_string())?,
            None => None,
        };
        let channel_price = match map.channel_price {
            Some(i) => crate::parse_optional_money(&get(i), line, "channel_price")
                .map_err(|e| e.to_string())?,
            None => None,
        };
        let row = crate::ui_quote_row(
            model.clone(),
            map.series.map(&get).and_then(opt),
            price,
            cost,
            map.description.map(&get).and_then(opt),
            map.category.map(&get).and_then(opt),
            channel_price,
        );
        match rows.iter().position(|r| r.model == model) {
            Some(i) => {
                rows[i] = row;
                dropped += 1;
            }
            None => rows.push(row),
        }
    }
    Ok((ParsedQuote { rows, dropped_duplicates: dropped, skipped }, map))
}

fn parse_ui_csv(csv: &str) -> Result<(ParsedQuote, UiColumnMap), String> {
    let csv = csv.strip_prefix('\u{feff}').unwrap_or(csv);
    let raw_rows: Vec<Vec<String>> = crate::line_records(csv).collect();
    parse_ui_table(&raw_rows)
}

fn col_json(map: &UiColumnMap) -> String {
    format!(
        "{{\"layout\":\"{}列\",\"model\":{},\"series\":{},\"user_price\":{},\"cost_price\":{},\"description\":{},\"category\":{},\"channel_price\":{}}}",
        map.column_count,
        map.model,
        map.series.map(|i| i as i64).unwrap_or(-1),
        map.user_price,
        map.cost_price.map(|i| i as i64).unwrap_or(-1),
        map.description.map(|i| i as i64).unwrap_or(-1),
        map.category.map(|i| i as i64).unwrap_or(-1),
        map.channel_price.map(|i| i as i64).unwrap_or(-1)
    )
}

/// 读报价单文件并解析（不写库）。返回（解析结果、内容指纹、列映射说明 JSON）。
pub fn read_quote_file(path: &Path) -> Result<(ParsedQuote, String, String), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("读不到报价文件：{e}"))?;
    let sha = fingerprint_bytes(&bytes);
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "xlsx" || ext == "xls" {
        let md = anydoc::to_markdown(path).map_err(|e| format!("报价单表格解析失败：{e}"))?;
        let tables = markdown_tables(&md);
        let mut last_err = String::from("工作簿里没有可识别的报价表");
        for t in tables {
            if t.rows.is_empty() {
                continue;
            }
            match parse_ui_csv(&table_to_csv(&t.rows)) {
                Ok((parsed, map)) => return Ok((parsed, sha, col_json(&map))),
                Err(e) => last_err = e,
            }
        }
        return Err(last_err);
    }
    let text = String::from_utf8(bytes).map_err(|_| "报价文件不是 UTF-8 编码的 CSV".to_string())?;
    let (parsed, map) = parse_ui_csv(&text)?;
    Ok((parsed, sha, col_json(&map)))
}

/// 替代关系 XLSX 模板 → CSV 文本：复用 AnyDoc 读工作簿首个表格，临时文件用完即删。
pub fn read_substitution_xlsx_bytes(bytes: &[u8]) -> Result<String, String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = std::env::temp_dir().join(format!(
        "ictwb-subs-{}-{nanos}.xlsx",
        std::process::id()
    ));
    std::fs::write(&tmp, bytes).map_err(|e| format!("替代关系表格写入临时文件失败：{e}"))?;
    let parsed = (|| -> Result<String, String> {
        let md = anydoc::to_markdown(&tmp).map_err(|e| format!("替代关系表格解析失败：{e}"))?;
        let tables = markdown_tables(&md);
        let table = tables
            .iter()
            .find(|t| t.rows.len() >= 2)
            .or_else(|| tables.first())
            .ok_or_else(|| "表格里没有可识别的替代关系数据".to_string())?;
        // AnyDoc 可能把带数据校验的空白行也带进表格，过滤全空行后再交 CSV 导入。
        let rows: Vec<Vec<String>> = table
            .rows
            .iter()
            .filter(|r| r.iter().any(|c| !c.trim().is_empty()))
            .cloned()
            .collect();
        if rows.is_empty() {
            return Err("表格里没有可识别的替代关系数据".to_string());
        }
        Ok(table_to_csv(&rows))
    })();
    let _ = std::fs::remove_file(&tmp);
    parsed
}

/// 极简本地指纹（同文件去重，不承担安全语义；与 import_quote 示例同口径）。
pub fn fingerprint_bytes(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}{:08x}", bytes.len() as u32)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_csv_quote_with_exact_aliases() {
        let dir = std::env::temp_dir().join(format!(
            "ictwb-quote-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("quote.csv");
        let body = "产品型号,产品系列,用户参考价,min_order,工程商参考价,产品描述,类别\n\
                    TEST-SW-24,测试系列,1200,1,800,\"24个千兆电口，4个千兆光口\",交换机\n";
        std::fs::write(&file, body).unwrap();
        let out = read_quote_file(&file);
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_dir_all(&dir);
        let (parsed, sha, col_json) = out.expect("CSV 报价应能解析");
        assert_eq!(parsed.rows.len(), 1);
        assert_eq!(parsed.rows[0].model, "TEST-SW-24");
        assert!(!sha.is_empty());
        assert!(col_json.contains("\"layout\":\"7列\""));
    }

    #[test]
    fn ui_aliases_cover_canonical_aliases() {
        use crate::SemanticColumn as C;
        for (name, canonical) in [
            ("model", C::Model.aliases()),
            ("series", C::Series.aliases()),
            ("user_price", C::UserPrice.aliases()),
            ("cost_price", C::CostPrice.aliases()),
            ("description", C::Description.aliases()),
            ("category", C::Category.aliases()),
            ("channel_price", C::ChannelPrice.aliases()),
        ] {
            let ui = ui_aliases(name);
            for a in canonical {
                assert!(ui.contains(a), "{name} 缺少规范别名 {a}");
            }
        }
    }

    #[test]
    fn accepts_common_quote_headers_without_series_or_description() {
        let csv = "型号,名称,单价,成本价\nTEST-AP-1,吸顶AP,320,210\nTEST-SW-1,交换机,900,650\n";
        let (parsed, map) = parse_ui_csv(csv).expect("常见表头应能解析");
        assert_eq!(parsed.rows.len(), 2);
        assert_eq!(parsed.rows[0].model, "TEST-AP-1");
        assert_eq!(parsed.rows[0].price, 320.0);
        assert_eq!(parsed.rows[0].cost, Some(210.0));
        assert_eq!(parsed.rows[0].description.as_deref(), Some("吸顶AP"));
        assert_eq!(map.series, None);
        assert_eq!(map.category, None);
    }

    #[test]
    fn accepts_only_model_and_price_and_ignores_extra_columns() {
        let csv = "备注,设备型号,官方价,售价,库存\nA, TEST-X, 999, 500, 3\n";
        let (parsed, _map) = parse_ui_csv(csv).expect("有型号和单价就应能解析");
        assert_eq!(parsed.rows.len(), 1);
        assert_eq!(parsed.rows[0].model, "TEST-X");
        assert_eq!(parsed.rows[0].price, 500.0);
        assert_eq!(parsed.rows[0].cost, None);
    }

    #[test]
    fn finds_header_row_after_title_rows() {
        let csv = "2026年报价单\n,,,\n产品型号,用户参考价,工程商参考价\nA-1,100,80\n";
        let (parsed, _map) = parse_ui_csv(csv).expect("表头前有标题行也应能解析");
        assert_eq!(parsed.rows.len(), 1);
        assert_eq!(parsed.rows[0].model, "A-1");
    }

    #[test]
    fn missing_model_or_price_returns_plain_message() {
        let err = parse_ui_csv("名称,数量\n交换机,2\n").unwrap_err();
        assert!(err.contains("型号") && err.contains("单价"));
    }

    #[test]
    fn rejects_missing_file() {
        let err = read_quote_file(std::path::Path::new("/definitely/not/here.csv")).unwrap_err();
        assert!(err.contains("读不到报价文件"));
    }
}
