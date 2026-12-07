//! 报价单导入的表头列映射（D-E5 / F-11 / R-05）。
//!
//! 只按**精确别名**匹配列语义，绝不按列序号硬编码、绝不子串/模糊回退。
//! 7 列与 8 列两种报价单共用 7 个必需列；「附加渠道价格列」在 8 列布局中
//! 可选出现，在 7 列布局中必须为 `None`。别名 0 命中或 2 命中一律返回
//! [`IngestError::UnknownColumn`]，由调用方显式处理，不得静默取错价格列。
//!
//! R-03：本模块不含任何厂商品牌 / 域名 / 具体型号字面；别名均为通用列名
//! 或中性语义名，业务取值只来自用户提供的报价单文件。

use std::fmt;

/// 报价单列的业务语义（中性命名）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SemanticColumn {
    /// 产品型号。
    Model,
    /// 产品系列。
    Series,
    /// 用户参考价：固定映射到「单价」，不可切换（B-03）。
    UserPrice,
    /// 成本价：候选为工程商参考价或普通渠道参考价。
    CostPrice,
    /// 产品描述（只作文本展示，不作参数证据，R-04）。
    Description,
    /// 类别。
    Category,
    /// 最小提货量。
    MinOrder,
    /// 8 列布局额外出现的渠道价格列；7 列布局中缺席。
    ChannelPrice,
}

impl SemanticColumn {
    /// 两种报价单布局都必须存在的 7 列。
    pub const REQUIRED: [SemanticColumn; 7] = [
        SemanticColumn::Model,
        SemanticColumn::Series,
        SemanticColumn::UserPrice,
        SemanticColumn::CostPrice,
        SemanticColumn::Description,
        SemanticColumn::Category,
        SemanticColumn::MinOrder,
    ];

    /// 语义列的中性名字，用于错误信息与审计。
    pub fn name(self) -> &'static str {
        match self {
            SemanticColumn::Model => "model",
            SemanticColumn::Series => "series",
            SemanticColumn::UserPrice => "user_price",
            SemanticColumn::CostPrice => "cost_price",
            SemanticColumn::Description => "description",
            SemanticColumn::Category => "category",
            SemanticColumn::MinOrder => "min_order",
            SemanticColumn::ChannelPrice => "channel_price",
        }
    }

    /// 精确别名表。匹配使用完整字符串相等，**不做**包含/前缀/模糊匹配。
    ///
    /// 成本价的两个别名均来自 D-009；「核心分销渠道参考价」不是成本价别名，
    /// 单独映射为 [`SemanticColumn::ChannelPrice`]，避免误绑（F-11）。
    pub fn aliases(self) -> &'static [&'static str] {
        match self {
            SemanticColumn::Model => &["产品型号", "model"],
            SemanticColumn::Series => &["产品系列", "series"],
            SemanticColumn::UserPrice => &["用户参考价", "user_price"],
            SemanticColumn::CostPrice => &[
                "工程商参考价",
                "普通渠道参考价",
                "cost_price",
            ],
            SemanticColumn::Description => &["产品描述", "description"],
            SemanticColumn::Category => &["类别", "category"],
            SemanticColumn::MinOrder => &["最小提货量", "min_order"],
            SemanticColumn::ChannelPrice => &["核心分销渠道参考价", "channel_price"],
        }
    }
}

/// 列映射失败的具体原因。所有原因都归入 [`IngestError::UnknownColumn`]，
/// 以保证「0 命中 / 2 命中」都有明确、可机检的错误，而非静默回退。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnknownColumnReason {
    /// 表头字符串在全部别名表中 0 命中。
    NoAliasMatch { header: String },
    /// 一个表头同时命中多个语义列，无法确定唯一归属。
    AmbiguousAlias {
        header: String,
        semantics: Vec<&'static str>,
    },
    /// 必需语义列没有任何表头命中（别名 0 命中）。
    MissingRequired { semantic: &'static str },
    /// 同一语义列被两个不同表头命中（别名 2 命中）。
    DuplicateSemantic {
        semantic: &'static str,
        first: usize,
        second: usize,
    },
}

/// 导入阶段错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IngestError {
    /// 列别名无法唯一确定；禁止模糊回退。
    UnknownColumn { reason: UnknownColumnReason },
    /// 表头列数不是支持的 7 列 / 8 列布局。
    UnsupportedLayout { column_count: usize },
    /// 数据行的某个单元格解析失败（价格不是数字、型号为空、列数不足等）。
    BadField {
        line: usize,
        column: &'static str,
        value: String,
        reason: &'static str,
    },
    /// 槽位注册表为空：拒绝写入任何参数（规格 §八 `REGISTRY_EMPTY`，B-84-2）。
    ///
    /// 为什么是错误而不是警告：空表下每一行锚点都「不在册」→ 全判 E3 → R 归零。
    /// 让这种导入成功落库，等于把「注册表没建」伪装成「数据质量差」。
    RegistryEmpty,
    /// 参数行被不变量拒绝（定位到型号 / 槽位见 detail）。
    ParamRejected { detail: String },
}

