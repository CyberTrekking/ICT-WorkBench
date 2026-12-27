//! 官网退市 / 停产公告识别：从产品说明函（文本 PDF、扫描 PDF、图片）里抽取
//! 「原型号 → 替代型号」候选，供「替代图谱」页确认后入库。
//!
//! 这里只做识别与候选整理，不直接写库、不替用户确认；文本读取复用现有
//! AnyDoc + 本地 OCR 链路，全程离线、不联网、不依赖外部 CLI。

use std::path::Path;

use crate::{doc, ocr};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeSubstitutionCandidate {
    pub from_model: String,
    pub to_model: String,
    pub relation: String,
    pub scope: String,
    pub note: String,
    pub source: String,
    pub announcement_date: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoticeExtraction {
    pub candidates: Vec<NoticeSubstitutionCandidate>,
    pub warnings: Vec<String>,
}

/// 读取一份公告文件（PDF / 图片），返回全文文本。
pub fn read_notice_text(path: &Path) -> Result<String, String> {
    if ocr::is_supported_image(path) {
        let r = doc::ocr_image_document(path).map_err(|e| format!("公告图片 OCR 失败：{e:?}"))?;
        return Ok(r.text);
    }
    match anydoc::to_markdown(path) {
        Ok(md) => Ok(md),
        Err(anydoc::ConvertError::NeedsOcr { .. }) => {
            let r = doc::ocr_pdf_document(path).map_err(|e| format!("公告扫描件 OCR 失败：{e:?}"))?;
            Ok(r.text)
        }
        Err(e) => Err(format!("公告解析失败：{e}")),
    }
}

/// 解析一份公告文件，返回候选替代关系（未去重、未查库）。
pub fn parse_notice_file(path: &Path) -> Result<NoticeExtraction, String> {
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("官网公告");
    let text = read_notice_text(path)?;
    let mut out = extract_notice_candidates(&text, file_name);
    if out.candidates.is_empty() {
        out.warnings.push(format!(
            "「{file_name}」未识别到「原型号 → 替代型号」关系；请确认公告中有明确的停产/退市与替代型号描述，或改用表格模板导入。"
        ));
    }
    Ok(out)
}

/// 从公告文本（Markdown 或纯文本）抽取候选替代关系。
pub fn extract_notice_candidates(raw: &str, source_file: &str) -> NoticeExtraction {
    let source_file = source_file.trim();
    let source = if source_file.is_empty() {
        "官网公告".to_string()
    } else {
        format!("官网公告 {source_file}")
    };
    let tables = doc::markdown_tables(raw);
    let mut candidates: Vec<NoticeSubstitutionCandidate> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();

    let date = extract_announcement_date(raw);
    let relation = infer_relation(raw);

    // 1) 表格型公告：表头含「退市/停产/原型号」与「替代/替换」两列。
    for table in &tables {
        let Some(header) = table.rows.first() else { continue };
        let Some((from_idx, to_idx)) = notice_header_columns(header) else {
            continue;
        };
        for row in table.rows.iter().skip(1) {
            if let (Some(from_cell), Some(to_cell)) = (row.get(from_idx), row.get(to_idx)) {
                push_table_row(
                    &mut candidates,
                    from_cell,
                    to_cell,
                    relation,
                    &date,
                    &source,
                );
            }
        }
    }

    // 1b) 图片 OCR 重建后的表格是以「 | 」分隔的纯文本行（不是 Markdown 表格）。
    let mut ocr_cols: Option<(usize, usize)> = None;
    for line in raw.lines() {
        let t = line.trim();
        if t.starts_with('|') || !t.contains('|') {
            continue;
        }
        let cells: Vec<&str> = t.split('|').map(str::trim).collect();
        if let Some((from_idx, to_idx)) = ocr_cols {
            if let (Some(from_cell), Some(to_cell)) = (cells.get(from_idx), cells.get(to_idx)) {
                push_table_row(
                    &mut candidates,
                    from_cell,
                    to_cell,
                    relation,
                    &date,
                    &source,
                );
            }
        } else if let Some(cols) = notice_header_columns(&cells) {
            ocr_cols = Some(cols);
        }
    }

    // 2) 段落型公告：去掉 Markdown 表格行后按关键词抽取。
    let plain = raw
        .lines()
        .filter(|line| !line.trim_start().starts_with('|'))
        .collect::<Vec<_>>()
        .join(" ");
    let norm = normalize_notice_text(&plain);
    let prose = extract_prose_pairs(&norm);
    for (from, to) in prose {
        push_candidate(&mut candidates, from, to, relation, &date, &source);
    }

    if candidates.is_empty() && !raw.trim().is_empty() {
        warnings.push("公告文本里没有找到可用的退市/停产与替代型号描述。".to_string());
    }
    NoticeExtraction {
        candidates,
        warnings,
    }
}

fn notice_header_columns<S: AsRef<str>>(cells: &[S]) -> Option<(usize, usize)> {
    let from_idx = cells.iter().position(|c| {
        let c = compact_cell(c.as_ref());
        c.contains("退市") || c.contains("停产") || c.contains("停售") || c.contains("原型号")
    })?;
    let to_idx = cells.iter().position(|c| {
        let c = compact_cell(c.as_ref());
        (c.contains("替代") || c.contains("替换") || c.contains("换代")) && !c.contains("原型号")
    })?;
    if from_idx == to_idx {
        None
    } else {
        Some((from_idx, to_idx))
    }
}

fn push_table_row(
    out: &mut Vec<NoticeSubstitutionCandidate>,
    from_cell: &str,
    to_cell: &str,
    relation: &str,
    date: &str,
    source: &str,
) {
    let from_model = clean_model(from_cell);
    if !looks_like_model(&from_model) {
        return;
    }
    for to_model in split_model_list(to_cell) {
        push_candidate(out, from_model.clone(), to_model, relation, date, source);
    }
}

fn push_candidate(
    out: &mut Vec<NoticeSubstitutionCandidate>,
    from_model: String,
    to_model: String,
    relation: &str,
    date: &str,
    source: &str,
) {
    let from_model = clean_model(&from_model);
    let to_model = clean_model(&to_model);
    if !looks_like_model(&from_model) || !looks_like_model(&to_model) || from_model == to_model {
        return;
    }
    if out
        .iter()
        .any(|c| c.from_model == from_model && c.to_model == to_model)
    {
        return;
    }
    let note = if date.is_empty() {
        "官方公告".to_string()
    } else {
        format!("官方公告（{date}）")
    };
    out.push(NoticeSubstitutionCandidate {
        from_model,
        to_model,
        relation: relation.to_string(),
        scope: "auto".to_string(),
        note,
        source: source.to_string(),
        announcement_date: date.to_string(),
    });
}

fn infer_relation(text: &str) -> &'static str {
    if text.contains("友商") || text.contains("竞品") {
        "foreign_brand"
    } else if text.contains("等价") || text.contains("同档") {
        "equivalent"
    } else {
        // 官网退市 / 停产 / 升级换代公告默认按「升级 / 后继」处理，用户可在确认表里改。
        "successor"
    }
}

