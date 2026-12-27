//! 报价单导入的表头列映射（D-E5 / F-11 / R-05）。
//!
//! 只按**精确别名**匹配列语义，绝不按列序号硬编码、绝不子串/模糊回退。
//! 7 列与 8 列两种报价单共用 7 个必需列；「附加渠道价格列」在 8 列布局中
//! 可选出现，在 7 列布局中必须为 `None`。别名 0 命中或 2 命中一律返回
//! [`IngestError::UnknownColumn`]，由调用方显式处理，不得静默取错价格列。
//!
//! R-03：本模块不含任何厂商品牌 / 域名 / 具体型号字面；别名均为通用列名
//! 或中性语义名，业务取值只来自用户提供的报价单文件。

pub mod assemble;
pub mod ask;
pub mod doc;
pub mod external_cli;
pub mod file_request;
pub mod manual_edit;
pub mod nlq;
pub mod ocr;
pub mod official_param_sync;
pub mod link;
pub mod local_llm;
pub mod paths;
pub mod plan;
pub mod plan_preview;
pub mod quote_file;
pub mod role_classify;
pub mod refine;
pub mod selected_constraints;
pub mod semantic;
pub mod substitution_notice;
pub mod text_request;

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

/// 界面报价导入用：按已映射列构造一行；客户侧最小提货量已取消（D-571），固定写 1。
/// 字段在这里集中构造，界面导入文件不用再写该字段名。
pub fn ui_quote_row(
    model: String,
    series: Option<String>,
    price: f64,
    cost: Option<f64>,
    description: Option<String>,
    category: Option<String>,
    channel_price: Option<f64>,
) -> QuoteRow {
    QuoteRow {
        model,
        series,
        price,
        cost,
        min_order_qty: 1,
        description,
        category,
        channel_price,
    }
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
    /// 本次真正新增入库的型号清单（用于导入后只自动补参这些新型号）。
    pub inserted_models: Vec<String>,
    /// 这份报价单文件之前已经导入过（按文件内容指纹判定），不是错误。
    pub duplicate_file: bool,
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
    let today = ictwb_spec_job::schedule::today(conn).map_err(|e| e.to_string())?;
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let existing_id: Option<String> = tx
        .query_row(
            "SELECT quote_file_id FROM quote_file WHERE file_sha256 = ?1",
            rusqlite::params![file_sha256],
            |r| r.get(0),
        )
        .ok();
    report.duplicate_file = existing_id.is_some();
    let effective_quote_file_id = existing_id
        .clone()
        .unwrap_or_else(|| quote_file_id.to_string());
    if report.duplicate_file {
        tx.execute(
            "UPDATE quote_file
                SET brand = ?2,
                    quote_date = COALESCE(?3, quote_date),
                    column_map_json = ?4,
                    row_count = ?5
              WHERE file_sha256 = ?1",
            rusqlite::params![file_sha256, brand, quote_date, column_map_json, parsed.rows.len() as i64],
        )
        .map_err(|e| format!("记录报价单导入信息失败：{e}"))?;
    } else {
        tx.execute(
            "INSERT INTO quote_file (quote_file_id, brand, file_sha256, quote_date, column_map_json, row_count)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![quote_file_id, brand, file_sha256, quote_date, column_map_json, parsed.rows.len() as i64],
        )
        .map_err(|e| format!("记录报价单导入信息失败：{e}"))?;
    }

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
                effective_quote_file_id,
                row.description,
            ],
        )
        .map_err(|e| format!("型号 `{}` 写入产品库失败：{e}", row.model))?;
        // D-587：新型号入库即入补参队列（当天就排一次）。只对新插入的行排队——
        // 老型号重复导入不重排、更不清零已有进度（`enqueue` 自己也是幂等的）。
        // 用 `date('now','localtime')` 而不是系统时钟：与库里的 `due_on` 同源。
        ictwb_spec_job::schedule::enqueue(&tx, &row.model, &today)
            .map_err(|e| format!("型号 `{}` 入补参队列失败：{e}", row.model))?;
        report.inserted_models.push(row.model.clone());
        report.inserted += 1;
    }

    if !report.conflicts.is_empty() {
        // 不 commit：整个文件当作未导入，避免「一半新一半旧」
        return Err(format!(
            "这份报价单里有 {} 个型号和库内价格不一致，本次没有写入任何内容：\n{}",
            report.conflicts.len(),
            report.conflicts.join("\n")
        ));
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(report)
}

/// dump 里一条参数行的键名。**解析器与闸门必须共用这两个常量**：
/// 闸门问「这个型号有没有一条认得出的参数」，解析器写库时读的也是这两个键，
/// 两处各写各的字符串，字段一改名就变成「闸门说有、解析器说没有」（review 380 P3-2）。
pub const SPEC_ITEM_TITLE_KEY: &str = "title";
pub const SPEC_ITEM_VALUE_KEY: &str = "val";

/// 这一条 item 是解析器认得的参数行吗（两个键都在、都是字符串）。
/// 纯 `{}`、`{"t":"PoE"}`、`{"attrName":"PoE","attrValue":"30W"}`（字段改名漂移）都不算——
/// 「有参数」不能用「数组非空」冒充（review 380 P3-380-2）。
pub fn is_known_spec_item(v: &serde_json::Value) -> bool {
    v.get(SPEC_ITEM_TITLE_KEY).and_then(|x| x.as_str()).is_some()
        && v.get(SPEC_ITEM_VALUE_KEY).and_then(|x| x.as_str()).is_some()
}

/// 一批 dump 的「看懂了几个」证据。三个数必须分开记，不能再用裸 `usize`：
///
/// - `files`：目录顶层参与补参的 `.json` 文件数（不含 `manifest.json`）；
/// - `understood`：其中**被识别成型号响应**的数量（顶层数组，或带 `data.specItems` 数组）——
///   拦截页 / 坏结构落成 `.json` 的，计进 `files` 但不计进 `understood`；
/// - `models`：`understood` 里**真有参数**的数量（至少一条带 `title`/`val` 的参数行；空数组、
///   纯 `{}`、字段改名都不算）；
/// - `shells`：识别成型号响应、但一条参数行都没有的文件名（空壳，够点名就行）；
/// - `unrecognized`：没被识别成型号响应的文件名（只留前几个，够点名就行）。
///
/// 闸门三件事一起看：`files == understood`（每个文件都看懂）、`models == understood`
/// （**每个识别成功的型号都真有参数**，不许空壳混进全量批）、非空。少任何一条都会放过一类故障——
/// 只看「有没有型号」会放过 2 真 + 3 拦截页（377）；只看 `files == understood` 会放过整批空壳（378）；
/// 只要求 `models >= 1` 会放过「1 真 + 3 空壳」（379，review 380 判 P3-379-1）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchEvidence {
    pub files: usize,
    pub understood: usize,
    pub models: usize,
    pub shells: Vec<String>,
    pub unrecognized: Vec<String>,
}

impl BatchEvidence {
    /// 三个数自洽吗（防调用方传反）。传反了就当场炸在测试里，而不是悄悄按错的数判。
    pub fn is_consistent(&self) -> bool {
        self.understood <= self.files && self.models <= self.understood
    }
}

/// dump 批次的完整性判定结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchCompleteness {
    /// 这批是否**可以**当作「抓全了」——只有它才允许把批次里缺席的型号判成「官网没有」。
    pub complete: bool,
    /// 这个结论从哪来：`manifest` ｜ `flag` ｜ `none`。写进报告，事后能追「谁说的全量」。
    pub source: &'static str,
    /// 没认下来的原因（给人看的一句话）。
    pub reason: Option<String>,
}

/// 判定 dump 批次是否抓全。**默认不认**，只有两条路能认：
///
/// 1. `<dir>/manifest.json` 写 `{"complete": true, "failed": []}`——**本批失败清单为空**才算全量；
/// 2. 命令行 `--complete --expect N`：`.json` 条数（不含 `manifest.json`）正好是 N，且 `N >= 1`。
///
/// 两条路都还要过同一道证据闸门（`evidence_gap`）：**每个 `.json` 都被识别成型号响应**、
/// **至少一个型号真有参数**。只数文件会把「WAF 拦截页落成 `<型号>.json`」当成抓到了东西；
/// 只看「有没有一个型号」会放过「2 真 + 3 拦截页」；不看 `models` 又会放过「接口返回 200 但
/// specItems 恒空」的整批空壳——三种都在同一次 `load_dump` 里，必须一起比。
///
/// **接入契约**：dump 顶层只放 `<型号>.json` 与 `manifest.json`；索引、进度、别名副本、
/// 失败产物一律放子目录（`load_dump` 不递归）。`understood == files` 把这条从惯例变成硬约束。
///
/// 为什么不再按文件名找 `api-error` / `blocked`（round 374，收 review 373 P2-1）：按名字枚举
/// 两头都错——真实 `.local/spec-dump/` 里那两个是同名**样本目录**（12-08 建的），跟今天这批无关，
/// 却让 `--complete --expect 337` 永久被拒；反过来把失败产物换个名字（`challenge` / `scrape-failed`）
/// 就照样能认下来，3 个到期型号全判 `not_found`。文件名和「这批抓没抓全」没有批次关系，
/// 该问的是「**本批**哪些型号失败了」，那只有抓取方知道，写在 `manifest.failed` 里。
///
/// 其余底线不变：磁盘 `complete: false` 时人工 `--complete` **直接被否决**；人工声明必须对账；
/// 两条路都要求本批至少 1 个型号 json（`--expect 0` 与「manifest 全量但 0 个文件」同拒）。
/// **机器声明全量的前提是先能统计失败**：统计不出来就别写 `complete:true`，退到 `--complete --expect N`。
/// 应抓名单：一行一个型号，`#` 后是注释，空行忽略。
///
/// round 399：这两件事原来写在 bin 里，没有单测可盖。抽出来以后，
/// 「注释/空行怎么算」「重名怎么算」都能在 `cargo test` 里钉住。
pub fn parse_expect_models(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let id = line.split('#').next().unwrap_or("").trim();
        // 重名只留一次：同名写两行是手误，按两行算会让「缺几个」的数字虚高。
        if !id.is_empty() && !out.iter().any(|x| x == id) {
            out.push(id.to_string());
        }
    }
    out
}