impl fmt::Display for IngestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IngestError::UnknownColumn { reason } => match reason {
                UnknownColumnReason::NoAliasMatch { header } => {
                    write!(f, "UnknownColumn: 表头 `{header}` 别名 0 命中，禁止模糊匹配")
                }
                UnknownColumnReason::AmbiguousAlias { header, semantics } => write!(
                    f,
                    "UnknownColumn: 表头 `{header}` 命中多个语义列 {}，无法确定唯一列",
                    semantics.join(", ")
                ),
                UnknownColumnReason::MissingRequired { semantic } => write!(
                    f,
                    "UnknownColumn: 必需语义列 `{semantic}` 别名 0 命中"
                ),
                UnknownColumnReason::DuplicateSemantic {
                    semantic,
                    first,
                    second,
                } => write!(
                    f,
                    "UnknownColumn: 语义列 `{semantic}` 同时命中第 {first} 与第 {second} 列"
                ),
            },
            IngestError::UnsupportedLayout { column_count } => {
                write!(
                    f,
                    "UnsupportedLayout: 表头 {column_count} 列，仅支持 7 列或 8 列报价单"
                )
            }
            IngestError::RegistryEmpty => write!(
                f,
                "RegistryEmpty: 槽位注册表为空，拒绝导入参数（REGISTRY_EMPTY；先建注册表再导入）"
            ),
            IngestError::ParamRejected { detail } => {
                write!(f, "ParamRejected: {detail}")
            }
            IngestError::BadField { line, column, value, reason } => write!(
                f,
                "BadField: 第 {line} 行 `{column}` = `{value}` 无法解析（{reason}）"
            ),
        }
    }
}

impl std::error::Error for IngestError {}

/// 7 列 / 8 列表头到列下标的映射；下标为 0 基。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnMap {
    pub model: usize,
    pub series: usize,
    pub user_price: usize,
    pub cost_price: usize,
    pub description: usize,
    pub category: usize,
    pub min_order: usize,
    /// 仅 8 列布局存在；7 列布局固定为 `None`。
    pub channel_price: Option<usize>,
    pub column_count: usize,
}

impl ColumnMap {
    /// 返回布局名，便于审计日志区分两种报价单。
    pub fn layout(&self) -> &'static str {
        if self.channel_price.is_some() {
            "8-column"
        } else {
            "7-column"
        }
    }
}

/// 按精确别名把表头映射为 [`ColumnMap`]。
///
/// # Errors
/// - 列数不是 7 / 8 → [`IngestError::UnsupportedLayout`]。
/// - 任一表头 0 命中、多个语义命中，或必需列缺失 / 重复 →
///   [`IngestError::UnknownColumn`]。
pub fn map_columns(headers: &[&str]) -> Result<ColumnMap, IngestError> {
    if headers.len() != 7 && headers.len() != 8 {
        return Err(IngestError::UnsupportedLayout {
            column_count: headers.len(),
        });
    }

    let mut slots: [Option<usize>; 8] = [None; 8];
    let all = [
        SemanticColumn::Model,
        SemanticColumn::Series,
        SemanticColumn::UserPrice,
        SemanticColumn::CostPrice,
        SemanticColumn::Description,
        SemanticColumn::Category,
        SemanticColumn::MinOrder,
        SemanticColumn::ChannelPrice,
    ];

    for (index, raw_header) in headers.iter().enumerate() {
        let header = raw_header.trim();
        let mut matched: Vec<SemanticColumn> = Vec::new();
        for semantic in all {
            if semantic.aliases().iter().any(|alias| *alias == header) {
                matched.push(semantic);
            }
        }
        match matched.len() {
            0 => {
                return Err(IngestError::UnknownColumn {
                    reason: UnknownColumnReason::NoAliasMatch {
                        header: header.to_owned(),
                    },
                })
            }
            1 => {
                let semantic = matched[0];
                let slot = semantic as usize;
                if let Some(first) = slots[slot] {
                    return Err(IngestError::UnknownColumn {
                        reason: UnknownColumnReason::DuplicateSemantic {
                            semantic: semantic.name(),
                            first,
                            second: index,
                        },
                    });
                }
                slots[slot] = Some(index);
            }
            _ => {
                return Err(IngestError::UnknownColumn {
                    reason: UnknownColumnReason::AmbiguousAlias {
                        header: header.to_owned(),
                        semantics: matched.iter().map(|item| item.name()).collect(),
                    },
                })
            }
        }
    }

    let mut required = Vec::with_capacity(7);
    for semantic in SemanticColumn::REQUIRED {
        let slot = slots[semantic as usize].ok_or_else(|| IngestError::UnknownColumn {
            reason: UnknownColumnReason::MissingRequired {
                semantic: semantic.name(),
            },
        })?;
        required.push(slot);
    }

    // REQUIRED 顺序与下方解构顺序一致，由测试 column_map_7col / _8col 锁定。
    Ok(ColumnMap {
        model: required[0],
        series: required[1],
        user_price: required[2],
        cost_price: required[3],
        description: required[4],
        category: required[5],
        min_order: required[6],
        channel_price: slots[SemanticColumn::ChannelPrice as usize],
        column_count: headers.len(),
    })
}

