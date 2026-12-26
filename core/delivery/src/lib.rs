//! 交付：合计、偏离完整性、导出表格（3.9 / D-019 / M4 验收项）。
//!
//! 三条不能含糊的：
//! 1. **自洽没过的方案不许导出**（R-07 / 3.10「自洽校验不得被 UI 绕过」）——导出函数直接返回 `Err`。
//! 2. **导出必须保序**，内部核价表每行带来源与置信度便于追溯；对外报价只给客户要看的栏目，
//!    来源链接、置信度、成本、客户标识、OCR 原文、内部说明一律不得出现（D-768 / D-770）。
//! 3. **偏离六要素缺一条就不算注明**（D-019）：偏离项 / 方向 / 幅度 / 依据 / 影响 / 是否需人工确认。
//!
//! 为什么导出不直接写 xlsx：仓库没有 xlsx 依赖（R-14 不得引入未锁点依赖），
//! 本模块只产出**二维表格数据**，落盘格式交给脚本/UI 层决定——业务逻辑仍然只在这里一份。

use ictwb_schema::Grade;
use std::io::Write;

/// 方案表的一行。`layer` 是拓扑层级（网关 / 核心 / 接入……），可空。
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub layer: Option<String>,
    pub sku: String,
    pub qty: u32,
    pub unit_price: f64,
    pub unit_cost: f64,
    /// 来源（官网 URL 或「报价单」等），只进内部核价表
    pub source: Option<String>,
    pub grade: Grade,
    /// 客户清单里的满足情况（D-322）：满足 / 偏离 / 待确认
    pub conformity: Conformity,
    /// 偏离说明（D-322）：偏离细节另列，不混进状态词
    pub deviation_note: String,
    /// 不属本报价范围（D-322）：单列，不混格
    pub out_of_scope: String,
    /// 价格性质（D-317）：准价 / 概算
    pub price_nature: PriceNature,
    /// 缺口处置（D-315 / D-303）：阻断 / 库外自购 / 有替代方案 / 降档已配 / 待确认 / 说明
    pub gap_disposition: Option<GapDisposition>,
    /// 找谁要（D-315 / D-303）：内部留痕；对外表按 D-828 不再单列
    pub who_to_ask: String,
    /// 框式组合机的子件型号（`SKU×数量`，单台口径）：导出「型号」列时附在主机箱后面
    pub components: Vec<String>,
}

impl Line {
    pub fn new(sku: &str, qty: u32, unit_price: f64, unit_cost: f64, grade: Grade) -> Self {
        Self {
            layer: None,
            sku: sku.into(),
            qty,
            unit_price,
            unit_cost,
            source: None,
            grade,
            conformity: Conformity::Satisfied,
            deviation_note: String::new(),
            out_of_scope: String::new(),
            price_nature: PriceNature::Exact,
            gap_disposition: None,
            who_to_ask: String::new(),
            components: Vec::new(),
        }
    }

    pub fn subtotal_price(&self) -> f64 {
        self.unit_price * self.qty as f64
    }

    pub fn subtotal_cost(&self) -> f64 {
        self.unit_cost * self.qty as f64
    }
}

/// 客户清单「满足情况」三状态（D-322）：只许这三词，不臆造同义词。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conformity {
    Satisfied,
    Deviated,
    Pending,
}

impl Conformity {
    pub fn as_str(self) -> &'static str {
        match self {
            Conformity::Satisfied => "满足",
            Conformity::Deviated => "偏离",
            Conformity::Pending => "待确认",
        }
    }
}

/// 价格性质（D-317）：准价 / 概算。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PriceNature {
    Exact,
    Estimate,
}

impl PriceNature {
    pub fn as_str(self) -> &'static str {
        match self {
            PriceNature::Exact => "准价",
            PriceNature::Estimate => "概算",
        }
    }
}