/// 名单里点名、但本批没匹配上的型号（保持名单顺序，去重）。
///
/// 只看是否出现在本批匹配结果里——**不猜**：名单说的是「我点了名」，
/// 不是「官网一定有它」，所以缺席只表示「这次没到」，不能拿去判 `not_found`。
pub fn missing_expect_models(want: &[String], matched_skus: &std::collections::BTreeSet<String>) -> Vec<String> {
    // round 418（P3-398-1）：比名不能按字面。名单是手抄的，`RG_MODEL_0115` 和 `RG/MODEL-0115`、
    // 大小写、首尾空白都会出现；字面比对会把**已经导进来**的型号判成缺席，于是整批降级、
    // `not_found` 通路永久关死——一个下划线就把一条单子废掉。
    // 归一规则只做「无歧义」的那几件：去空白、转大写、`_`↔`/`↔`-` 视同。
    fn norm(s: &str) -> String {
        s.trim().to_uppercase().replace(['_', '/', '－'], "-")
    }
    // 归一可能把两个**不同**型号折成同一个名字（`A_B` 与 `A-B`）。那种情况下不能认：
    // 认了就是让其中一个冒充另一个「已经抓到」，名单漏报、批次误判全量。
    // 只在「归一后唯一命中」时算命中；撞名按缺席处理（宁严）。
    let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for s in matched_skus {
        *counts.entry(norm(s)).or_insert(0) += 1;
    }
    let mut out: Vec<String> = Vec::new();
    for id in want {
        let hit = counts.get(&norm(id)).copied().unwrap_or(0) == 1;
        if !hit && !out.contains(id) {
            out.push(id.clone());
        }
    }
    out
}

pub fn evaluate_dump_batch(
    dir: &std::path::Path,
    flag_complete: bool,
    expect: Option<usize>,
    evidence: &BatchEvidence,
) -> BatchCompleteness {
    // 默认入口不带覆盖开关：override 只能走名字里带 override 的那个函数，防止顺手打开。
    evaluate_dump_batch_with_override(dir, flag_complete, expect, evidence, None)
}

/// 同上，但允许一次**显式、带原因**的人工覆盖（`source = "override"`）。
///
/// 为什么要有出口（review 380 P3-379-2）：三道闸全硬拒绝，撞上任一档这批就永远声明不了全量，
/// 型号退回 `not_fetched`、试满三次转人工，而人工在仓内没有出口——一次形状意外等于整队卡死。
/// 覆盖**只在正常判定不通过时生效**：这批本来就合规，就直接按 `manifest` / `flag` 返回，
/// 不记成 `override`——否则报告里全是 override，「哪次是人真拍了板」就再也查不出来（review 381 P3-381-1）。
/// 覆盖**不越过「有没有产物」**：`models == 0` 一律拒（空目录 / 全拦截页 / 全空壳），
/// 否则一句人写的理由就能宣称「官网一个型号都没有」。它只越过「证据形状」与「`--expect` 对账」这两类**人的声明**问题；
/// manifest 写 `complete:false`、`failed` 非空这两类是**机器对这批的事实陈述**，覆盖也不越过——
/// 那两档本来就只是「这批没抓全」，缺席走 `not_fetched` 会重试，不是死路。
pub fn evaluate_dump_batch_with_override(
    dir: &std::path::Path,
    flag_complete: bool,
    expect: Option<usize>,
    evidence: &BatchEvidence,
    override_reason: Option<&str>,
) -> BatchCompleteness {
    // 三个数传反了不能「安静地按看到的数判」：release 也拒（review 380 nit，debug_assert 线上不生效）。
    // 也不许被 override 吞掉：证据自己不自洽时，「人确认过」这句话没有对象。
    if !evidence.is_consistent() {
        return BatchCompleteness {
            complete: false,
            source: "none",
            reason: Some(format!(
                "内部错误：批次证据不自洽（understood/files/models 传反了？）：{evidence:?}"
            )),
        };
    }

    // manifest 只读一次，判定全用这一份：读两遍的窗口里文件被改，会出现「前一句当真、后一句当假」
    // （review 382 建议）。返回值同时接住 complete / failed / models 三段。
    let decl = read_manifest(dir);

    // **正常判定先跑**：这批本来就合规，就直接按 manifest / flag 返回，override 视为未使用。
    // 否则「带不带开关都记成 override」，每天的 report 全是 override，「哪次是真拍板」就查不出来了，
    // stderr 天天喊「人工覆盖放行」也会喊到没人看（review 381 P3-381-1）。
    let normal = evaluate_dump_batch_normal(&decl, dir, flag_complete, expect, evidence);
    if normal.complete {
        return normal;
    }

    let Some(why) = override_reason else {
        return normal;
    };
    // 机器事实（这批没抓全 / 有失败型号 / 清单与产物不是同一批）连覆盖也越不过：
    // 这几种缺席只会重试，不是死路。
    if let Some(machine) = machine_refusal(dir, &decl, evidence) {
        return BatchCompleteness { complete: false, source: "none", reason: Some(machine) };
    }
    let none = |reason: Option<String>| BatchCompleteness { complete: false, source: "none", reason };
    if why.trim().is_empty() {
        return none(Some(
            "--accept-batch 必须写清原因（谁、为什么认这批），空原因不予采纳".to_string(),
        ));
    }
    if evidence.models == 0 {
        // 覆盖是「形状有瑕疵、但确有人确认过这批产物」；`0 个型号带参数` 不是瑕疵，是**没有产物**。
        // 让它过等于用一句人写的理由宣称「官网一个型号都没有」（review 380 P2-380-1）。
        return none(Some(
            "覆盖只接受「有产物但形状有瑕疵」的批次：本批 0 个型号带参数（空目录 / 全是拦截页 / \
             全是空壳），不能据此把缺席判成「官网没有」"
                .to_string(),
        ));
    }
    BatchCompleteness {
        complete: true,
        source: "override",
        reason: Some(format!(
            "人工覆盖接受本批全量：{}（正常判定本来不认：{}）",
            why.trim(),
            normal.reason.as_deref().unwrap_or("未给出理由")
        )),
    }
}

/// 正常判定：manifest 声明 → `--complete --expect` 对账 → 证据闸门。**不含人工覆盖。**
fn evaluate_dump_batch_normal(
    decl: &BatchDecl,
    dir: &std::path::Path,
    flag_complete: bool,
    expect: Option<usize>,
    evidence: &BatchEvidence,
) -> BatchCompleteness {
    let none = |reason: Option<String>| BatchCompleteness { complete: false, source: "none", reason };

    // 机器对这批的事实陈述（没抓全 / 有失败型号 / 清单与产物不是同一批）：normal 先挡；
    // 外层的 override 分支在放行前也会调一次同样的函数，保证「人的覆盖」越不过机器事实。
    if let Some(why) = machine_refusal(dir, decl, evidence) {
        return none(Some(why));
    }

    if decl.complete == Some(true) {
        // 数量闸门量的是「解析出几个型号」，不是「目录里有几个 .json」——后者把拦截页也当成功
        // （review 376 P3-1：3 个毒 json 就能让整队判死，报告里 dump_models=0 没人看）。
        if let Some(why) = evidence_gap(evidence) {
            return none(Some(why));
        }
        // `models: N` 的对账已挪进 `machine_refusal`：它和 `failed` 一样是**机器写下的**「这批应有 N 个」，
        // 不是人的声明，覆盖不许越过（review 382 P3-382-1）。
        return BatchCompleteness { complete: true, source: "manifest", reason: None };
    }

    if flag_complete {
        let Some(n) = expect else {
            return none(Some("--complete 必须同时给 --expect N（实际 .json 条数）".to_string()));
        };
        if n == 0 {
            return none(Some(
                "--expect 0：这批一个型号都没抓到，不能声明全量".to_string(),
            ));
        }
        if let Some(why) = evidence_gap(evidence) {
            return none(Some(format!("--complete 声明的这批不满足：{why}")));
        }
        let actual = evidence.files;
        if actual != n {
            return none(Some(format!(
                "--expect {n} 与实际 .json 条数 {actual} 对不上"
            )));
        }
        return BatchCompleteness { complete: true, source: "flag", reason: None };
    }

    none(None)
}

/// manifest 里**机器写下的**三段话。一次解析、传下去用，避免「同一份事实读两遍」
/// （两次读之间文件被改，判定会前后不一致）。
#[derive(Debug, Clone, Default)]
struct BatchDecl {
    /// `complete` 键：`Some(true)` / `Some(false)` / `None`（没写或不是布尔）。
    complete: Option<bool>,
    /// `failed` 清单（只在 `complete:true` 时才被要求存在且形状合法）。
    failed: Vec<String>,
    /// `failed` 的形状问题（缺键 / 不是数组 / 数组里混非字符串）；形状不对就不去看清单内容。
    failed_shape: Option<String>,
    /// `complete` 的形状问题（写了但不是布尔，比如 `"false"`）。**类型错 ≠ 没表态**：
    /// 读不懂就拒，否则机器说的「没抓全」会被当成「没说话」（review 383 P3-383-1）。
    complete_shape: Option<String>,
    /// `models` 的形状问题（写了但不是非负整数，比如 `"337"` / `337.5`）。同上：
    /// 读不懂就拒，否则「应有 337 个」换个引号就失效。
    models_shape: Option<String>,
    /// **整份** manifest 的形状问题（读不出 / 不是合法 JSON / 顶层不是对象）。
    /// 键级读不懂要拒，文件级读不懂同样要拒——半截文件不是「没写」（review 384 P3-384-1）。
    manifest_shape: Option<String>,
    /// `models: N`：抓取方自称「这批应有 N 个型号」。
    models: Option<u64>,
}

/// 读一次 manifest，解析成 [`BatchDecl`]。**只解析一次**：同一份事实读两遍，两次之间文件被改，
/// 就会出现「这一句当真、那一句当假」（review 382 建议）。
/// JSON 值的类型名（诊断话术用：`[]` 说成「数组」比打印全文更好读）。
fn json_kind(v: &serde_json::Value) -> &'static str {
    match v {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "布尔",
        serde_json::Value::Number(_) => "数字",
        serde_json::Value::String(_) => "字符串",
        serde_json::Value::Array(_) => "数组",
        serde_json::Value::Object(_) => "对象",
    }
}