/// 一行报价单（已按 [`ColumnMap`] 取值并校验过类型）。
#[derive(Debug, Clone, PartialEq)]
pub struct QuoteRow {
    pub model: String,
    pub series: Option<String>,
    /// 单价 = 用户参考价（D-008，不可切换）。
    pub price: f64,
    /// 成本价 = 工程商 / 普通渠道参考价（D-009）。允许缺失：缺失时**不得**回落成 price（R-32）。
    pub cost: Option<f64>,
    pub min_order_qty: u32,
    pub description: Option<String>,
    pub category: Option<String>,
    /// 8 列布局的「核心分销渠道参考价」；7 列布局恒为 None。**不是成本价**（F-11）。
    pub channel_price: Option<f64>,
}

/// 解析结果：行 + 去重 + 跳过的行。
///
/// `skipped` 必须被打印出来（第 82 轮口径：不许静默）。真实报价单里有页脚/小计行，
/// 它们没有型号——静默丢掉会让「导入 540 行得到 537 台」看起来像 bug；
/// 当成错误又会让人无法导入合法文件。故：跳过 + 逐行留痕，由调用方决定要不要追。
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedQuote {
    pub rows: Vec<QuoteRow>,
    pub dropped_duplicates: usize,
    pub skipped: Vec<SkippedRow>,
}

/// 被跳过的行（只有行号与原因，不落业务值）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedRow {
    pub line: usize,
    pub reason: &'static str,
}

/// 解析整张表（含表头）。`csv` 用逗号分隔、支持双引号包裹与 `""` 转义。
///
/// 为什么模型自己写 CSV 解析：openpyxl 已把单元格转成文本，这里只需要「按 RFC 4180
/// 切分」，引第三方 CSV crate 只为这点功能不划算；格式不合法时**报错**而不是猜。
pub fn parse_csv(csv: &str) -> Result<ParsedQuote, IngestError> {
    // BOM 容错：Excel 另存的 CSV 常带 U+FEFF，不剥掉会让第一列表头变成 `\u{feff}产品型号`，
    // 别名精确匹配必然 0 命中——这不是「表头不认识」，是编码前缀，报 UnknownColumn 会误导人。
    let csv = csv.strip_prefix('\u{feff}').unwrap_or(csv);
    let mut lines = line_records(csv);
    let header = lines
        .next()
        .ok_or(IngestError::UnsupportedLayout { column_count: 0 })?;
    let headers: Vec<&str> = header.iter().map(|s| s.as_str()).collect();
    let map = map_columns(&headers)?;

    let mut rows: Vec<QuoteRow> = Vec::new();
    let mut skipped: Vec<SkippedRow> = Vec::new();
    let mut dropped = 0usize;
    for (offset, cells) in lines.enumerate() {
        let line = offset + 2; // 1 基行号：表头是第 1 行
        if cells.iter().all(|c| c.trim().is_empty()) {
            continue;
        }
        if cells.len() < map.column_count {
            return Err(IngestError::BadField {
                line,
                column: "row",
                value: cells.len().to_string(),
                reason: "单元格数少于表头列数",
            });
        }
        let get = |i: usize| cells[i].trim().to_string();
        let model = get(map.model);
        if model.is_empty() {
            skipped.push(SkippedRow { line, reason: "型号为空（页脚/小计/空行）" });
            continue;
        }
        let price = parse_money(&get(map.user_price), line, "user_price")?;
        let cost = match parse_optional_money(&get(map.cost_price), line, "cost_price")? {
            Some(v) => Some(v),
            None => None,
        };
        let channel_price = match map.channel_price {
            Some(i) => parse_optional_money(&get(i), line, "channel_price")?,
            None => None,
        };
        let min_order_qty = match get(map.min_order).parse::<u32>() {
            Ok(v) if v >= 1 => v,
            Ok(v) => {
                return Err(IngestError::BadField {
                    line,
                    column: "min_order",
                    value: v.to_string(),
                    reason: "最小提货量必须 ≥ 1",
                })
            }
            Err(_) => {
                return Err(IngestError::BadField {
                    line,
                    column: "min_order",
                    value: get(map.min_order),
                    reason: "最小提货量不是整数",
                })
            }
        };
        let opt = |s: String| if s.is_empty() { None } else { Some(s) };
        let row = QuoteRow {
            model: model.clone(),
            series: opt(get(map.series)),
            price,
            cost,
            min_order_qty,
            description: opt(get(map.description)),
            category: opt(get(map.category)),
            channel_price,
        };
        match rows.iter().position(|r| r.model == model) {
            Some(i) => {
                rows[i] = row;
                dropped += 1;
            }
            None => rows.push(row),
        }
    }
    Ok(ParsedQuote { rows, dropped_duplicates: dropped, skipped })
}