/// 缺口处置六类（D-315 / D-303，用户 2026-12-17 拍板）：阻断 / 库外自购 / 有替代方案 / 降档已配 / 待确认 / 说明。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GapDisposition {
    Block,
    OutOfScope,
    HasAlternative,
    Downgraded,
    Pending,
    Note,
}

impl GapDisposition {
    pub fn as_str(self) -> &'static str {
        match self {
            GapDisposition::Block => "阻断",
            GapDisposition::OutOfScope => "库外自购",
            GapDisposition::HasAlternative => "有替代方案",
            GapDisposition::Downgraded => "降档已配",
            GapDisposition::Pending => "待确认",
            GapDisposition::Note => "说明",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Totals {
    pub price: f64,
    pub cost: f64,
    pub qty: u32,
    /// D-317：合计拆「准价 + 概算」两段
    pub price_exact: f64,
    pub price_estimate: f64,
    pub cost_exact: f64,
    pub cost_estimate: f64,
}

/// 合计。**价格口径不可改**（D-008/009）：单价 = 用户参考价，成本价 = 工程商 / 普通渠道参考价。
pub fn totals(lines: &[Line]) -> Totals {
    let mut t = Totals {
        price: 0.0,
        cost: 0.0,
        qty: 0,
        price_exact: 0.0,
        price_estimate: 0.0,
        cost_exact: 0.0,
        cost_estimate: 0.0,
    };
    for l in lines {
        let sp = l.subtotal_price();
        let sc = l.subtotal_cost();
        t.price += sp;
        t.cost += sc;
        t.qty += l.qty;
        match l.price_nature {
            PriceNature::Exact => {
                t.price_exact += sp;
                t.cost_exact += sc;
            }
            PriceNature::Estimate => {
                t.price_estimate += sp;
                t.cost_estimate += sc;
            }
        }
    }
    t
}

/// 偏离方向。D-019 要求写「高于还是低于需求」。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Above,
    Below,
}

impl Direction {
    pub fn as_str(self) -> &'static str {
        match self {
            Direction::Above => "高于需求",
            Direction::Below => "低于需求",
        }
    }
}

/// 一条偏离。六要素齐全才算「注明」，缺一条就不是（D-019）。
#[derive(Debug, Clone, PartialEq)]
pub struct Deviation {
    pub item: String,
    pub direction: Direction,
    pub magnitude: String,
    pub basis: String,
    pub impact: String,
    pub needs_human: bool,
}

/// 检查偏离是否注明完整。返回缺失的要素名；空 vec = 合格。
///
/// 返回要素名而不是错误码：错误码表里没有偏离类码，凭空增码属口径变更（R-23）。
pub fn missing_elements(d: &Deviation) -> Vec<&'static str> {
    let mut out = Vec::new();
    if d.item.trim().is_empty() {
        out.push("偏离项");
    }
    if d.magnitude.trim().is_empty() {
        out.push("幅度");
    }
    if d.basis.trim().is_empty() {
        out.push("依据");
    }
    if d.impact.trim().is_empty() {
        out.push("影响");
    }
    out
}

/// 偏离说明（客户表「偏离说明」列）：把六要素写成一段可读文字。
pub fn deviation_note(d: &Deviation) -> String {
    format!(
        "{}：{}，{}；依据：{}；影响：{}",
        d.item,
        d.direction.as_str(),
        d.magnitude,
        d.basis,
        d.impact
    )
}

/// 导出失败的原因。**自洽未过就导出**是最严重的一类，单列。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportError {
    /// 方案没通过自洽校验（R-07）
    NotSelfConsistent,
    /// 没有行可导
    Empty,
    /// 有偏离没注明完整
    IncompleteDeviation { item: String, missing: Vec<&'static str> },
    /// 对外视图出现禁用字段/内容（D-770 对外白名单）
    ForbiddenExternalField { detail: String },
}

