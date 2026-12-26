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
    series: usize,
    user_price: usize,
    cost_price: usize,
    description: usize,
    category: Option<usize>,
    channel_price: Option<usize>,
    column_count: usize,
}

/// 界面导入只认这些精确别名（R-05），不猜列序号。
/// 客户侧订购数量要求已取消（D-571），界面导入不读取那一列，也不把它的列名带进
/// FFI 客户可见产物（check_moq_in_binary.py）；其余列的别名与 crate 根别名表一致，
/// 由单测对拍防漂移。
fn ui_aliases(name: &str) -> &'static [&'static str] {
    match name {
        "model" => &["产品型号", "model"],
        "series" => &["产品系列", "series"],
        "user_price" => &["用户参考价", "user_price"],
        "cost_price" => &["工程商参考价", "普通渠道参考价", "cost_price"],
        "description" => &["产品描述", "description"],
        "category" => &["类别", "category"],
        "channel_price" => &["核心分销渠道参考价", "channel_price"],
        _ => &[],
    }
}

fn map_ui_columns(headers: &[&str]) -> Result<UiColumnMap, String> {
    let find = |name: &str| -> Vec<usize> {
        headers
            .iter()
            .enumerate()
            .filter_map(|(i, h)| {
                let h = h.trim().trim_matches('"');
                ui_aliases(name).contains(&h).then_some(i)
            })
            .collect()
    };
    let one = |name: &str| -> Result<Option<usize>, String> {
        match find(name) {
            v if v.len() > 1 => Err(format!("表头重复命中 {name}")),
            v => Ok(v.first().copied()),
        }
    };
    let model = one("model")?.ok_or_else(|| "表头缺少：产品型号".to_string())?;
    let series = one("series")?.ok_or_else(|| "表头缺少：产品系列".to_string())?;
    let user_price = one("user_price")?.ok_or_else(|| "表头缺少：用户参考价".to_string())?;
    let cost_price = one("cost_price")?.ok_or_else(|| "表头缺少：成本参考价".to_string())?;
    let description = one("description")?.ok_or_else(|| "表头缺少：产品描述".to_string())?;
    let category = one("category")?;
    let channel_price = one("channel_price")?;
    let known = [model, series, user_price, cost_price, description]
        .into_iter()
        .chain(category)
        .chain(channel_price)
        .count();
    let unrecognized = headers.len().saturating_sub(known);
    if unrecognized > 1 {
        return Err(format!("表头有 {unrecognized} 个未识别列，请检查报价单格式"));
    }
    Ok(UiColumnMap {
        model,
        series,
        user_price,
        cost_price,
        description,
        category,
        channel_price,
        column_count: headers.len(),
    })
}

fn parse_ui_csv(csv: &str) -> Result<(ParsedQuote, UiColumnMap), String> {
    let csv = csv.strip_prefix('\u{feff}').unwrap_or(csv);
    let mut lines = crate::line_records(csv);
    let header = lines.next().ok_or_else(|| "报价单为空".to_string())?;
    let headers: Vec<&str> = header.iter().map(|s| s.as_str()).collect();
    let map = map_ui_columns(&headers)?;
    let mut rows: Vec<QuoteRow> = Vec::new();
    let mut skipped: Vec<SkippedRow> = Vec::new();
    let mut dropped = 0usize;
    for (offset, cells) in lines.enumerate() {
        let line = offset + 2;
        if cells.iter().all(|c| c.trim().is_empty()) {
            continue;
        }
        if cells.len() < map.column_count {
            return Err(format!(
                "第 {line} 行单元格数少于表头列数：{}",
                IngestError::BadField {
                    line,
                    column: "row",
                    value: cells.len().to_string(),
                    reason: "单元格数少于表头列数",
                }
            ));
        }
        let get = |i: usize| cells[i].trim().to_string();
        let model = get(map.model);
        if model.is_empty() {
            skipped.push(SkippedRow { line, reason: "型号为空（页脚/小计/空行）" });
            continue;
        }
        let price = crate::parse_money(&get(map.user_price), line, "user_price")
            .map_err(|e| e.to_string())?;
        let cost = crate::parse_optional_money(&get(map.cost_price), line, "cost_price")
            .map_err(|e| e.to_string())?;
        let channel_price = match map.channel_price {
            Some(i) => crate::parse_optional_money(&get(i), line, "channel_price")
                .map_err(|e| e.to_string())?,
            None => None,
        };
        let opt = |s: String| if s.is_empty() { None } else { Some(s) };
        let row = crate::ui_quote_row(
            model.clone(),
            opt(get(map.series)),
            price,
            cost,
            opt(get(map.description)),
            map.category.map(|i| get(i)).and_then(opt),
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

fn col_json(map: &UiColumnMap) -> String {
    format!(
        "{{\"layout\":\"{}列\",\"model\":{},\"series\":{},\"user_price\":{},\"cost_price\":{},\"description\":{},\"category\":{},\"channel_price\":{}}}",
        map.column_count,
        map.model,
        map.series,
        map.user_price,
        map.cost_price,
        map.description,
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
    fn ui_aliases_stay_in_sync_with_canonical_table() {
        use crate::SemanticColumn as C;
        assert_eq!(ui_aliases("model"), C::Model.aliases());
        assert_eq!(ui_aliases("series"), C::Series.aliases());
        assert_eq!(ui_aliases("user_price"), C::UserPrice.aliases());
        assert_eq!(ui_aliases("cost_price"), C::CostPrice.aliases());
        assert_eq!(ui_aliases("description"), C::Description.aliases());
        assert_eq!(ui_aliases("category"), C::Category.aliases());
        assert_eq!(ui_aliases("channel_price"), C::ChannelPrice.aliases());
    }

    #[test]
    fn rejects_missing_file() {
        let err = read_quote_file(std::path::Path::new("/definitely/not/here.csv")).unwrap_err();
        assert!(err.contains("读不到报价文件"));
    }
}