fn read_manifest(dir: &std::path::Path) -> BatchDecl {
    // 「读不懂 ≠ 没写」不只管键，也管整份文件（review 384 P3-384-1）：
    //   · 文件不存在 = 机器真的没写 → 沉默（`BatchDecl::default()`）
    //   · 文件在、但读不出 / 不是合法 JSON / 顶层不是对象 = 机器**写了但写坏了**
    //     → `manifest_shape`，按机器事实拒。半截 JSON 在「抓取脚本写到一半被杀」时并不罕见。
    let text = match std::fs::read_to_string(dir.join("manifest.json")) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return BatchDecl::default(),
        Err(e) => {
            return BatchDecl {
                manifest_shape: Some(format!(
                    "manifest.json 读不出来（{e}）——文件在、内容拿不到，不能当机器没表态"
                )),
                ..Default::default()
            }
        }
    };
    let v: serde_json::Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => {
            return BatchDecl {
                manifest_shape: Some(format!(
                    "manifest.json 不是合法 JSON（{e}）——半截/写坏的文件也是机器写的，不能当没表态"
                )),
                ..Default::default()
            }
        }
    };
    let Some(obj) = v.as_object() else {
        return BatchDecl {
            manifest_shape: Some(format!(
                "manifest.json 顶层应为对象，实际是 {}",
                json_kind(&v)
            )),
            ..Default::default()
        };
    };
    // 形状判定：键存在且不是 `null` 时，类型不对就是**机器写坏了**，不是「没表态」。
    // `null` 按没写处理（JSON 里 null 就是「无值」，与缺键同义）。
    let mut complete = None;
    let mut complete_shape = None;
    if let Some(c) = obj.get("complete").filter(|c| !c.is_null()) {
        match c.as_bool() {
            Some(b) => complete = Some(b),
            None => {
                complete_shape = Some(format!(
                    "manifest 的 complete 不是布尔（实际是 {c}）——机器写的字段读不懂就拒，不能当没表态"
                ))
            }
        }
    }
    let mut models = None;
    let mut models_shape = None;
    if let Some(m) = obj.get("models").filter(|m| !m.is_null()) {
        match m.as_u64() {
            Some(n) => models = Some(n),
            None => {
                models_shape = Some(format!(
                    "manifest 的 models 不是非负整数（实际是 {m}）——机器写的字段读不懂就拒，不能当没表态"
                ))
            }
        }
    }

    // `failed` 的解析与形状判定**提到 `complete` 判断之外**（review 384 P3-384-1 / S1-S2）：
    // 一份「这次 Z9 失败了」的清单，不带 `complete` 也还是**机器事实**——按 383 的口径，
    // 机器事实与是否声明全量无关。两条要求分开写：
    //   ① 键在（且非 null）→ 必须是非空字符串数组，否则是形状错；
    //   ② 声明 `complete:true` → 键**必须存在**（`failed: []` 表示本批无失败）。
    let mut failed: Vec<String> = Vec::new();
    let mut failed_shape: Option<String> = None;
    match obj.get("failed") {
        Some(f) if f.is_null() => {
            if complete == Some(true) {
                failed_shape = Some(
                    "manifest 写了 complete:true 却没给 failed 清单（null 视同没写）——声明全量必须带 \
                     `failed: []`（本批无失败型号）；拿不到失败统计就用 --complete --expect N"
                        .to_string(),
                );
            }
        }
        None => {
            if complete == Some(true) {
                failed_shape = Some(
                    "manifest 写了 complete:true 却没给 failed 清单——声明全量必须带 \
                     `failed: []`（本批无失败型号）；拿不到失败统计就用 --complete --expect N"
                        .to_string(),
                );
            }
        }
        Some(f) => {
            match f.as_array() {
                None => {
                    failed_shape = Some(format!(
                        "manifest 的 failed 不是数组（应是型号字符串数组，实际是 {f}）"
                    ));
                }
                Some(a) => {
                    for it in a {
                        match it.as_str() {
                            Some(m) => failed.push(m.to_string()),
                            None => {
                                failed_shape = Some(format!(
                                    "manifest 的 failed 数组里混了非字符串项（{it}），无法核对失败型号"
                                ));
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    BatchDecl {
        complete,
        failed,
        failed_shape,
        models,
        complete_shape,
        models_shape,
        manifest_shape: None,
    }
}

/// manifest 里「机器说这批没抓全」的那几档：写 `complete:false`、失败清单非空、失败清单形状不对、
/// `models: N` 与本次识别出的型号数对不上。
/// 单独抽出来是因为**两处都要问同一个问题**——正常判定要挡，人工覆盖放行前也要挡
/// （review 380 定的边界：覆盖只越「人的声明」，不越「机器的事实」）。
fn machine_refusal(
    dir: &std::path::Path,
    decl: &BatchDecl,
    evidence: &BatchEvidence,
) -> Option<String> {
    // 形状错排在最前：类型写坏时后面几条都读不出可信结论，先拒并点明「改抓取方输出」。
    // 多条形状问题**一次报完**（review 384 nit）：都只是字符串拼接，不涉及判定逻辑，
    // 值班的人少一次「改完一个再撞下一个」的往返。
    let mut shapes: Vec<String> = Vec::new();
    for why in [
        &decl.manifest_shape,
        &decl.complete_shape,
        &decl.models_shape,
        &decl.failed_shape,
    ]
    .into_iter()
    .flatten()
    {
        shapes.push(why.clone());
    }
    if !shapes.is_empty() {
        return Some(format!(
            "{}；改好（或删掉）dump/manifest.json 的对应字段后重跑",
            shapes.join("；")
        ));
    }
    if decl.complete == Some(false) {
        return Some(
            "磁盘 manifest 明确写了 complete:false，人工 --complete 不予采纳".to_string(),
        );
    }
    if let Some(why) = &decl.failed_shape {
        return Some(why.clone());
    }
    if !decl.failed.is_empty() {
        let shown: Vec<String> = decl.failed.iter().take(5).cloned().collect();
        // 清单点名的型号若本批其实抓到了，多半是别的批的清单粘过来了——不改判定，但要说一句。
        let present: Vec<String> = decl
            .failed
            .iter()
            .filter(|m| dir.join(format!("{m}.json")).is_file())
            .take(3)
            .cloned()
            .collect();
        let hint = if present.is_empty() {
            String::new()
        } else {
            format!("（注意：{} 的 json 就在本目录里，这份失败清单可能来自别的批次）", present.join("、"))
        };
        return Some(format!(
            "manifest 的失败清单非空（{}{}），不能声称为全量{hint}",
            shown.join(", "),
            if decl.failed.len() > shown.len() { " 等" } else { "" }
        ));
    }

    // `models: N` 是机器写下的「这批应有 N 个」，不是人的声明：对不上说明清单和产物不是同一批
    // （上一批残留 / 这批没抓全），两种可能都指向「这批可能没抓全」，只能重试，不能判「官网没有」。
    if let Some(n) = decl.models {
        let actual = evidence.understood as u64;
        if n != actual {
            return Some(format!(
                "manifest 自称 models={n}，实际识别出 {actual} 个型号，对不上（清单与产物可能不是同一批）；\
                 改好（或删掉）dump/manifest.json 的 models 字段后重跑"
            ));
        }
    }

    None
}

/// 证据不够时的说明；够则 `None`。缺口分两种，话术要分开，否则排查方向会错。
fn evidence_gap(ev: &BatchEvidence) -> Option<String> {
    if ev.files == 0 {
        return Some("本批 0 个型号 json——不能据此把缺席判成「官网没有」".to_string());
    }
    if ev.understood == 0 {
        return Some(
            "本批一个文件都没被识别成型号响应（可能全是拦截页/坏结构）——不能据此把缺席判成「官网没有」"
                .to_string(),
        );
    }
    if ev.understood < ev.files {
        // 点名比只说「几个」有用：运维要么整目录重抓、要么知道该查哪一个。
        let shown: Vec<String> = ev.unrecognized.iter().take(5).cloned().collect();
        let hint = if shown.is_empty() {
            String::new()
        } else {
            format!(
                "（{}）{}",
                shown.join("、"),
                if ev.unrecognized.len() > shown.len() { " 等" } else { "" }
            )
        };
        return Some(format!(
            "本批 {} 个 json 里有 {} 个没被识别成型号响应{hint}（可能抓到拦截页/坏结构），不是一次干净的全量",
            ev.files,
            ev.files - ev.understood
        ));
    }
    if ev.models == 0 {
        // 接口 200、字段名没变、数组恒空：文件数、识别数全对得上，只有「一个型号都没参数」。
        return Some(
            "本批每个 json 都长得像型号响应，但没有一个型号带参数（空数组、纯 {}、或字段改名这类漂移）——不能据此把缺席判成「官网没有」"
                .to_string(),
        );
    }
    if ev.models < ev.understood {
        // 「1 真 + 3 空壳」：有一个型号正常返回，其余全是空数组，`models >= 1` 会整批放行，
        // 空壳型号照样判「官网没有」（review 380 P3-379-1 / 反例 O2）。
        let shown: Vec<String> = ev.shells.iter().take(5).cloned().collect();
        let hint = if shown.is_empty() {
            String::new()
        } else {
            format!(
                "（{}）{}",
                shown.join("、"),
                if ev.shells.len() > shown.len() { " 等" } else { "" }
            )
        };
        return Some(format!(
            "本批 {} 个型号响应里有 {} 个没带参数（没有一条解析器认得的参数行）{hint}——空壳型号不许混进全量批，\
             否则它们会被判成「官网没有」；整批重抓，或确认这批就是抓不全时用 --accept-batch 写明原因",
            ev.understood,
            ev.understood - ev.models
        ));
    }
    None
}

/// 目录顶层参与补参的 `.json` 条数：**不含 `manifest.json`**（它是声明不是型号）。
/// 目录读不动按 0 算——宁可拒，不可误认。
fn count_model_json(dir: &std::path::Path) -> usize {
    std::fs::read_dir(dir)
        .map(|it| {
            it.filter_map(|e| e.ok())
                .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
                .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
                .filter(|e| e.file_name() != "manifest.json")
                .count()
        })
        .unwrap_or(0)
}

/// 组合依赖图导入结果。/// 组合依赖图导入结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompositionReport {
    /// 新插入的边。
    pub inserted: usize,
    /// 已存在且内容变了 → 覆盖更新（同一 `edge_id`）。
    pub updated: usize,
    /// 已存在且四类语义完全一致 → 不动库。
    pub unchanged: usize,
    /// 空组且必配的边数。**只给人看**，不是门禁项：空组默认成 1，语义是
    /// 「每个孩子各自必配」，而不是「任选其一」。若源数据本意是 any-of 却漏填组名，
    /// 这行数就是提醒作者回去看一眼的唯一信号（N-94-3，T12 第 94 轮 §五）。
    pub empty_group_required: usize,
}

/// 组合边 CSV 的列名（按名字定位，绝不按列序号，R-05）。
pub const COMPOSITION_COLUMNS: [&str; 11] = [
    "parent_sku",
    "child_sku",
    "relation",
    "part_kind",
    "req_group",
    "qty_min",
    "qty_max",
    "required",
    "evidence_ref",
    "evidence_grade",
    "note",
];

const COMPOSITION_RELATIONS: [&str; 7] = [
    "requires",
    "engine_for",
    "power_for",
    "fits_chassis",
    "optical_module_for",
    "license_for",
    "optional",
];

/// `edge_id` 的分隔符：单元分隔符（U+001F），型号 / 组名里不会出现。
const EDGE_SEP: char = '\u{1f}';

const COMPOSITION_PART_KINDS: [&str; 6] = ["psu", "board", "engine", "module", "license", "other"];

/// 组合依赖图导入（M1 #9，D-021 / D-022 / D-112）。
///
/// 数据来自用户准备的边表（业务数据，不入库、R-18），本模块只负责**严格校验 + 幂等落库**：
/// - 列按**名字**定位（R-05），缺列 / 多列直接报错，不做「差不多就行」的容错；
/// - `relation` / `part_kind` / `evidence_grade` 必须落在契约枚举内；
/// - `qty_min` 空 → 1；`qty_max` 空 → NULL，非空必须 `>= qty_min`；
/// - `required` 空 → 1；接受 `1/0/true/false`，其它值报错（**不默认成 1 蒙过去**）；
/// - `E1s` 是历史数据的写法，落库前归一成对外唯一写法 `E1-s`（读取侧别名也在此收口）。
///
/// 幂等：`edge_id = parent|child|relation|req_group`，重复导入同一份文件只会命中
/// `UNIQUE`/主键走更新分支，不会长出重复边。
pub fn import_composition_edges(
    conn: &rusqlite::Connection,
    csv: &str,
) -> Result<CompositionReport, String> {
    let mut records = line_records(csv);
    let header = match records.next() {
        Some(h) => h,
        None => return Err("组合边 CSV 为空".to_string()),
    };
    let header: Vec<String> = header
        .iter()
        .map(|h| h.trim().trim_start_matches('\u{feff}').to_string())
        .collect();
    let mut idx: Vec<usize> = Vec::new();
    for want in COMPOSITION_COLUMNS {
        match header.iter().position(|h| h == want) {
            Some(i) => idx.push(i),
            None => return Err(format!("组合边 CSV 缺列 `{want}`（按列名定位，缺列即拒）")),
        }
    }
    for h in &header {
        if !COMPOSITION_COLUMNS.contains(&h.as_str()) {
            return Err(format!("组合边 CSV 出现未知列 `{h}`（多列即拒，防列错位）"));
        }
    }

    // 组合边引用型号主数据：`composition_edge` 的 parent/child 都带外键指回 `sku`。
    // 型号没入库时 SQLite 只抛一句「FOREIGN KEY constraint failed」，看不出是「导的顺序错了」
    // 还是「型号名拼错」——真表 112 行在空库上第一条就撞这个。先查一遍，说清缺哪几个。
    let recs: Vec<Vec<String>> = records.collect();
    {
        let mut missing: Vec<(String, usize)> = Vec::new();
        let mut seen_sku: std::collections::HashSet<String> = std::collections::HashSet::new();
        for (n, rec) in recs.iter().enumerate() {
            if rec.len() != header.len() {
                continue; // 列数不符由主循环带行号报
            }
            for k in [0usize, 1usize] {
                let sku = rec[idx[k]].trim().to_string();
                if sku.is_empty() || !seen_sku.insert(sku.clone()) {
                    continue;
                }
                // 只把「查无此行」当缺失。表不存在 / 库损坏 / 类型不符必须原样报出来，
                // 否则用户会看到「型号不在 sku 表里」这种指错方向的诊断（N-162-4）。
                match conn.query_row(
                    "SELECT 1 FROM sku WHERE sku_id = ?1",
                    rusqlite::params![sku],
                    |r| r.get::<_, i64>(0),
                ) {
                    Ok(_) => {}
                    Err(rusqlite::Error::QueryReturnedNoRows) => missing.push((sku, n + 2)),
                    Err(e) => {
                        return Err(format!(
                            "查 `sku` 表失败（{e}）——这是库结构/连接问题，不是型号缺失，别照着「补型号」去改"
                        ))
                    }
                }
            }
        }
        if !missing.is_empty() {
            let head: Vec<String> = missing
                .iter()
                .take(5)
                .map(|(s, _)| format!("{s}"))
                .collect();
            let (first_sku, first_line) = &missing[0];
            return Err(format!(
                "组合边引用了 {} 个不在 `sku` 表里的型号：{}；首个缺失 `{first_sku}` 出现在第 {first_line} 行。\
                 请先导型号主数据再导组合边——外键指回 `sku`，顺序反了只会报一句 FOREIGN KEY，看不出缺什么",
                missing.len(),
                head.join("、")
            ));
        }
    }

    let mut report = CompositionReport::default();
    // 同一份文件里同一条边出现两次：内容一样是重复行、内容不同是「一条边两个说法」。
    // 两种都不能静默合并——后者会让「后一行覆盖前一行」变成没人知道的事实。
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    for (n, rec) in recs.iter().enumerate() {
        let line = n + 2; // 表头算第 1 行
        if rec.len() == 1 && rec[0].trim().is_empty() {
            continue; // 空行
        }
        if rec.len() != header.len() {
            return Err(format!(
                "第 {line} 行 {} 个单元格，表头 {} 列",
                rec.len(),
                header.len()
            ));
        }
        let cell = |k: usize| rec[idx[k]].trim().to_string();

        let parent = cell(0);
        let child = cell(1);
        let relation = cell(2);
        let part_kind = cell(3);
        let req_group = cell(4);
        let qty_min_raw = cell(5);
        let qty_max_raw = cell(6);
        let required_raw = cell(7);
        let evidence_ref = cell(8);
        let grade_raw = cell(9);
        let note = cell(10);

        for (name, v) in [("parent_sku", &parent), ("child_sku", &child)] {
            if v.is_empty() {
                return Err(format!("第 {line} 行 `{name}` 为空"));
            }
        }
        if !COMPOSITION_RELATIONS.contains(&relation.as_str()) {
            return Err(format!(
                "第 {line} 行 relation `{relation}` 不在七关系枚举内"
            ));
        }
        if !COMPOSITION_PART_KINDS.contains(&part_kind.as_str()) {
            return Err(format!(
                "第 {line} 行 part_kind `{part_kind}` 不在六种类枚举内"
            ));
        }
        let qty_min: i64 = if qty_min_raw.is_empty() {
            1
        } else {
            qty_min_raw
                .parse::<i64>()
                .map_err(|_| format!("第 {line} 行 qty_min `{qty_min_raw}` 不是整数"))?
        };
        if qty_min < 0 {
            return Err(format!("第 {line} 行 qty_min 为负（{qty_min}）"));
        }
        let qty_max: Option<i64> = if qty_max_raw.is_empty() {
            None
        } else {
            Some(
                qty_max_raw
                    .parse::<i64>()
                    .map_err(|_| format!("第 {line} 行 qty_max `{qty_max_raw}` 不是整数"))?,
            )
        };
        if let Some(max) = qty_max {
            if max < qty_min {
                return Err(format!("第 {line} 行 qty_max {max} < qty_min {qty_min}"));
            }
        }
        let required: i64 = match required_raw.as_str() {
            "" | "1" | "true" | "TRUE" | "True" => 1,
            "0" | "false" | "FALSE" | "False" => 0,
            other => {
                return Err(format!(
                    "第 {line} 行 required `{other}` 无法判定（只接受 1/0/true/false 或空=默认必配）"
                ))
            }
        };
        if evidence_ref.is_empty() {
            return Err(format!("第 {line} 行 evidence_ref 为空（无出处的边不得入库）"));
        }
        let grade = match grade_raw.as_str() {
            "E0" => "E0",
            "E1" => "E1",
            "E1-s" | "E1s" => "E1-s", // 历史写法归一
            "E2" => "E2",
            "E3" => "E3",
            other => return Err(format!("第 {line} 行 evidence_grade `{other}` 不在等级枚举内")),
        };
        let req_group_sql = if req_group.is_empty() {
            None
        } else {
            Some(req_group.clone())
        };
        // edge_id 带类型前缀 + 单元分隔符：防止「组名恰好叫 `-`」或「型号里带 `|`」
        // 把两条不同的边拼成同一个 id（N-94-2，T12 第 94 轮 §五）。
        let edge_id = match &req_group_sql {
            Some(g) => format!("G:{parent}{EDGE_SEP}{child}{EDGE_SEP}{relation}{EDGE_SEP}{g}"),
            None => format!("N:{parent}{EDGE_SEP}{child}{EDGE_SEP}{relation}"),
        };
        if req_group_sql.is_none() && required == 1 {
            report.empty_group_required += 1;
        }

        if let Some(prev_line) = seen.insert(edge_id.clone(), line) {
            return Err(format!(
                "第 {line} 行与第 {prev_line} 行是同一条边（{parent} → {child} / {relation} / 组 {}），同一份文件内不得重复",
                req_group_sql.as_deref().unwrap_or("-")
            ));
        }

        let existing: Option<(String, String, i64, Option<i64>, i64, String, Option<String>)> = tx
            .query_row(
                "SELECT part_kind, evidence_ref, qty_min, qty_max, required, evidence_grade, note
                   FROM composition_edge WHERE edge_id = ?1",
                rusqlite::params![edge_id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                },
            )
            .ok();

        if let Some((old_kind, old_ref, old_min, old_max, old_req, old_grade, old_note)) = existing
        {
            let same = old_kind == part_kind
                && old_ref == evidence_ref
                && old_min == qty_min
                && old_max == qty_max
                && old_req == required
                && old_grade == grade
                && old_note.as_deref() == (!note.is_empty()).then_some(note.as_str());
            if same {
                report.unchanged += 1;
                continue;
            }
            tx.execute(
                "UPDATE composition_edge
                    SET part_kind = ?2, qty_min = ?3, qty_max = ?4, required = ?5,
                        evidence_ref = ?6, evidence_grade = ?7, note = ?8
                  WHERE edge_id = ?1",
                rusqlite::params![
                    edge_id,
                    part_kind,
                    qty_min,
                    qty_max,
                    required,
                    evidence_ref,
                    grade,
                    if note.is_empty() { None } else { Some(note.clone()) },
                ],
            )
            .map_err(|e| format!("第 {line} 行更新失败：{e}"))?;
            report.updated += 1;
            continue;
        }

        tx.execute(
            "INSERT INTO composition_edge
                (edge_id, parent_sku, child_sku, relation, part_kind, req_group,
                 qty_min, qty_max, required, evidence_ref, evidence_grade, note)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            rusqlite::params![
                edge_id,
                parent,
                child,
                relation,
                part_kind,
                req_group_sql,
                qty_min,
                qty_max,
                required,
                evidence_ref,
                grade,
                if note.is_empty() { None } else { Some(note.clone()) },
            ],
        )
        .map_err(|e| format!("第 {line} 行写入失败（{parent} → {child}）：{e}"))?;
        report.inserted += 1;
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
            .query_row("SELECT count(*) FROM sku_param", [], |r| r.get(0)) // param-reads: raw 统计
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
                "SELECT count(*) FROM sku_param WHERE slot_id IS NULL", // param-reads: raw 统计
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1, "无锚点行重复导入必须覆盖，不得翻倍");
    }

    /// 7 列布局：缺少 channel_price，其余 7 列按语义名映射。
    /// 建一个含若干 SKU 的内存库（型号全用中性占位 ID，R-03）。
    fn db_with_skus(ids: &[&str]) -> ictwb_db::Db {
        let db = ictwb_db::Db::open_in_memory(&test_registry()).unwrap();
        {
            let conn = db.connection();
            conn.execute(
                "INSERT INTO quote_file (quote_file_id, brand, file_sha256, column_map_json)
                 VALUES ('qf-neutral', 'neutral', 'sha-neutral', '{}')",
                [],
            )
            .unwrap();
            for id in ids {
                conn.execute(
                    "INSERT INTO sku (sku_id, brand, role, price, cost, quote_file_id)
                     VALUES (?1, 'neutral', 'finished', 1.0, 0.5, 'qf-neutral')",
                    rusqlite::params![id],
                )
                .unwrap();
            }
        }
        db
    }

    const COMPOSITION_HEADER: &str = "parent_sku,child_sku,relation,part_kind,req_group,qty_min,qty_max,required,evidence_ref,evidence_grade,note\n";

    fn count_edges(db: &ictwb_db::Db) -> i64 {
        db.connection()
            .query_row("SELECT count(*) FROM composition_edge", [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn composition_import_writes_edges_and_counts() {
        let db = db_with_skus(&["PM-0001", "PM-0002", "PM-0003"]);
        let csv = format!(
            "{COMPOSITION_HEADER}\
             PM-0001,PM-0002,requires,psu,g1,1,,1,手册第 3 页,E1,单电源\n\
             PM-0001,PM-0003,fits_chassis,board,,1,3,0,官网规格页,E1s,\n"
        );
        let rep = import_composition_edges(db.connection(), &csv).unwrap();
        assert_eq!(rep.inserted, 2);
        assert_eq!(rep.updated, 0);
        assert_eq!(count_edges(&db), 2);

        // 历史写法 `E1s` 落库必须归一成对外唯一写法 `E1-s`（D-105）
        let grade: String = db
            .connection()
            .query_row(
                "SELECT evidence_grade FROM composition_edge WHERE child_sku = 'PM-0003'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(grade, "E1-s");
    }

    #[test]
    fn composition_import_names_the_missing_skus() {
        // 空库直接导边：必须说清缺哪几个型号、且提示顺序，而不是一句 FOREIGN KEY。
        let db = db_with_skus(&[]);
        let csv = format!(
            "{COMPOSITION_HEADER}\
             PM-0009,PM-0001,requires,psu,g1,1,,1,手册第 3 页,E1,\n"
        );
        let err = import_composition_edges(db.connection(), &csv).unwrap_err();
        assert!(err.contains("2 个不在 `sku` 表"), "{err}");
        assert!(err.contains("PM-0009") && err.contains("PM-0001"), "{err}");
        assert!(err.contains("先导型号主数据"), "{err}");
        assert_eq!(count_edges(&db), 0, "报错时一条都不许写");
    }

    #[test]
    fn composition_import_does_not_missay_a_broken_db_as_missing_skus() {
        // N-162-4：`sku` 表本身不在时，不能报「型号不在 sku 表」——那会把人引去补型号。
        let db = db_with_skus(&["PM-0001", "PM-0002"]);
        db.connection().execute("DROP TABLE sku", []).unwrap();
        let csv = format!("{COMPOSITION_HEADER}PM-0001,PM-0002,requires,psu,,1,,1,手册,E1,\n");
        let err = import_composition_edges(db.connection(), &csv).unwrap_err();
        assert!(err.contains("查 `sku` 表失败"), "{err}");
        assert!(!err.contains("不在 `sku` 表里的型号"), "不得误诊成缺型号：{err}");
    }

    #[test]
    fn composition_import_is_idempotent() {
        let db = db_with_skus(&["PM-0001", "PM-0002"]);
        let csv = format!(
            "{COMPOSITION_HEADER}PM-0001,PM-0002,requires,psu,g1,1,,1,手册第 3 页,E1,单电源\n"
        );
        let first = import_composition_edges(db.connection(), &csv).unwrap();
        assert_eq!(first.inserted, 1);
        let second = import_composition_edges(db.connection(), &csv).unwrap();
        assert_eq!(
            second,
            CompositionReport {
                inserted: 0,
                updated: 0,
                unchanged: 1,
                empty_group_required: 0,
            }
        );
        assert_eq!(count_edges(&db), 1, "重复导入不得长出重复边");
    }

    #[test]
    fn composition_import_updates_when_content_changes() {
        let db = db_with_skus(&["PM-0001", "PM-0002"]);
        let v1 = format!(
            "{COMPOSITION_HEADER}PM-0001,PM-0002,requires,psu,g1,1,,1,手册第 3 页,E1,单电源\n"
        );
        import_composition_edges(db.connection(), &v1).unwrap();
        let v2 = format!(
            "{COMPOSITION_HEADER}PM-0001,PM-0002,requires,psu,g1,2,,1,手册第 4 页,E1,双电源\n"
        );
        let rep = import_composition_edges(db.connection(), &v2).unwrap();
        assert_eq!(rep.updated, 1);
        assert_eq!(count_edges(&db), 1, "同一条边只更新不新增");
        let qty: i64 = db
            .connection()
            .query_row("SELECT qty_min FROM composition_edge", [], |r| r.get(0))
            .unwrap();
        assert_eq!(qty, 2);
    }

    #[test]
    fn composition_columns_are_located_by_name_not_position() {
        let db = db_with_skus(&["PM-0001", "PM-0002"]);
        // 打乱列顺序（R-05：按名字定位，绝不按列序号）
        let csv = "note,parent_sku,child_sku,relation,part_kind,req_group,qty_min,qty_max,required,evidence_ref,evidence_grade\n\
                   备注,PM-0001,PM-0002,optional,other,,1,,,,E2\n";
        // evidence_ref 为空 → 拒（无出处的边不得入库），先验证「按名字取到了 evidence_ref 列」：
        // 若按序号取，这里会被当成 note 非空而放过去。
        assert!(import_composition_edges(db.connection(), csv).is_err());
        let csv_ok = "note,parent_sku,child_sku,relation,part_kind,req_group,qty_min,qty_max,required,evidence_ref,evidence_grade\n\
                      备注,PM-0001,PM-0002,optional,other,,1,,,官网规格页,E2\n";
        let rep = import_composition_edges(db.connection(), csv_ok).unwrap();
        assert_eq!(rep.inserted, 1);
        let note: Option<String> = db
            .connection()
            .query_row("SELECT note FROM composition_edge", [], |r| r.get(0))
            .unwrap();
        assert_eq!(note.as_deref(), Some("备注"), "note 列不能取错");
    }

    #[test]
    fn composition_quoted_evidence_ref_keeps_commas() {
        let db = db_with_skus(&["PM-0001", "PM-0002"]);
        let csv = format!(
            "{COMPOSITION_HEADER}PM-0001,PM-0002,requires,psu,,1,,\"1\",\"手册第 3 页，表 1；第 4 页\",E1,\n"
        );
        let rep = import_composition_edges(db.connection(), &csv).unwrap();
        assert_eq!(rep.inserted, 1);
        let ev: String = db
            .connection()
            .query_row("SELECT evidence_ref FROM composition_edge", [], |r| r.get(0))
            .unwrap();
        assert!(ev.contains('；') && ev.contains("表 1"), "带引号的证据串不能被逗号切断");
    }

    #[test]
    fn composition_rejects_bad_enum_and_bad_qty() {
        let db = db_with_skus(&["PM-0001", "PM-0002"]);
        let bad_relation = format!(
            "{COMPOSITION_HEADER}PM-0001,PM-0002,talks_to,psu,,1,,1,手册,E1,\n"
        );
        let err = import_composition_edges(db.connection(), &bad_relation).unwrap_err();
        assert!(err.contains("relation"), "错误须点名 relation：{err}");

        let bad_kind = format!("{COMPOSITION_HEADER}PM-0001,PM-0002,requires,gizmo,,1,,1,手册,E1,\n");
        assert!(import_composition_edges(db.connection(), &bad_kind)
            .unwrap_err()
            .contains("part_kind"));

        let bad_qty = format!("{COMPOSITION_HEADER}PM-0001,PM-0002,requires,psu,,3,2,1,手册,E1,\n");
        assert!(import_composition_edges(db.connection(), &bad_qty)
            .unwrap_err()
            .contains("qty_max"));

        let bad_required = format!(
            "{COMPOSITION_HEADER}PM-0001,PM-0002,requires,psu,,1,,yes,手册,E1,\n"
        );
        assert!(import_composition_edges(db.connection(), &bad_required)
            .unwrap_err()
            .contains("required"));
        assert_eq!(count_edges(&db), 0, "任一行失败必须整批不落库");
    }

    #[test]
    fn composition_required_variants_normalized() {
        let db = db_with_skus(&["PM-0001", "PM-0002", "PM-0003", "PM-0004"]);
        let csv = format!(
            "{COMPOSITION_HEADER}\
             PM-0001,PM-0002,requires,psu,,1,,,手册,E1,\n\
             PM-0001,PM-0003,requires,psu,,1,,true,手册,E1,\n\
             PM-0001,PM-0004,optional,other,,1,,false,手册,E1,\n"
        );
        import_composition_edges(db.connection(), &csv).unwrap();
        let rows: Vec<(String, i64)> = db
            .connection()
            .prepare("SELECT child_sku, required FROM composition_edge ORDER BY child_sku")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(
            rows,
            vec![
                ("PM-0002".to_string(), 1), // 空 → 默认必配
                ("PM-0003".to_string(), 1), // true → 1
                ("PM-0004".to_string(), 0), // false → 0
            ]
        );
    }

    #[test]
    fn composition_unknown_child_sku_is_rejected() {
        // 外键在 `Db::open` 里显式打开；库里没有的子件不得被边引用进来。
        let db = db_with_skus(&["PM-0001"]);
        let csv = format!("{COMPOSITION_HEADER}PM-0001,PM-9999,requires,psu,,1,,1,手册,E1,\n");
        let err = import_composition_edges(db.connection(), &csv).unwrap_err();
        assert!(err.contains("第 2 行"), "错误须定位到行：{err}");
        assert_eq!(count_edges(&db), 0);
    }

    #[test]
    fn composition_duplicate_edge_in_one_file_is_rejected() {
        let db = db_with_skus(&["PM-0001", "PM-0002"]);
        let csv = format!(
            "{COMPOSITION_HEADER}\
             PM-0001,PM-0002,requires,psu,,1,,1,手册第 3 页,E1,\n\
             PM-0001,PM-0002,requires,psu,,2,,1,手册第 4 页,E1,\n"
        );
        let err = import_composition_edges(db.connection(), &csv).unwrap_err();
        assert!(err.contains("第 3 行与第 2 行"), "须点名两行：{err}");
        assert_eq!(count_edges(&db), 0, "整批不落库");
    }

    #[test]
    fn composition_header_must_match_exactly() {
        let db = db_with_skus(&["PM-0001", "PM-0002"]);
        let missing = "parent_sku,child_sku,relation\nPM-0001,PM-0002,requires\n";
        assert!(import_composition_edges(db.connection(), missing)
            .unwrap_err()
            .contains("缺列"));
        let extra = "parent_sku,child_sku,relation,part_kind,req_group,qty_min,qty_max,required,evidence_ref,evidence_grade,note,extra_col\n";
        assert!(import_composition_edges(db.connection(), extra)
            .unwrap_err()
            .contains("未知列"));
    }

    /// 真表导入（`#[ignore]`，只在本地有库和边表时手跑）：
    /// `ICTWB_DB_PATH=.local/ictwb.db ICTWB_EDGES_CSV=.local/composition-edges.csv cargo test -p ictwb-ingest -- --ignored composition_real`
    #[test]
    #[ignore]
    fn composition_real_edge_table_imports() {
        let (Ok(db_path), Ok(csv_path)) = (
            std::env::var("ICTWB_DB_PATH"),
            std::env::var("ICTWB_EDGES_CSV"),
        ) else {
            eprintln!("跳过：未提供 ICTWB_DB_PATH / ICTWB_EDGES_CSV");
            return;
        };
        let registry = ictwb_schema::SlotRegistry::new().with("poe_budget_w", 2);
        let db = ictwb_db::Db::open(&db_path, &registry).unwrap();
        let csv = std::fs::read_to_string(&csv_path).unwrap();
        let rep = import_composition_edges(db.connection(), &csv).unwrap();
        let total: i64 = db
            .connection()
            .query_row("SELECT count(*) FROM composition_edge", [], |r| r.get(0))
            .unwrap();
        eprintln!(
            "组合边导入：inserted={} updated={} unchanged={} 空组且必配={} 库内总边数={total}",
            rep.inserted, rep.updated, rep.unchanged, rep.empty_group_required
        );
        assert!(total > 0);
    }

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

        let again = import_quote(conn, "qf-2", "brand-neutral", "sha-1", None, "{}", &parsed)
            .expect("同一份报价单重复导入不应报错");
        assert!(again.duplicate_file, "重复文件应标记为已导入过");
        assert_eq!(again.inserted, 0);
        assert_eq!(again.merged_identical, 2);
    }

    #[test]
    fn dump_batch_completeness_needs_declaration_and_reconciliation() {
        let root = std::env::temp_dir().join(format!("ictwb-dump-batch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        // 每个场景一个干净目录：数量下限让「目录里还剩什么」变得敏感，共用目录的用例会互相污染。
        let mk = |name: &str| {
            let d = root.join(name);
            std::fs::create_dir_all(&d).unwrap();
            d
        };
        let write = |d: &std::path::Path, name: &str, body: &str| {
            std::fs::write(d.join(name), body).unwrap()
        };
        // 默认按「目录里每个 .json 都识别成型号、且都有参数」算；拦截页/空参数那类场景直接传证据。
        let ev = |d: &std::path::Path, flag: bool, expect: Option<usize>| {
            let n = count_model_json(d);
            evaluate_dump_batch(
                d,
                flag,
                expect,
                &BatchEvidence { files: n, understood: n, models: n, ..Default::default() },
            )
        };

        // 1) 空目录、没声明：不认
        let d = mk("empty");
        let r = ev(&d, false, None);
        assert!(!r.complete && r.source == "none", "{r:?}");

        // 2) manifest true + 空失败清单 + 有型号：认，来源 manifest
        let d = mk("manifest-ok");
        write(&d, "M1.json", "{}");
        write(&d, "manifest.json", "{\"complete\": true, \"failed\": []}");
        let r = ev(&d, false, None);
        assert!(r.complete && r.source == "manifest", "{r:?}");

        // 3) 失败清单非空：不认，且点名失败型号
        let d = mk("manifest-failed");
        write(&d, "manifest.json", "{\"complete\": true, \"failed\": [\"MODEL-0273\"]}");
        let r = ev(&d, false, None);
        assert!(!r.complete && r.reason.as_deref().unwrap_or("").contains("MODEL-0273"), "{r:?}");

        // 3b) 清单点名的型号本批其实抓到了：仍拒，但 reason 要提示「可能是别的批的清单」
        let d = mk("manifest-contradict");
        write(&d, "MODEL-0273.json", "{}");
        write(&d, "manifest.json", "{\"complete\": true, \"failed\": [\"MODEL-0273\"]}");
        let r = ev(&d, false, None);
        assert!(!r.complete, "{r:?}");
        assert!(r.reason.as_deref().unwrap_or("").contains("别的批次"), "{r:?}");

        // 4) 目录里躺着叫 api-error / blocked 的东西（真实目录就是两个历史样本目录）：
        //    它们与「这批抓全没有」无关，不许再误杀
        let d = mk("hist-markers");
        std::fs::create_dir_all(d.join("api-error")).unwrap();
        std::fs::create_dir_all(d.join("blocked")).unwrap();
        write(&d.join("api-error"), "fake.json", "{}");
        write(&d.join("blocked"), "real.json", "{}");
        write(&d, "M1.json", "{}");
        let r = ev(&d, true, Some(1));
        assert!(r.complete && r.source == "flag", "同名历史样本目录不该否决本批：{r:?}");

        // 5) 文件名的误放面：失败产物改叫 challenge，清单没写 → 数量对上就认（这是「文件名单」的极限，
        //    所以正确做法是抓取方把失败型号写进 manifest.failed，见 3）
        write(&d, "challenge", "<html>");
        let r = ev(&d, true, Some(1));
        assert!(r.complete, "文件名不参与判定：{r:?}");

        // 6) --expect 0（空目录最常见的一格）：拒
        let d = mk("expect-zero");
        let r = ev(&d, true, Some(0));
        assert!(!r.complete && r.reason.as_deref().unwrap_or("").contains("--expect 0"), "{r:?}");

        // 7) manifest 自己不算型号：2 个型号 + manifest，--expect 2 应认
        let d = mk("manifest-not-counted");
        write(&d, "manifest.json", "{}");
        write(&d, "A.json", "{}");
        write(&d, "B.json", "{}");
        let r = ev(&d, true, Some(2));
        assert!(r.complete && r.source == "flag", "manifest.json 不该被算进型号数：{r:?}");

        // 8) 人为数量对不上：不认，但 manifest 说全量时回落 manifest（多说一句不该把好批次打回）
        let r = ev(&d, true, Some(9));
        assert!(!r.complete, "{r:?}");
        write(&d, "manifest.json", "{\"complete\": true, \"failed\": []}");
        let r = ev(&d, true, Some(9));
        assert!(r.complete && r.source == "manifest", "人手数错了应回落 manifest：{r:?}");

        // 9) 磁盘明确 false：人手声明不许推翻
        let d = mk("manifest-false");
        write(&d, "A.json", "{}");
        write(&d, "manifest.json", "{\"complete\": false}");
        let r = ev(&d, true, Some(1));
        assert!(!r.complete && r.source == "none", "{r:?}");

        // 10) 声明全量但没给失败清单（最可能的未来抓取脚本写法）：拒，不许读成「没有失败」
        let d = mk("no-failed-key");
        write(&d, "A.json", "{}");
        write(&d, "manifest.json", "{\"complete\": true}");
        let r = ev(&d, false, None);
        assert!(!r.complete && r.source == "none", "缺 failed 键必须拒：{r:?}");
        assert!(r.reason.as_deref().unwrap_or("").contains("failed"), "{r:?}");

        // 11) failed 形状不对：字符串 / 对象数组 / 混入非字符串，一律拒
        let d = mk("bad-shape");
        write(&d, "A.json", "{}");
        for bad in [
            "{\"complete\": true, \"failed\": \"none\"}",
            "{\"complete\": true, \"failed\": [{\"model\": \"MODEL-0620\"}]}",
            "{\"complete\": true, \"failed\": [\"MODEL-0273\", 3]}",
        ] {
            write(&d, "manifest.json", bad);
            let r = ev(&d, false, None);
            assert!(!r.complete, "failed 形状不认识就必须拒：{bad} -> {r:?}");
        }

        // 12) 形状对 + 空清单 + 有型号：认（别把「缺键」和「空表」混成一回事）
        let d = mk("shape-ok");
        write(&d, "A.json", "{}");
        write(&d, "manifest.json", "{\"complete\": true, \"failed\": []}");
        let r = ev(&d, false, None);
        assert!(r.complete && r.source == "manifest", "{r:?}");

        // 13) manifest 说全量、失败清单为空，但本批 0 个型号：拒（与 --expect 0 同一条原则，
        //     review 375 P3-1：「抓取全挂 + 如实写空清单」正是最危险的那一格）
        let d = mk("manifest-zero");
        write(&d, "manifest.json", "{\"complete\": true, \"failed\": []}");
        let r = ev(&d, false, None);
        assert!(!r.complete && r.source == "none", "{r:?}");
        assert!(r.reason.as_deref().unwrap_or("").contains("0 个型号"), "{r:?}");

        // 13b) 目录里有 3 个「毒 json」（内容是拦截页、文件名是型号名）：文件数够了，
        //      但一个型号都没解析出来 —— 必须拒（review 376 P3-1：按文件数算等于没抓也算抓到）
        let d = mk("poison-json");
        for m in ["MODEL-0273", "MODEL-0283", "MODEL-0288"] {
            write(&d, &format!("{m}.json"), "<html>blocked by waf</html>");
        }
        write(&d, "manifest.json", "{\"complete\": true, \"failed\": []}");
        let all_poison = BatchEvidence { files: 3, understood: 0, models: 0, ..Default::default() };
        let r = evaluate_dump_batch(&d, false, None, &all_poison);
        assert!(!r.complete && r.source == "none", "毒 json 不许当型号：{r:?}");
        assert!(r.reason.as_deref().unwrap_or("").contains("没被识别"), "{r:?}");
        let r = evaluate_dump_batch(&d, true, Some(3), &all_poison);
        assert!(!r.complete, "--complete 也不能按文件数认：{r:?}");

        // 13e) 间歇性拦截：2 个真型号 + 3 个拦截页，文件数 5、识别 2 —— 必须拒（review 377 P2-1）
        let d = mk("partial-poison");
        write(&d, "A.json", "{\"data\":{\"specItems\":[{\"t\":\"PoE\"}]}}");
        write(&d, "B.json", "{\"data\":{\"specItems\":[{\"t\":\"PoE\"}]}}");
        for m in ["C", "D", "E"] {
            write(&d, &format!("{m}.json"), "<html>blocked by waf</html>");
        }
        write(&d, "manifest.json", "{\"complete\": true, \"failed\": []}");
        let partial = BatchEvidence {
            files: 5,
            understood: 2,
            models: 2,
            unrecognized: vec!["C.json".into(), "D.json".into(), "E.json".into()],
            ..Default::default()
        };
        let r = evaluate_dump_batch(&d, false, None, &partial);
        assert!(!r.complete && r.source == "none", "部分拦截不许当全量：{r:?}");
        assert!(r.reason.as_deref().unwrap_or("").contains("3 个没被识别"), "{r:?}");
        let r = evaluate_dump_batch(&d, true, Some(5), &partial);
        assert!(!r.complete, "文件数对上也不行：{r:?}");
        // 加了 models:5 也要拒——它现在对的是「识别成功数」2
        write(&d, "manifest.json", "{\"complete\": true, \"failed\": [], \"models\": 5}");
        let r = evaluate_dump_batch(&d, false, None, &partial);
        assert!(!r.complete, "{r:?}");

        // 13f) 整批空壳（接口 200、specItems 恒空）：识别数对得上，但 models=0 —— 必须拒
        //     （review 378 P3-1：377 那版是拒的，378 把 models 移出闸门后回退）
        let d = mk("empty-specs");
        for m in ["A", "B", "C"] {
            write(&d, &format!("{m}.json"), "{\"data\":{\"specItems\":[]}}");
        }
        write(&d, "manifest.json", "{\"complete\": true, \"failed\": []}");
        let shells = BatchEvidence {
            files: 3,
            understood: 3,
            models: 0,
            ..Default::default()
        };
        let r = evaluate_dump_batch(&d, false, None, &shells);
        assert!(!r.complete && r.source == "none", "整批空壳不许当全量：{r:?}");
        assert!(r.reason.as_deref().unwrap_or("").contains("没有一个型号带参数"), "{r:?}");
        let r = evaluate_dump_batch(&d, true, Some(3), &shells);
        assert!(!r.complete, "--complete 也不能认整批空壳：{r:?}");

        // 13g) 拒绝时要点名没识别的文件（review 378 P3-2）
        let d = mk("mixed-index");
        write(&d, "MODEL-0273.json", "{\"data\":{\"specItems\":[{\"t\":\"PoE\"}]}}");
        write(&d, "index.json", "[1,2]"); // 顶层数组也算「识别」，所以用坏结构更有代表性
        write(&d, "manifest.json", "{\"complete\": true, \"failed\": []}");
        let mixed = BatchEvidence {
            files: 2,
            understood: 1,
            models: 1,
            unrecognized: vec!["index.json".into()],
            ..Default::default()
        };
        let r = evaluate_dump_batch(&d, false, None, &mixed);
        assert!(!r.complete, "{r:?}");
        assert!(r.reason.as_deref().unwrap_or("").contains("index.json"), "要点名文件：{r:?}");

        // 13c) manifest 自称 models=N 要对账：自称 337、目录只有 1 个 → 拒（清单与产物不是同一批）
        let d = mk("models-mismatch");
        write(&d, "A.json", "{}");
        write(&d, "manifest.json", "{\"complete\": true, \"failed\": [], \"models\": 337}");
        let r = ev(&d, false, None);
        assert!(!r.complete && r.reason.as_deref().unwrap_or("").contains("models=337"), "{r:?}");

        // 13d) models 对得上就认
        write(&d, "manifest.json", "{\"complete\": true, \"failed\": [], \"models\": 1}");
        let r = ev(&d, false, None);
        assert!(r.complete && r.source == "manifest", "{r:?}");

        // 14) 一个型号的真全量：仍要认得下来（下限不能写高）
        let d = mk("one-model");
        write(&d, "A.json", "{}");
        write(&d, "manifest.json", "{\"complete\": true, \"failed\": []}");
        assert!(ev(&d, false, None).complete);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn dump_batch_rejects_one_real_many_shells_and_has_override_exit() {
        // review 380 P3-379-1 / P3-379-2：闸门从「至少一个真型号」收到「每个识别成功的型号都真有参数」，
        // 同时补一个显式带原因的人工出口，否则一次形状意外 = 整队试满三次卡死。
        let root = std::env::temp_dir().join(format!("ictwb-dump-batch2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let d = root.join("one-real-many-shells");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("TEST-REAL.json"), "{\"data\":{\"specItems\":[{\"t\":\"PoE\"}]}}").unwrap();
        for m in ["TEST-S1", "TEST-S2", "TEST-S3"] {
            std::fs::write(d.join(format!("{m}.json")), "{\"data\":{\"specItems\":[]}}").unwrap();
        }
        std::fs::write(d.join("manifest.json"), "{\"complete\": true, \"failed\": []}").unwrap();
        let ev = BatchEvidence {
            files: 4,
            understood: 4,
            models: 1,
            shells: vec!["TEST-S1.json".into(), "TEST-S2.json".into(), "TEST-S3.json".into()],
            ..Default::default()
        };

        // 1) 一真多空：不许当全量，且要点名空壳
        let r = evaluate_dump_batch(&d, false, None, &ev);
        assert!(!r.complete && r.source == "none", "一真多空不许当全量：{r:?}");
        let why = r.reason.as_deref().unwrap_or("");
        assert!(why.contains("没带参数"), "{r:?}");
        assert!(why.contains("TEST-S1.json"), "要点名空壳文件：{r:?}");

        // 2) 真目录那类（全部有参数）不受影响
        let all_real = BatchEvidence { files: 4, understood: 4, models: 4, ..Default::default() };
        let r = evaluate_dump_batch(&d, false, None, &all_real);
        assert!(r.complete && r.source == "manifest", "全都有参数时照认：{r:?}");

        // 3) 本来合规的批次带开关：照 manifest 返回，不许被打成 override（review 381 P3-381-1）
        let r = evaluate_dump_batch_with_override(&d, false, None, &all_real, Some("习惯性带上"));
        assert!(r.complete && r.source == "manifest", "干净批不该被记成覆盖：{r:?}");
        assert!(r.reason.is_none(), "干净批不该带理由：{r:?}");
        let r = evaluate_dump_batch_with_override(&d, true, Some(4), &all_real, Some("习惯性带上"));
        assert!(r.complete && r.source == "manifest", "manifest 优先于 --complete：{r:?}");

        // 4) 显式覆盖：认，来源 override，原因进 reason
        let r = evaluate_dump_batch_with_override(&d, false, None, &ev, Some("抓取方确认这 3 个型号官网确实无参数"));
        assert!(r.complete && r.source == "override", "{r:?}");
        assert!(r.reason.as_deref().unwrap_or("").contains("官网确实无参数"), "{r:?}");

        // 5) 空原因不认（覆盖开关不能当日常开关用）
        let r = evaluate_dump_batch_with_override(&d, false, None, &ev, Some("   "));
        assert!(!r.complete, "空原因不许覆盖：{r:?}");

        // 6) 覆盖越不过「机器说这批没抓全」：complete:false 与 failed 非空照拒
        std::fs::write(d.join("manifest.json"), "{\"complete\": false}").unwrap();
        let r = evaluate_dump_batch_with_override(&d, false, None, &ev, Some("人工确认"));
        assert!(!r.complete && r.reason.as_deref().unwrap_or("").contains("complete:false"), "{r:?}");
        std::fs::write(d.join("manifest.json"), "{\"complete\": true, \"failed\": [\"TEST-S1\"]}").unwrap();
        let r = evaluate_dump_batch_with_override(&d, false, None, &ev, Some("人工确认"));
        assert!(!r.complete, "失败清单非空时覆盖也不认：{r:?}");

        // 7) 覆盖不能越过「没有产物」：0 个型号带参数时，一句人写的理由也不认（review 380 P2-380-1）
        //    先把 manifest 恢复成干净的全量声明，否则会先撞上「失败清单非空」那一档，测不到本档。
        std::fs::write(d.join("manifest.json"), "{\"complete\": true, \"failed\": []}").unwrap();
        let zero = BatchEvidence {
            files: 3,
            understood: 3,
            models: 0,
            shells: vec!["TEST-S1.json".into(), "TEST-S2.json".into(), "TEST-S3.json".into()],
            ..Default::default()
        };
        let r = evaluate_dump_batch_with_override(&d, false, None, &zero, Some("兜底"));
        assert!(!r.complete && r.source == "none", "零产物不许覆盖成全量：{r:?}");
        assert!(r.reason.as_deref().unwrap_or("").contains("0 个型号带参数"), "{r:?}");

        // 8) 「有参数」的判据是「有一条解析器认得的参数行」，不是「数组非空」
        assert!(!is_known_spec_item(&serde_json::json!({})), "空对象不算参数行");
        assert!(!is_known_spec_item(&serde_json::json!({"t": "PoE"})), "键名不对不算");
        assert!(
            !is_known_spec_item(&serde_json::json!({"attrName": "PoE", "attrValue": "30W"})),
            "字段改名（attrName/attrValue）不算——解析器读的是 title/val"
        );
        assert!(is_known_spec_item(&serde_json::json!({"title": "PoE", "val": "30W"})));
        assert!(!is_known_spec_item(&serde_json::json!({"title": "PoE"})), "缺值不算");

        // 9) 证据自相矛盾（三个数传反）：硬拒，不靠 debug_assert
        let bad = BatchEvidence { files: 3, understood: 5, models: 5, ..Default::default() };
        let r = evaluate_dump_batch(&d, false, None, &bad);
        assert!(!r.complete, "{r:?}");
        assert!(r.reason.as_deref().unwrap_or("").contains("不自洽"), "{r:?}");

        // 10) `models: N` 也是机器事实：对不上时覆盖不许越过（review 382 P3-382-1 / 反例 R7）
        let d = root.join("models-override");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("A.json"), "{\"data\":{\"specItems\":[{\"title\":\"PoE\",\"val\":\"30W\"}]}}").unwrap();
        std::fs::write(d.join("manifest.json"), "{\"complete\": true, \"failed\": [], \"models\": 337}").unwrap();
        let one = BatchEvidence { files: 1, understood: 1, models: 1, ..Default::default() };
        let r = evaluate_dump_batch_with_override(&d, false, None, &one, Some("人工确认这批就这些"));
        assert!(!r.complete, "models 对不上时覆盖也不许越过：{r:?}");
        assert!(r.reason.as_deref().unwrap_or("").contains("models=337"), "{r:?}");
        // 没写 complete、只写了 models：同样是机器在说「这批应有 337 个」
        std::fs::write(d.join("manifest.json"), "{\"models\": 337}").unwrap();
        let r = evaluate_dump_batch_with_override(&d, false, None, &one, Some("人工确认这批就这些"));
        assert!(!r.complete, "{r:?}");
        assert!(r.reason.as_deref().unwrap_or("").contains("不是同一批"), "{r:?}");
        // 对得上就照常走正常判定
        std::fs::write(d.join("manifest.json"), "{\"complete\": true, \"failed\": [], \"models\": 1}").unwrap();
        let r = evaluate_dump_batch_with_override(&d, false, None, &one, Some("习惯性带上"));
        assert!(r.complete && r.source == "manifest", "{r:?}");

        // 形状错那几格已抽成独立用例 `dump_batch_rejects_manifest_shape_errors`（review 384 nit：
        // 失败时用例名要能定位，不该混在六轮口径都塞进来的大函数里）。

        let _ = std::fs::remove_dir_all(&root);
    }


    /// 383/384 口径的独立用例：**奇怪 manifest 一律不许读成「机器没说话」**。
    /// 键级（complete / models 类型错）、文件级（半截 JSON / 顶层非对象）、
    /// 字段未生效（`failed` 非空但不带 `complete`）三类都在这里。
    #[test]
    fn dump_batch_rejects_manifest_shape_errors() {
        let root = std::env::temp_dir().join(format!("ictwb-shape-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let shape = root.join("shape-errors");
        std::fs::create_dir_all(&shape).unwrap();
        std::fs::write(shape.join("A.json"), "{\"data\":{\"specItems\":[{\"title\":\"PoE\",\"val\":\"30W\"}]}}").unwrap();
        let one = BatchEvidence { files: 1, understood: 1, models: 1, ..Default::default() };

        // 键级：models 写成字符串 / 小数
        std::fs::write(shape.join("manifest.json"), "{\"complete\": true, \"failed\": [], \"models\": \"337\"}").unwrap();
        let r = evaluate_dump_batch(&shape, true, Some(1), &one);
        assert!(!r.complete, "models 写成字符串不许被当成没写：{r:?}");
        assert!(r.reason.as_deref().unwrap_or("").contains("models 不是非负整数"), "{r:?}");

        std::fs::write(shape.join("manifest.json"), "{\"complete\": true, \"failed\": [], \"models\": 337.5}").unwrap();
        assert!(!evaluate_dump_batch(&shape, true, Some(1), &one).complete, "models 写成小数不许放行");

        // 键级：complete 写成字符串
        std::fs::write(shape.join("manifest.json"), "{\"complete\": \"false\"}").unwrap();
        let r = evaluate_dump_batch(&shape, true, Some(1), &one);
        assert!(!r.complete, "complete 写成字符串 \"false\" 不许当没表态：{r:?}");
        assert!(r.reason.as_deref().unwrap_or("").contains("complete 不是布尔"), "{r:?}");

        // 文件级：半截 JSON（抓取脚本写一半被杀）—— 384 判词 C1
        std::fs::write(shape.join("manifest.json"), "{\"complete\":tru").unwrap();
        let r = evaluate_dump_batch(&shape, true, Some(1), &one);
        assert!(!r.complete, "半截 manifest 不许当没写：{r:?}");
        assert!(r.reason.as_deref().unwrap_or("").contains("不是合法 JSON"), "{r:?}");

        // 文件级：顶层不是对象 —— 384 判词 C2
        std::fs::write(shape.join("manifest.json"), "[]").unwrap();
        let r = evaluate_dump_batch(&shape, true, Some(1), &one);
        assert!(!r.complete, "顶层数组不是 manifest，不许当没写：{r:?}");
        assert!(r.reason.as_deref().unwrap_or("").contains("顶层应为对象"), "{r:?}");

        // 字段未生效：`failed` 非空但不带 complete —— 384 判词 S1/S2（机器事实与是否声明全量无关）
        std::fs::write(shape.join("manifest.json"), "{\"failed\": [\"Z9\"]}").unwrap();
        let r = evaluate_dump_batch(&shape, true, Some(1), &one);
        assert!(!r.complete, "failed 非空、没写 complete 也是机器事实：{r:?}");
        assert!(r.reason.as_deref().unwrap_or("").contains("Z9"), "拒因要点名失败型号：{r:?}");

        std::fs::write(shape.join("manifest.json"), "{\"failed\": [\"Z9\"], \"models\": 1}").unwrap();
        assert!(!evaluate_dump_batch(&shape, true, Some(1), &one).complete, "models 对得上也救不了 failed 非空");

        // 形状收严不许误伤好批：干净 manifest + 覆盖开关仍走 manifest、无理由
        std::fs::write(shape.join("manifest.json"), "{\"complete\": true, \"failed\": [], \"models\": 1}").unwrap();
        let r = evaluate_dump_batch_with_override(&shape, false, None, &one, Some("习惯性带上"));
        assert!(r.complete && r.source == "manifest" && r.reason.is_none(), "{r:?}");

        // `null` 按没写处理（与缺键同义）—— 384 预测 4：不许被顺手改坏
        std::fs::write(shape.join("manifest.json"), "{\"complete\": null, \"models\": null}").unwrap();
        let r = evaluate_dump_batch(&shape, true, Some(1), &one);
        assert!(r.complete && r.source == "flag", "null 当没写：{r:?}");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn new_skus_enter_spec_job_queue_but_old_ones_do_not() {
        // D-587 接线：新型号入库即排队（当天到期）；老型号重复导入不重排、不清零进度。
        let db = ictwb_db::Db::open_in_memory(&test_registry()).unwrap();
        let conn = db.connection();
        let first = parse_csv(&csv_7col("TEST-Q1,甲,100,80,x,交换机,1\nTEST-Q2,乙,200,,y,交换机,1")).unwrap();
        import_quote(conn, "qf-q1", "brand-neutral", "sha-q1", None, "{}", &first).unwrap();
        let today = ictwb_spec_job::schedule::today(conn).unwrap();
        let due = ictwb_spec_job::schedule::at_startup(conn, &today).unwrap();
        assert_eq!(due, vec!["TEST-Q1".to_string(), "TEST-Q2".to_string()], "新型号要当天就排上");

        // 第一次补参失败（可重试原因）→ 次日再试
        ictwb_spec_job::schedule::record(
            conn, "TEST-Q1", &today,
            ictwb_spec_job::schedule::AttemptResult::Failed(ictwb_spec_job::FailReason::Timeout),
        ).unwrap();
        let due = ictwb_spec_job::schedule::at_startup(conn, &today).unwrap();
        assert_eq!(due, vec!["TEST-Q2".to_string()], "失败排到次日后，今天不该再跑");

        // 老型号再次出现在新报价单：进度不得被清零，也不得重新排到「今天」
        // 同型号改价会撞冲突检查（整份不导入），所以这里用「价格一致」的版本重导一次
        let same = parse_csv(&csv_7col("TEST-Q1,甲,100,80,x,交换机,1")).unwrap();
        let rep = import_quote(conn, "qf-q2", "brand-neutral", "sha-q2", None, "{}", &same).unwrap();
        assert_eq!(rep.merged_identical, 1, "同价同型号只并账");
        let row = ictwb_db::load_spec_job_item(conn, "TEST-Q1").unwrap().unwrap();
        assert_eq!(row.attempts, 1, "重复导入不得把进度清零");
        assert_ne!(row.due_on.as_deref(), Some(today.as_str()), "也不得把已排期的行拉回今天");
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
        assert!(err.contains("价格不一致"), "{err}");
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