fn normalize_notice_text(raw: &str) -> String {
    let mut s = String::with_capacity(raw.len());
    let mut prev_space = false;
    for ch in raw.chars() {
        let ch = match ch {
            '，' => ',',
            '。' => '.',
            '：' => ':',
            '；' => ';',
            '（' => '(',
            '）' => ')',
            '／' => '/',
            '－' | '—' | '–' => '-',
            '\u{00a0}' | '\u{3000}' | '\t' | '\n' | '\r' => ' ',
            _ => ch,
        };
        if ch == ' ' {
            if !prev_space {
                s.push(' ');
            }
            prev_space = true;
        } else {
            s.push(ch);
            prev_space = false;
        }
    }
    // 去掉只夹在中文/中文标点两侧的空格（PDF 换行常把中文词拆开），
    // 保留 ASCII 型号内部的空格（如 "MODEL-0617 MODEL-0090"）。
    let chars: Vec<char> = s.trim().chars().collect();
    let mut out = String::with_capacity(s.len());
    for (i, &c) in chars.iter().enumerate() {
        if c == ' ' {
            let prev = i.checked_sub(1).and_then(|j| chars.get(j)).copied();
            let next = chars.get(i + 1).copied();
            let merge = matches!(prev, Some(p) if is_cjk_or_cn_punct(p))
                || matches!(next, Some(n) if is_cjk_or_cn_punct(n));
            if merge {
                continue;
            }
        }
        out.push(c);
    }
    out
}