/// 导出视图：同一份方案，内部核价与对外报价**分开生成**（D-318 / R-32）。
///
/// - `Internal`：内部核价表，保留成本价与小计成本；
/// - `External`：对外报价单，**结构性不含任何成本/来源/置信度/客户标识/OCR/内部说明**（D-770）。
/// - `Workbook`：给本机「导出 Excel」用的带成本列视图（D-830：在 D-828 八列基础上加「成本价」，
///   仍不含来源 / 置信度 / 客户标识 / OCR / 内部说明 / 可降可省）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportView {
    Internal,
    External,
    Workbook,
}

impl ExportView {
    pub fn as_str(self) -> &'static str {
        match self {
            ExportView::Internal => "内部核价",
            ExportView::External => "对外报价",
            ExportView::Workbook => "导出 Excel",
        }
    }
}

/// 对外报价表头（D-770，用户 2026-12-17 拍板；D-828 用户 2026-12-19 删减 3 列）：
/// 只给客户要看的栏目。来源链接 / 置信度 / 成本 / 客户标识 / OCR 原文 / 内部说明一律不得出现。
/// D-828：「不属本报价范围 / 价格性质 / 找谁要」不再单列（导出 Excel 汇总页也不再有「档位」列）。
pub const EXTERNAL_HEADER: [&str; 8] = [
    "层",
    "型号",
    "数量",
    "单价",
    "金额",
    "满足情况",
    "偏离说明",
    "缺口处置",
];

/// 「导出 Excel」表头（D-830）：在 D-828 对外八列基础上加「成本价」。
/// 列：层 / 型号 / 数量 / 单价 / 成本价 / 金额 / 满足情况 / 偏离说明 / 缺口处置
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

/// 导出「型号」列：普通整机只写型号；框式组合整机在型号后附上单台子件型号。
pub fn model_cell(l: &Line) -> String {
    if l.components.is_empty() {
        l.sku.clone()
    } else {
        format!("{}（单台含子件：{}）", l.sku, l.components.join("、"))
    }
}

/// 内部核价表头（保持 D-768 的 9 列不回退）。
pub const INTERNAL_HEADER: [&str; 9] = [
    "层",
    "型号",
    "数量",
    "单价",
    "成本价",
    "小计单价",
    "小计成本",
    "来源",
    "置信度",
];

/// 对外白名单禁用词（表头与单元格均不得出现）。检查时大小写无关。
pub const EXTERNAL_FORBIDDEN: [&str; 12] = [
    "成本",
    "未知（报价单无成本价）",
    "来源",
    "http://",
    "https://",
    "置信度",
    "客户标识",
    "ocr",
    "file_id",
    "内部说明",
    "可降",
    "可省",
];

/// 校验面向客户的二维表是否满足 D-770 白名单与列值口径。
pub fn validate_external_rows(rows: &[Vec<String>]) -> Result<(), String> {
    let Some(header) = rows.first() else {
        return Err("对外表没有表头".into());
    };
    if header.len() != EXTERNAL_HEADER.len()
        || header.iter().zip(EXTERNAL_HEADER.iter()).any(|(a, b)| a != b)
    {
        return Err(format!(
            "对外表头不符合 D-770 白名单：{header:?}（应为 {EXTERNAL_HEADER:?}）"
        ));
    }
    for (i, row) in rows.iter().enumerate() {
        if row.len() != EXTERNAL_HEADER.len() {
            return Err(format!("对外表第 {} 行列数不对：{}（要 {}）", i + 1, row.len(), EXTERNAL_HEADER.len()));
        }
        for cell in row {
            let low = cell.to_lowercase();
            for bad in EXTERNAL_FORBIDDEN {
                if low.contains(&bad.to_lowercase()) {
                    return Err(format!("对外表出现禁用内容「{bad}」：{cell:?}"));
                }
            }
        }
        if i == 0 {
            continue;
        }
        // 库外自购行（型号为空、缺口处置为库外自购）不要求满足情况；
        // 其余行只许三状态词。
        let gap = row[7].trim();
        let is_oos_row = row[1].trim().is_empty() && gap == GapDisposition::OutOfScope.as_str();
        if is_oos_row {
            if row[6].trim().is_empty() {
                return Err(format!("库外行第 {} 行必须在偏离说明写明项目名称", i + 1));
            }
            continue;
        }
        let status = row[5].trim();
        if !matches!(status, "满足" | "偏离" | "待确认") {
            return Err(format!("第 {} 行满足情况只能是 满足/偏离/待确认，实得 {status:?}", i + 1));
        }
        if !gap.is_empty()
            && !matches!(
                gap,
                "阻断" | "库外自购" | "有替代方案" | "降档已配" | "待确认" | "说明"
            )
        {
            return Err(format!("第 {} 行缺口处置不在六类口径内：{gap:?}", i + 1));
        }
    }
    Ok(())
}