/// 金额：允许千分位逗号、货币符号与空白；解析成 `f64`。负数直接拒——报价单里出现负价
/// 只可能是解析错位或脏数据，静默收下会污染成本口径。
fn parse_money(raw: &str, line: usize, column: &'static str) -> Result<f64, IngestError> {
    match parse_optional_money(raw, line, column)? {
        Some(v) => Ok(v),
        None => Err(IngestError::BadField {
            line,
            column,
            value: String::new(),
            reason: "必填金额为空",
        }),
    }
}

fn parse_optional_money(
    raw: &str,
    line: usize,
    column: &'static str,
) -> Result<Option<f64>, IngestError> {
    let cleaned: String = raw
        .chars()
        .filter(|c| !matches!(c, ',' | '¥' | '￥' | ' ' | '\u{3000}'))
        .collect();
    if cleaned.is_empty() || cleaned == "-" || cleaned == "—" {
        return Ok(None);
    }
    match cleaned.parse::<f64>() {
        Ok(v) if v >= 0.0 => Ok(Some(v)),
        Ok(v) => Err(IngestError::BadField {
            line,
            column,
            value: v.to_string(),
            reason: "金额不得为负",
        }),
        Err(_) => Err(IngestError::BadField {
            line,
            column,
            value: raw.to_string(),
            reason: "不是数字",
        }),
    }
}

/// 把文本切成「行 × 单元格」，处理双引号包裹与 `""` 转义、CRLF。
fn line_records(text: &str) -> impl Iterator<Item = Vec<String>> + '_ {
    let mut records: Vec<Vec<String>> = Vec::new();
    let mut cur: Vec<String> = Vec::new();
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
            '"' => in_quotes = true,
            ',' if !in_quotes => {
                cur.push(std::mem::take(&mut cell));
            }
            '\r' if !in_quotes => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                cur.push(std::mem::take(&mut cell));
                records.push(std::mem::take(&mut cur));
            }
            '\n' if !in_quotes => {
                cur.push(std::mem::take(&mut cell));
                records.push(std::mem::take(&mut cur));
            }
            other => cell.push(other),
        }
    }
    if !cell.is_empty() || !cur.is_empty() {
        cur.push(cell);
        records.push(cur);
    }
    records.into_iter()
}

/// 导入结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub inserted: usize,
    /// 跨文件重复且**价格完全一致**：视为同一条，计数后不动库。
    pub merged_identical: usize,
    /// 跨文件重复但价格不一致：不写、不覆盖，整体报错交人看。
    pub conflicts: Vec<String>,
}