fn is_cjk_or_cn_punct(c: char) -> bool {
    matches!(c as u32, 0x3000..=0x303f | 0x4e00..=0x9fff | 0xff00..=0xffef)
        || matches!(c, '、' | '“' | '”' | '‘' | '’')
}

fn extract_prose_pairs(norm: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    let Some((from_raw, from_end)) = extract_original_model(norm) else {
        return pairs;
    };
    let from_model = clean_model(&from_raw);
    if !looks_like_model(&from_model) {
        return pairs;
    }
    let markers = [
        "升级换代可替换型号为",
        "升级换代可替换型号有",
        "可替换型号为",
        "可替换型号有",
        "可替换为",
        "可替代型号为",
        "可替代型号有",
        "可替代产品为",
        "可替代产品有",
        "替代型号为",
        "替代型号有",
        "替换型号为",
        "替换型号有",
        "可替换型号:",
        "可替代型号:",
        "替代型号:",
    ];
    let mut best: Option<(usize, &str)> = None;
    for m in markers {
        if let Some(pos) = norm[from_end..].find(m) {
            let abs = from_end + pos;
            if best.map(|(p, _)| abs < p).unwrap_or(true) {
                best = Some((abs, m));
            }
        }
    }
    let Some((pos, marker)) = best else {
        return pairs;
    };
    let tail = &norm[pos + marker.len()..];
    let list_raw = take_model_list(tail);
    for to in split_model_list(list_raw) {
        pairs.push((from_model.clone(), to));
    }
    pairs
}

fn extract_original_model(norm: &str) -> Option<(String, usize)> {
    let markers = [
        "原型号为",
        "原型号:",
        "设备型号为",
        "产品型号为",
        "型号为",
        "型号是",
    ];
    let mut best: Option<(usize, usize)> = None;
    for m in markers {
        if let Some(pos) = norm.find(m) {
            if best.map(|(p, _)| pos < p).unwrap_or(true) {
                best = Some((pos, pos + m.len()));
            }
        }
    }
    let (_, start) = best?;
    let tail = &norm[start..];
    let raw = take_model_list_stop_at_cjk(tail);
    let raw = raw.trim().trim_end_matches(|c: char| matches!(c, ',' | '.' | ';' | ':' | ')' | '、')).to_string();
    if raw.is_empty() {
        None
    } else {
        Some((raw, start))
    }
}

fn take_model_list(tail: &str) -> &str {
    let end = tail
        .char_indices()
        .find(|(_, c)| !is_model_list_char(*c))
        .map(|(i, _)| i)
        .unwrap_or(tail.len());
    tail[..end].trim()
}

fn take_model_list_stop_at_cjk(tail: &str) -> &str {
    let end = tail
        .char_indices()
        .find(|(_, c)| !is_model_char(*c))
        .map(|(i, _)| i)
        .unwrap_or(tail.len());
    tail[..end].trim()
}

fn is_model_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '+' | '(' | ')' | ' ' | '#')
}

fn is_model_list_char(c: char) -> bool {
    is_model_char(c) || matches!(c, '、' | '&')
}