/// 校验「导出 Excel」二维表：表头固定为 D-830 九列（含成本价），
/// 仍禁止来源链接 / 置信度 / 客户标识 / OCR / 内部说明 / 可降可省等内部内容。
pub fn validate_workbook_rows(rows: &[Vec<String>]) -> Result<(), String> {
    let Some(header) = rows.first() else {
        return Err("导出 Excel 表没有表头".into());
    };
    if header.len() != WORKBOOK_HEADER.len()
        || header.iter().zip(WORKBOOK_HEADER.iter()).any(|(a, b)| a != b)
    {
        return Err(format!(
            "导出 Excel 表头不符合 D-830：{header:?}（应为 {WORKBOOK_HEADER:?}）"
        ));
    }
    const FORBIDDEN: [&str; 10] = [
        "来源",
        "http://",
        "https://",
        "置信度",
        "客户标识",
        "ocr",
        "file_id",
        "内部说明",
        "可降",
        "可省",
    ];
    for (i, row) in rows.iter().enumerate() {
        if row.len() != WORKBOOK_HEADER.len() {
            return Err(format!("导出 Excel 第 {} 行列数不对：{}（要 {}）", i + 1, row.len(), WORKBOOK_HEADER.len()));
        }
        for cell in row {
            let low = cell.to_lowercase();
            for bad in FORBIDDEN {
                if low.contains(&bad.to_lowercase()) {
                    return Err(format!("导出 Excel 出现禁用内容「{bad}」：{cell:?}"));
                }
            }
        }
        if i == 0 {
            continue;
        }
        let gap = row[8].trim();
        let is_oos_row = row[1].trim().is_empty() && gap == GapDisposition::OutOfScope.as_str();
        if is_oos_row {
            if row[7].trim().is_empty() {
                return Err(format!("库外行第 {} 行必须在偏离说明写明项目名称", i + 1));
            }
            continue;
        }
        let status = row[6].trim();
        if !matches!(status, "满足" | "偏离" | "待确认") {
            return Err(format!("第 {} 行满足情况只能是 满足/偏离/待确认，实得 {status:?}", i + 1));
        }
        if !gap.is_empty()
            && !matches!(
                gap,
                "阻断" | "库外自购" | "有替代方案" | "降档已配" | "待确认" | "说明"
            )
        {
            return Err(format!("第 {} 行缺口处置不在六类口径内：{gap:?}", i + 1));
        }
    }
    Ok(())
}

/// 产出可直接落盘的二维表（第一行为表头），等价于内部核价视图。
///
/// 列：层 / 型号 / 数量 / 单价 / 成本价 / 小计单价 / 小计成本 / 来源 / 置信度
///
/// 对外件必须走 `export_rows_for(..., ExportView::External)`，不得拿内部表删列后手动外发。
pub fn export_rows(
    lines: &[Line],
    deviations: &[Deviation],
    self_consistent: bool,
) -> Result<Vec<Vec<String>>, ExportError> {
    export_rows_for(lines, deviations, self_consistent, ExportView::Internal)
}