/// 把一个解析结果写进库：先落 `quote_file`，再落 `sku`。
///
/// 角色一律写 `unknown`：角色分类是独立一步（D-021 / D-202），导入阶段替用户猜角色，
/// 等于把光模块当整机推荐出去。`unknown` 不参与推荐，安全侧。
///
/// 跨文件同型号的处理（实测 2026-12-08：251/537/537 三份并集 537，重叠部分价格 100% 相同）：
/// - 价格、成本、最小提货量都相同 → `merged_identical`，不重复写；
/// - 任一项不同 → 记入 `conflicts`，**整体拒绝提交**，由人决定「谁是最新版」。
///   静默后写覆盖，会让「同一型号两个价」变成没人知道的事实。
/// 参数导入入口（M1 #9）。**写库前先判注册表非空**——这是规格 §八 的硬护栏，
/// 不是可选优化（B-84-2）：
///
/// 空注册表下 `anchor_ok` 对每一行都为假 → 全部参数判 E3 → R 归零；而 E3 又恰好是
/// 「手工补录无锚点」的合法等级，于是 `check_all` 会**静默放行**。等有人发现 R=0，
/// 最省事的动作是去放宽 `anchor_ok`，而不是先把注册表建起来。护栏必须挡在写之前，
/// 挡在写之后等于没挡。
///
/// 返回成功写入的条数；任一行被不变量拒绝则整批失败（不半量落库）。
pub fn import_params(
    conn: &rusqlite::Connection,
    registry: &ictwb_schema::SlotRegistry,
    params: &[ictwb_schema::SkuParam],
) -> Result<usize, IngestError> {
    if registry.is_empty() {
        return Err(IngestError::RegistryEmpty);
    }
    let tx = conn
        .unchecked_transaction()
        .map_err(|e| IngestError::ParamRejected { detail: format!("开事务失败：{e}") })?;
    for p in params {
        // 空注册表的最终裁决在 `ictwb_db::upsert_param` 内部（C-85-2）：
        // 上面的入口判断只是为了尽早失败、给出带 `REGISTRY_EMPTY` 语义的错误码；
        // 若哪天有人删了入口判断，底层仍会挡住。这里把底层错误映射回同一错误码，
        // 不让它退化成含糊的 `ParamRejected`。
        ictwb_db::upsert_param(&tx, p, registry).map_err(|e| match e {
            ictwb_db::UpsertError::RegistryEmpty => IngestError::RegistryEmpty,
            other => IngestError::ParamRejected {
                detail: format!("{} / {:?}: {other}", p.sku_model, p.slot_id),
            },
        })?;
    }
    tx.commit()
        .map_err(|e| IngestError::ParamRejected { detail: format!("提交失败：{e}") })?;
    Ok(params.len())
}