fn split_model_list(raw: &str) -> Vec<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Vec::new();
    }
    let mut items: Vec<String> = Vec::new();
    for part in raw.split(|c| c == '、' || c == '&') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let pieces: Vec<&str> = part.split('/').map(str::trim).collect();
        let mut merged = String::new();
        for (idx, piece) in pieces.iter().enumerate() {
            if piece.is_empty() {
                continue;
            }
            if idx == 0 || merged.is_empty() {
                merged.push_str(piece);
            } else if is_probable_model_start(piece) {
                items.push(merged.clone());
                merged.clear();
                merged.push_str(piece);
            } else {
                merged.push('/');
                merged.push_str(piece);
            }
        }
        if !merged.is_empty() {
            items.push(merged);
        }
    }
    let mut out = Vec::new();
    for item in items {
        let m = clean_model(&item);
        if looks_like_model(&m) && !out.contains(&m) {
            out.push(m);
        }
    }
    out
}

fn is_probable_model_start(seg: &str) -> bool {
    let seg = seg.trim();
    let mut chars = seg.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphabetic() {
        return false;
    }
    // 如 MODEL-0617 MODEL-0035 / MODEL-0632：新的一段通常带连字符；
    // 而 MODEL-0485/1SFP-P 的「1SFP-P」以数字开头，不会在这里被切开。
    seg.contains('-')
}

fn clean_model(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    // 去掉空格后再看连字符/斜杠两侧，避免 PDF 换行留下 "MODEL- WALL"、"A / B"。
    loop {
        let next = s
            .replace(" - ", "-")
            .replace("- ", "-")
            .replace(" -", "-")
            .replace(" / ", "/")
            .replace(" /", "/")
            .replace("/ ", "/");
        let next = next.split_whitespace().collect::<Vec<_>>().join(" ");
        if next == s {
            break;
        }
        s = next;
    }
    s.trim_matches(|c: char| matches!(c, ',' | '.' | ';' | ':' | '、' | '(' | ')'))
        .trim()
        .to_string()
}

fn looks_like_model(s: &str) -> bool {
    let s = s.trim();
    if s.len() < 2 || s.len() > 80 {
        return false;
    }
    if s.chars().any(is_cjk_or_cn_punct) {
        return false;
    }
    let has_alpha = s.chars().any(|c| c.is_ascii_alphabetic());
    let has_digit = s.chars().any(|c| c.is_ascii_digit());
    has_alpha && has_digit
}

fn compact_cell(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
}

fn extract_announcement_date(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let n = chars.len();
    for i in 0..n {
        // YYYY-MM-DD / YYYY/MM/DD
        if i + 9 < n && chars[i..i + 4].iter().all(|c| c.is_ascii_digit()) {
            let sep = chars[i + 4];
            if matches!(sep, '-' | '/') && chars[i + 5..i + 7].iter().all(|c| c.is_ascii_digit())
                && chars[i + 7] == sep
                && chars[i + 8..i + 10].iter().all(|c| c.is_ascii_digit())
            {
                let s: String = chars[i..i + 10].iter().collect();
                if let Some(d) = normalize_date_parts(&s[0..4], &s[5..7], &s[8..10]) {
                    return d;
                }
            }
        }
        // YYYY年M月D日
        if i + 6 < n && chars[i..i + 4].iter().all(|c| c.is_ascii_digit()) && chars[i + 4] == '年' {
            let mut j = i + 5;
            let m_start = j;
            while j < n && chars[j].is_ascii_digit() && j - m_start < 2 {
                j += 1;
            }
            if j > m_start && j < n && chars[j] == '月' {
                let month: String = chars[m_start..j].iter().collect();
                j += 1;
                let d_start = j;
                while j < n && chars[j].is_ascii_digit() && j - d_start < 2 {
                    j += 1;
                }
                if j > d_start && j < n && chars[j] == '日' {
                    let day: String = chars[d_start..j].iter().collect();
                    let year: String = chars[i..i + 4].iter().collect();
                    if let Some(d) = normalize_date_parts(&year, &month, &day) {
                        return d;
                    }
                }
            }
        }
    }
    String::new()
}