/// 按视图产出二维表。守卫（自洽/空方案/偏离完整）对两个视图完全一致，
/// 不允许对外视图绕过任何一道前置校验（R-07 / R-12）。
///
/// 对外视图列（D-828）：层 / 型号 / 数量 / 单价 / 金额 / 满足情况 / 偏离说明 / 缺口处置
/// （**没有成本、来源链接、置信度、客户标识、OCR、内部说明**）。
/// 框式组合整机的子件型号附在「型号」列里（`model_cell`）。
pub fn export_rows_for(
    lines: &[Line],
    deviations: &[Deviation],
    self_consistent: bool,
    view: ExportView,
) -> Result<Vec<Vec<String>>, ExportError> {
    if !self_consistent {
        return Err(ExportError::NotSelfConsistent);
    }
    if lines.is_empty() {
        return Err(ExportError::Empty);
    }
    for d in deviations {
        let missing = missing_elements(d);
        if !missing.is_empty() {
            return Err(ExportError::IncompleteDeviation {
                item: d.item.clone(),
                missing,
            });
        }
    }

    let mut rows = Vec::with_capacity(lines.len() + 1);
    match view {
        ExportView::Internal => {
            rows.push(INTERNAL_HEADER.iter().map(|s| s.to_string()).collect());
            // 保序：按传入顺序输出，不重排（M4 验收项）
            // round 187 P1：成本价为 0 = 报价单里没有这一列，**不等于免费**。
            // 原来直接打 0.00，方案合计就变成「0 元成本」，没有任何标记，等于把未知当已知（R-32）。
            let cost_cell = |c: f64| {
                if c > 0.0 {
                    money(c)
                } else {
                    "未知（报价单无成本价）".to_string()
                }
            };
            for l in lines {
                let mut row = Vec::with_capacity(INTERNAL_HEADER.len());
                row.push(l.layer.clone().unwrap_or_default());
                row.push(model_cell(l));
                row.push(l.qty.to_string());
                row.push(money(l.unit_price));
                row.push(cost_cell(l.unit_cost));
                row.push(money(l.subtotal_price()));
                row.push(cost_cell(l.subtotal_cost()));
                row.push(l.source.clone().unwrap_or_else(|| "未标注".into()));
                row.push(l.grade.as_str().to_string());
                rows.push(row);
            }
        }
        ExportView::External => {
            rows.push(EXTERNAL_HEADER.iter().map(|s| s.to_string()).collect());
            for l in lines {
                rows.push(vec![
                    l.layer.clone().unwrap_or_default(),
                    model_cell(l),
                    l.qty.to_string(),
                    money(l.unit_price),
                    money(l.subtotal_price()),
                    l.conformity.as_str().to_string(),
                    l.deviation_note.clone(),
                    l.gap_disposition.map(|g| g.as_str().to_string()).unwrap_or_default(),
                ]);
            }
            if let Err(detail) = validate_external_rows(&rows) {
                return Err(ExportError::ForbiddenExternalField { detail });
            }
        }
        ExportView::Workbook => {
            rows.push(WORKBOOK_HEADER.iter().map(|s| s.to_string()).collect());
            let cost_cell = |c: f64| {
                if c > 0.0 {
                    money(c)
                } else {
                    "未知（报价单无成本价）".to_string()
                }
            };
            for l in lines {
                rows.push(vec![
                    l.layer.clone().unwrap_or_default(),
                    model_cell(l),
                    l.qty.to_string(),
                    money(l.unit_price),
                    cost_cell(l.unit_cost),
                    money(l.subtotal_price()),
                    l.conformity.as_str().to_string(),
                    l.deviation_note.clone(),
                    l.gap_disposition.map(|g| g.as_str().to_string()).unwrap_or_default(),
                ]);
            }
            if let Err(detail) = validate_workbook_rows(&rows) {
                return Err(ExportError::ForbiddenExternalField { detail });
            }
        }
    }
    Ok(rows)
}