pub fn import_quote(
    conn: &rusqlite::Connection,
    quote_file_id: &str,
    brand: &str,
    file_sha256: &str,
    quote_date: Option<&str>,
    column_map_json: &str,
    parsed: &ParsedQuote,
) -> Result<ImportReport, String> {
    let mut report = ImportReport::default();
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO quote_file (quote_file_id, brand, file_sha256, quote_date, column_map_json, row_count)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        rusqlite::params![quote_file_id, brand, file_sha256, quote_date, column_map_json, parsed.rows.len() as i64],
    )
    .map_err(|e| format!("quote_file 写入失败：{e}"))?;

    for row in &parsed.rows {
        let existing: Option<(f64, Option<f64>, i64)> = tx
            .query_row(
                "SELECT price, cost, min_order_qty FROM sku WHERE sku_id = ?1",
                rusqlite::params![row.model],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .ok();
        if let Some((price, cost, moq)) = existing {
            let same = (price - row.price).abs() < f64::EPSILON
                && match (cost, row.cost) {
                    (None, None) => true,
                    (Some(a), Some(b)) => (a - b).abs() < f64::EPSILON,
                    _ => false,
                }
                && moq as u32 == row.min_order_qty;
            if same {
                report.merged_identical += 1;
            } else {
                report.conflicts.push(format!(
                    "{}: 库内 price={price} cost={cost:?} moq={moq} / 本次 price={} cost={:?} moq={}",
                    row.model, row.price, row.cost, row.min_order_qty
                ));
            }
            continue;
        }
        tx.execute(
            "INSERT INTO sku (sku_id, brand, series, role, price, cost, min_order_qty, quote_file_id, note)
             VALUES (?1, ?2, ?3, 'unknown', ?4, ?5, ?6, ?7, ?8)",
            rusqlite::params![
                row.model,
                brand,
                row.series,
                row.price,
                row.cost,
                row.min_order_qty as i64,
                quote_file_id,
                row.description,
            ],
        )
        .map_err(|e| format!("sku `{}` 写入失败：{e}", row.model))?;
        report.inserted += 1;
    }

    if !report.conflicts.is_empty() {
        // 不 commit：整个文件当作未导入，避免「一半新一半旧」
        return Err(format!(
            "检测到 {} 个同型号价格冲突，本文件未写入：\n{}",
            report.conflicts.len(),
            report.conflicts.join("\n")
        ));
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用注册表：只登记一个槽（与 `core/db` 测试同口径）。
    fn test_registry() -> ictwb_schema::SlotRegistry {
        ictwb_schema::SlotRegistry::new().with("poe_budget_w", 2)
    }

    #[test]
    fn import_params_rejects_empty_registry() {
        // B-84-2：空注册表下导参数必须直接报 REGISTRY_EMPTY，且**一条都不写**。
        let db = ictwb_db::Db::open_in_memory(&test_registry()).unwrap();
        let conn = db.connection();
        let mut p = ictwb_schema::SkuParam {
            sku_model: "TEST-REG".into(),
            slot_id: Some("poe_budget_w".into()),
            normalization_target_version: Some(2),
            param_value_raw: Some("370".into()),
            norm_value: Some("370".into()),
            source_url: Some("https://example.invalid/p".into()),
            source_type: "official_field".into(),
            fetched_at: None,
            verified: true,
            manual_entry: false,
            evidence_grade: ictwb_schema::Grade::E1,
            source_count: 1,
            source_domains: vec!["example.invalid".into()],
        };
        p.fetched_at = None;
        let empty = ictwb_schema::SlotRegistry::new();
        assert!(empty.is_empty());
        let err = import_params(conn, &empty, &[p]).unwrap_err();
        assert!(matches!(err, IngestError::RegistryEmpty), "{err}");
        let n: i64 = conn
            .query_row("SELECT count(*) FROM sku_param", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0, "被护栏拒绝时不得留下任何行");
    }

    #[test]
    fn import_params_writes_with_valid_registry() {
        let db = ictwb_db::Db::open_in_memory(&test_registry()).unwrap();
        let conn = db.connection();
        conn.execute(
            "INSERT INTO quote_file (quote_file_id, brand, file_sha256, column_map_json)
             VALUES ('qf-p','brand-neutral','deadbeef','{}')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sku (sku_id, brand, role, price, cost, quote_file_id)
             VALUES ('TEST-PRM','brand-neutral','finished',100.0,80.0,'qf-p')",
            [],
        )
        .unwrap();
        let p = ictwb_schema::SkuParam {
            sku_model: "TEST-PRM".into(),
            slot_id: Some("poe_budget_w".into()),
            normalization_target_version: Some(2),
            param_value_raw: Some("370".into()),
            norm_value: Some("370".into()),
            source_url: Some("https://example.invalid/p".into()),
            source_type: "official_field".into(),
            fetched_at: Some("2026-12-08T00:00:00Z".into()),
            verified: true,
            manual_entry: false,
            evidence_grade: ictwb_schema::Grade::E1,
            source_count: 1,
            source_domains: vec!["example.invalid".into()],
        };
        assert_eq!(import_params(conn, &test_registry(), &[p.clone()]).unwrap(), 1);

        // 无锚点行（slot NULL）也要能 upsert 成一行，不能翻倍（B-84-1 的入口侧验证）
        let mut clue = p.clone();
        clue.slot_id = None;
        clue.normalization_target_version = None;
        clue.evidence_grade = ictwb_schema::Grade::E2;
        clue.norm_value = None;
        clue.verified = false;
        clue.source_type = "quote_desc".into();
        import_params(conn, &test_registry(), &[clue.clone()]).unwrap();
        import_params(conn, &test_registry(), &[clue]).unwrap();
        let n: i64 = conn
            .query_row(
                "SELECT count(*) FROM sku_param WHERE slot_id IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1, "无锚点行重复导入必须覆盖，不得翻倍");
    }

    /// 7 列布局：缺少 channel_price，其余 7 列按语义名映射。
    #[test]
    fn column_map_7col() {
        let headers = [
            "产品型号",
            "产品系列",
            "用户参考价",
            "最小提货量",
            "工程商参考价",
            "产品描述",
            "类别",
        ];
        let map = map_columns(&headers).expect("7 列必须映射成功");
        assert_eq!(map.model, 0);
        assert_eq!(map.series, 1);
        assert_eq!(map.user_price, 2);
        assert_eq!(map.min_order, 3);
        assert_eq!(map.cost_price, 4);
        assert_eq!(map.description, 5);
        assert_eq!(map.category, 6);
        assert_eq!(map.channel_price, None);
        assert_eq!(map.column_count, 7);
        assert_eq!(map.layout(), "7-column");
    }

    /// 8 列布局：多出的渠道价格列只进 channel_price，不改变 cost_price。
    #[test]
    fn column_map_8col() {
        let headers = [
            "产品型号",
            "产品系列",
            "用户参考价",
            "最小提货量",
            "核心分销渠道参考价",
            "工程商参考价",
            "产品描述",
            "类别",
        ];
        let map = map_columns(&headers).expect("8 列必须映射成功");
        assert_eq!(map.model, 0);
        assert_eq!(map.series, 1);
        assert_eq!(map.user_price, 2);
        assert_eq!(map.min_order, 3);
        assert_eq!(map.channel_price, Some(4));
        assert_eq!(map.cost_price, 5);
        assert_eq!(map.description, 6);
        assert_eq!(map.category, 7);
        assert_eq!(map.column_count, 8);
        assert_eq!(map.layout(), "8-column");
    }

    /// 别名 0 命中必须明确报错；禁止把「渠道参考价」模糊绑到成本价。
    #[test]
    fn alias_zero_miss_errors() {
        let fuzzy_headers = [
            "产品型号",
            "产品系列",
            "用户参考价",
            "最小提货量",
            "渠道参考价",
            "产品描述",
            "类别",
        ];
        let error = map_columns(&fuzzy_headers).expect_err("模糊表头必须报错");
        assert_eq!(
            error,
            IngestError::UnknownColumn {
                reason: UnknownColumnReason::NoAliasMatch {
                    header: "渠道参考价".to_owned(),
                },
            }
        );

        let mut unknown_headers = fuzzy_headers;
        unknown_headers[4] = "工程商参考价";
        unknown_headers[6] = "未登记列";
        let unknown = map_columns(&unknown_headers).expect_err("未知表头必须报错");
        assert!(matches!(unknown, IngestError::UnknownColumn { .. }));

        let no_cost = [
            "产品型号",
            "产品系列",
            "用户参考价",
            "最小提货量",
            "产品描述",
            "类别",
            "核心分销渠道参考价",
        ];
        let absent = map_columns(&no_cost).expect_err("必需列缺失必须报错");
        assert_eq!(
            absent,
            IngestError::UnknownColumn {
                reason: UnknownColumnReason::MissingRequired {
                    semantic: "cost_price",
                },
            }
        );
    }

    /// 成本价两个别名同时出现属于 2 命中，必须报错而非取第一列。
    #[test]
    fn alias_two_hits_error() {
        let headers = [
            "产品型号",
            "产品系列",
            "用户参考价",
            "最小提货量",
            "工程商参考价",
            "普通渠道参考价",
            "产品描述",
            "类别",
        ];
        let error = map_columns(&headers).expect_err("成本价 2 命中必须报错");
        assert_eq!(
            error,
            IngestError::UnknownColumn {
                reason: UnknownColumnReason::DuplicateSemantic {
                    semantic: "cost_price",
                    first: 4,
                    second: 5,
                },
            }
        );
    }

    /// 中性英文语义名可用于规范化后的表头。
    #[test]
    fn english_semantic_aliases() {
        let headers = [
            "model",
            "series",
            "user_price",
            "min_order",
            "cost_price",
            "description",
            "category",
        ];
        let map = map_columns(&headers).expect("中性语义名必须映射成功");
        assert_eq!(map.user_price, 2);
        assert_eq!(map.cost_price, 4);
    }

    /// 非 7 / 8 列表头直接拒绝布局。
    #[test]
    fn unsupported_layout_errors() {
        let headers = ["model"];
        assert_eq!(
            map_columns(&headers),
            Err(IngestError::UnsupportedLayout { column_count: 1 })
        );
    }
    fn csv_7col(body: &str) -> String {
        format!(
            "产品型号,产品系列,用户参考价,工程商参考价,产品描述,类别,最小提货量\n{body}"
        )
    }

    #[test]
    fn parse_csv_reads_7col_and_keeps_cost_separate() {
        let csv = csv_7col("TEST-A,系列甲,1000,800,\"含,逗号的描述\",交换机,1");
        let p = parse_csv(&csv).unwrap();
        assert_eq!(p.rows.len(), 1);
        assert_eq!(p.rows[0].price, 1000.0);
        assert_eq!(p.rows[0].cost, Some(800.0));
        assert_eq!(p.rows[0].description.as_deref(), Some("含,逗号的描述"));
        assert_eq!(p.rows[0].channel_price, None);
        assert_eq!(p.dropped_duplicates, 0);
    }

    #[test]
    fn missing_cost_stays_none_not_price() {
        // R-32 的关键负例：成本缺失不得回落成 price，否则比价口径被污染
        let csv = csv_7col("TEST-B,系列乙,1000,,无成本,交换机,1");
        let p = parse_csv(&csv).unwrap();
        assert_eq!(p.rows[0].cost, None, "成本缺失必须是 None");
        assert_eq!(p.rows[0].price, 1000.0);
    }

    #[test]
    fn negative_price_rejected() {
        let csv = csv_7col("TEST-C,系列丙,-1,2,x,交换机,1");
        let err = parse_csv(&csv).unwrap_err();
        assert!(matches!(
            err,
            IngestError::BadField { column: "user_price", .. }
        ), "{err}");
    }

    #[test]
    fn min_order_zero_rejected() {
        let csv = csv_7col("TEST-D,系列丁,10,8,x,交换机,0");
        let err = parse_csv(&csv).unwrap_err();
        assert!(matches!(
            err,
            IngestError::BadField { column: "min_order", .. }
        ), "{err}");
    }

    #[test]
    fn duplicate_model_keeps_last_and_counts() {
        let csv = csv_7col(
            "TEST-E,甲,100,80,v1,交换机,1\nTEST-E,甲,120,90,v2,交换机,1",
        );
        let p = parse_csv(&csv).unwrap();
        assert_eq!(p.rows.len(), 1);
        assert_eq!(p.rows[0].price, 120.0, "后出现者覆盖");
        assert_eq!(p.dropped_duplicates, 1);
    }

    #[test]
    fn import_writes_unknown_role_and_blocks_same_sha() {
        let db = ictwb_db::Db::open_in_memory(&test_registry()).unwrap();
        let conn = db.connection();
        let csv = csv_7col("TEST-G,甲,100,80,x,交换机,1\nTEST-H,乙,200,,y,交换机,2");
        let parsed = parse_csv(&csv).unwrap();
        let rep = import_quote(conn, "qf-1", "brand-neutral", "sha-1", Some("261123"), "{}", &parsed).unwrap();
        assert_eq!(rep.inserted, 2);

        let roles: Vec<String> = conn
            .prepare("SELECT role FROM sku ORDER BY sku_id").unwrap()
            .query_map([], |r| r.get(0)).unwrap()
            .map(|r| r.unwrap()).collect();
        assert_eq!(roles, vec!["unknown", "unknown"], "导入阶段不得替用户猜角色");

        let cost: Option<f64> = conn
            .query_row("SELECT cost FROM sku WHERE sku_id='TEST-H'", [], |r| r.get(0)).unwrap();
        assert_eq!(cost, None, "缺失成本必须落 NULL，不得回落 price");

        let again = import_quote(conn, "qf-2", "brand-neutral", "sha-1", None, "{}", &parsed);
        assert!(again.is_err(), "同 sha256 重复导入必须被 UNIQUE 挡住");
    }

    #[test]
    fn bom_prefixed_header_is_tolerated() {
        let csv = format!("\u{feff}{}", csv_7col("TEST-BOM,甲,10,8,x,交换机,1"));
        let p = parse_csv(&csv).expect("带 BOM 的 Excel 导出必须能读");
        assert_eq!(p.rows.len(), 1);
        assert_eq!(p.rows[0].model, "TEST-BOM");
    }

    #[test]
    fn empty_model_row_is_skipped_not_fatal() {
        let csv = csv_7col("TEST-S1,甲,10,8,x,交换机,1\n,,,,,,合计\nTEST-S2,乙,20,16,y,交换机,1");
        let p = parse_csv(&csv).unwrap();
        assert_eq!(p.rows.len(), 2, "合法行照收");
        assert_eq!(p.skipped.len(), 1);
        assert_eq!(p.skipped[0].line, 3, "跳过必须留行号，否则无法追");
    }

    #[test]
    fn cross_file_identical_price_merges() {
        let db = ictwb_db::Db::open_in_memory(&test_registry()).unwrap();
        let conn = db.connection();
        let a = parse_csv(&csv_7col("TEST-M,甲,100,80,x,交换机,1")).unwrap();
        let b = parse_csv(&csv_7col("TEST-M,甲,100,80,x,交换机,1\nTEST-N,乙,200,160,y,交换机,1")).unwrap();
        let r1 = import_quote(conn, "qf-a", "b", "sha-a", None, "{}", &a).unwrap();
        assert_eq!(r1.inserted, 1);
        let r2 = import_quote(conn, "qf-b", "b", "sha-b", None, "{}", &b).unwrap();
        assert_eq!(r2.inserted, 1, "新型号照收");
        assert_eq!(r2.merged_identical, 1, "同价重复算合并，不算新写入");
        assert!(r2.conflicts.is_empty());
    }

    #[test]
    fn cross_file_price_conflict_rejects_whole_file() {
        let db = ictwb_db::Db::open_in_memory(&test_registry()).unwrap();
        let conn = db.connection();
        let a = parse_csv(&csv_7col("TEST-P,甲,100,80,x,交换机,1")).unwrap();
        let b = parse_csv(&csv_7col("TEST-P,甲,120,80,x,交换机,1\nTEST-Q,乙,9,8,y,交换机,1")).unwrap();
        import_quote(conn, "qf-a", "b", "sha-a", None, "{}", &a).unwrap();
        let err = import_quote(conn, "qf-b", "b", "sha-b", None, "{}", &b).unwrap_err();
        assert!(err.contains("价格冲突"), "{err}");
        let n: i64 = conn.query_row("SELECT count(*) FROM sku", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1, "冲突时整份文件回滚，不得半写");
    }

    #[test]
    fn short_row_rejected_with_line_number() {
        let csv = csv_7col("TEST-F,甲,10,8,x");
        let err = parse_csv(&csv).unwrap_err();
        match err {
            IngestError::BadField { line, column: "row", .. } => assert_eq!(line, 2),
            other => panic!("期望 BadField(row)，实际 {other}"),
        }
    }
}