fn normalize_date_parts(y: &str, m: &str, d: &str) -> Option<String> {
    let y: u32 = y.parse().ok()?;
    let m: u32 = m.parse().ok()?;
    let d: u32 = d.parse().ok()?;
    if !(1990..=2100).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_table_announcement_rows_with_date() {
        let md = r#"# 锐 捷 网 络 股 份 有 限 公 司
## BRAND网络产品说明函
如下设备于2026年6月21日退市，
|退市产品型号|可替代产品|
|---|---|
|MODEL-0337 V2|MODEL-0369|
|MODEL-0485/1SFP-P|MODEL-0486|
"#;
        let out = extract_notice_candidates(md, "350509.pdf");
        assert_eq!(out.candidates.len(), 2);
        assert_eq!(out.candidates[0].from_model, "MODEL-0337 V2");
        assert_eq!(out.candidates[0].to_model, "MODEL-0369");
        assert_eq!(out.candidates[0].relation, "successor");
        assert_eq!(out.candidates[0].scope, "auto");
        assert_eq!(out.candidates[0].announcement_date, "2026-06-21");
        assert_eq!(out.candidates[0].source, "官网公告 350509.pdf");
        assert_eq!(out.candidates[1].from_model, "MODEL-0485/1SFP-P");
    }

    #[test]
    fn extracts_prose_multi_target_with_line_break_spaces_and_cjk_date() {
        let md = "非常感谢您对我公司的支持和信任,型号为MODEL-0617 MODEL-0090的设备已停产,设备可 替换型号有MODEL-0617 MODEL-0035/MODEL-0617 MODEL-0046,我司将提供完善供货及售 后服务。 特此说明 **制造厂家名称：BRAND网络股份有限公司** **日期：2026年10月30日**";
        let out = extract_notice_candidates(md, "351424.pdf");
        assert_eq!(out.candidates.len(), 2, "{out:?}");
        assert_eq!(out.candidates[0].from_model, "MODEL-0617 MODEL-0090");
        assert_eq!(out.candidates[0].to_model, "MODEL-0617 MODEL-0035");
        assert_eq!(out.candidates[1].to_model, "MODEL-0617 MODEL-0046");
        assert_eq!(out.candidates[0].announcement_date, "2026-10-30");
    }

    #[test]
    fn extracts_prose_single_target_and_iso_date() {
        let md = "型号为MODEL-0631的设备已停产，设 备升级换代可替换型号为MODEL-0632 我司将提供完善供货及售后服务。 日期：2026-11-21";
        let out = extract_notice_candidates(md, "351530.pdf");
        assert_eq!(out.candidates.len(), 1, "{out:?}");
        assert_eq!(out.candidates[0].from_model, "MODEL-0631");
        assert_eq!(out.candidates[0].to_model, "MODEL-0632");
        assert_eq!(out.candidates[0].announcement_date, "2026-11-21");
    }

    #[test]
    fn split_model_list_keeps_internal_slash_model_whole() {
        assert_eq!(
            split_model_list("MODEL-0485/1SFP-P-E"),
            vec!["MODEL-0485/1SFP-P-E".to_string()]
        );
        assert_eq!(
            split_model_list("MODEL-0617 MODEL-0035/MODEL-0617 MODEL-0046"),
            vec![
                "MODEL-0617 MODEL-0035".to_string(),
                "MODEL-0617 MODEL-0046".to_string()
            ]
        );
    }

    #[test]
    fn extracts_ocr_rebuilt_pipe_table_text() {
        let ocr = "BRAND网络产品说明函\n如下设备于2026年6月21日退市\n退市产品型号 | 可替代产品\nMODEL_0337 V2 | MODEL-0272\nMODEL_0631 | MODEL-0632\n";
        let out = extract_notice_candidates(ocr, "公告截图.png");
        assert_eq!(out.candidates.len(), 2, "{out:?}");
        assert_eq!(out.candidates[0].from_model, "MODEL-0337 V2");
        assert_eq!(out.candidates[0].to_model, "MODEL-0272");
        assert_eq!(out.candidates[0].announcement_date, "2026-06-21");
    }

    #[test]
    fn ignores_text_without_replacement() {
        let out = extract_notice_candidates("这是一份普通产品介绍，没有退市信息。", "x.pdf");
        assert!(out.candidates.is_empty());
    }
}