/// 不属本报价范围的行（D-322 / D-770）：追加在对外表末尾，不混进正常报价行的偏离说明。
/// D-828：不属本报价范围 / 找谁要 两列已删，项目名称写进「偏离说明」、缺口处置固定「库外自购」。
pub fn out_of_scope_extra_rows(items: &[String]) -> Vec<Vec<String>> {
    items
        .iter()
        .filter(|s| !s.trim().is_empty())
        .map(|item| {
            let mut row = vec![String::new(); EXTERNAL_HEADER.len()];
            row[6] = item.trim().to_string();
            row[7] = GapDisposition::OutOfScope.as_str().to_string();
            row
        })
        .collect()
}

/// CSV 单元格转义：含逗号、引号、换行时按 RFC 4180 加引号。
pub fn csv_cell(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// 二维表 → CSV 文本（不含结尾换行；与 Python csv.writer 默认 CRLF 不同，脚本按 csv 模块读两种都认）。
pub fn rows_to_csv(rows: &[Vec<String>]) -> String {
    rows.iter()
        .map(|r| r.iter().map(|c| csv_cell(c)).collect::<Vec<_>>().join(","))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 金额保留两位，避免 `1150.1999999999998` 这种浮点尾巴出现在报价单上。
fn money(v: f64) -> String {
    format!("{v:.2}")
}

/// 某一档的两个导出文件路径：原 `{prefix}-{tier}.csv` 为内部核价，
/// `{prefix}-{tier}.external.csv` 为对外报价（D-768）。
pub fn export_paths(prefix: &str, tier_key: &str) -> (String, String) {
    (
        format!("{prefix}-{tier_key}.csv"),
        format!("{prefix}-{tier_key}.external.csv"),
    )
}

/// 清理上一次运行留下的同前缀导出文件（内部 / 对外 / 临时文件）。
///
/// 只删本模块知道的四类文件（内部 / 对外 / 各自 .tmp），不碰用户同前缀的其他文件。
/// 返回删掉的个数；除 NotFound 外的删除错误**直接返回 Err**，调用方必须停止导出，
/// 不能带着删不掉的旧结果继续（避免旧文件被误当成本次结果）。
pub fn clear_stale_exports(prefix: &str, tier_keys: &[&str]) -> std::io::Result<usize> {
    let mut removed = 0usize;
    for key in tier_keys {
        let (internal, external) = export_paths(prefix, key);
        for path in [
            internal.clone(),
            format!("{internal}.tmp"),
            external.clone(),
            format!("{external}.tmp"),
        ] {
            match std::fs::remove_file(&path) {
                Ok(()) => removed += 1,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
    }
    Ok(removed)
}

/// D-773：撤回 / 清理导出文件时不再用 `let _ = remove_file` 吞掉删除失败。
/// 返回每一条删除失败的提示（文件不存在不算失败）；调用方打印出来，避免半套残留被静默忽略。
pub fn rollback_export_files(paths: &[&str]) -> Vec<String> {
    let mut warnings = Vec::new();
    for path in paths {
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => warnings.push(format!("撤回导出文件 {path} 失败：{e}")),
        }
    }
    warnings
}

/// 原子落盘：先写同目录临时文件再 rename，失败清理临时文件，不留下半份或旧结果。
pub fn write_export_file(path: &str, content: &str) -> std::io::Result<()> {
    let tmp = format!("{path}.tmp");
    if let Err(e) = std::fs::write(&tmp, content.as_bytes()) {
        if let Err(clean) = std::fs::remove_file(&tmp) {
            eprintln!("导出临时文件清理失败 {tmp}: {clean}");
        }
        return Err(e);
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        if let Err(clean) = std::fs::remove_file(&tmp) {
            eprintln!("导出临时文件清理失败 {tmp}: {clean}");
        }
        return Err(e);
    }
    Ok(())
}

/// D-770 本机导出审计：时间 / 档位 / 内部或对外 / 方案内容指纹 / 成功或失败原因。
/// 不联网，append-only（永远以追加方式打开，不截断旧记录）。
#[derive(Debug, Clone, PartialEq)]
pub struct ExportAuditRecord {
    pub tier: String,
    pub view: ExportView,
    /// 指纹口径标识：本模块固定为 `FINGERPRINT_KIND_PLAN`（与 Python 文件字节指纹区分）。
    pub fingerprint_kind: String,
    pub fingerprint: String,
    pub success: bool,
    pub reason: String,
}

/// 本机 UTC 时间 `YYYY-MM-DDTHH:MM:SSZ`（不引入时间库；只用标准库）。
pub fn utc_now_iso8601() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    let (y, mo, d) = civil_from_days(days);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

/// Howard Hinnant civil_from_days（1970-01-01 起的天数 → 年月日）。
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 71_9468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + if m <= 2 { 1 } else { 0 }, m, d)
}

fn json_escape(s: &str) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Rust 导出审计的指纹口径：方案字段规范化文本的 SHA-256（覆盖交付行业务字段 + 偏离六要素）。
/// 阻断/失败/尚未写出文件时也能算；**不是**输出 CSV 文件字节的哈希，不能与 Python
/// `input-files-sha256-v1`（输入文件字节 SHA-256）直接对账。
pub const FINGERPRINT_KIND_PLAN: &str = "plan-fields-sha256-v1";

/// 追加一条本机审计记录（JSON Lines，append-only，不联网）。
pub fn append_export_audit(path: &str, rec: &ExportAuditRecord) -> std::io::Result<()> {
    if let Some(parent) = std::path::Path::new(path).parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let line = format!(
        "{{\"time\":\"{}\",\"tier\":\"{}\",\"view\":\"{}\",\"fingerprint_kind\":\"{}\",\"fingerprint\":\"{}\",\"success\":{},\"reason\":\"{}\"}}\n",
        utc_now_iso8601(),
        json_escape(&rec.tier),
        json_escape(rec.view.as_str()),
        json_escape(&rec.fingerprint_kind),
        json_escape(&rec.fingerprint),
        if rec.success { "true" } else { "false" },
        json_escape(&rec.reason),
    );
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    f.write_all(line.as_bytes())
}

/// 方案内容指纹（SHA-256 hex，口径 `FINGERPRINT_KIND_PLAN`）：覆盖交付行的全部业务字段与
/// 偏离六要素，顺序敏感。用于本地导出审计，失败/成功都能给出同一份方案指纹；
/// 对象是「方案字段」不是「CSV 文件字节」，和 Python 的 `input-files-sha256-v1` 分属两种口径。
pub fn plan_fingerprint(lines: &[Line], deviations: &[Deviation]) -> String {
    let mut buf = String::new();
    for l in lines {
        buf.push_str(&format!(
            "L\t{}\t{}\t{}\t{}\t{:.2}\t{:.2}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            l.layer.as_deref().unwrap_or(""),
            l.sku,
            l.components.join("、"),
            l.qty,
            l.unit_price,
            l.unit_cost,
            l.source.as_deref().unwrap_or(""),
            l.grade.as_str(),
            l.conformity.as_str(),
            l.deviation_note.replace('\t', " ").replace('\n', " "),
            l.out_of_scope.replace('\t', " ").replace('\n', " "),
            l.price_nature.as_str(),
            l.gap_disposition.map(|g| g.as_str()).unwrap_or(""),
            l.who_to_ask.replace('\t', " ").replace('\n', " "),
        ));
    }
    for d in deviations {
        buf.push_str(&format!(
            "D\t{}\t{}\t{}\t{}\t{}\t{}\n",
            d.item.replace('\t', " "),
            d.direction.as_str(),
            d.magnitude.replace('\t', " "),
            d.basis.replace('\t', " "),
            d.impact.replace('\t', " "),
            d.needs_human
        ));
    }
    sha256_hex(buf.as_bytes())
}

/// 纯 Rust SHA-256（不新增依赖，R-14）；返回小写 hex。
pub fn sha256_hex(bytes: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let bit_len = (bytes.len() as u64) * 8;
    let mut msg = bytes.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}
