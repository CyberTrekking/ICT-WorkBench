//! 交付：合计、偏离完整性、导出表格（3.9 / D-019 / M4 验收项）。
//!
//! 三条不能含糊的：
//! 1. **自洽没过的方案不许导出**（R-07 / 3.10「自洽校验不得被 UI 绕过」）——导出函数直接返回 `Err`。
//! 2. **导出必须保序**，且每行带来源与置信度：客户拿着表去谈价，得能追溯这个数哪来的。
//! 3. **偏离六要素缺一条就不算注明**（D-019）：偏离项 / 方向 / 幅度 / 依据 / 影响 / 是否需人工确认。
//!
//! 为什么导出不直接写 xlsx：仓库没有 xlsx 依赖（R-14 不得引入未锁点依赖），
//! 而 3.3 已定「报价单 / 方案文档由 SwiftUI 文档 API 直接读写」。所以本模块只产出
//! **二维表格数据**，落盘格式交给 UI 层决定——业务逻辑仍然只在这里一份。

use ictwb_schema::Grade;

/// 方案表的一行。`layer` 是拓扑层级（网关 / 核心 / 接入……），可空。
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub layer: Option<String>,
    pub sku: String,
    pub qty: u32,
    pub unit_price: f64,
    pub unit_cost: f64,
    /// 来源（官网 URL 或「报价单」等），导出时必须带上
    pub source: Option<String>,
    pub grade: Grade,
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
        }
    }

    pub fn subtotal_price(&self) -> f64 {
        self.unit_price * self.qty as f64
    }

    pub fn subtotal_cost(&self) -> f64 {
        self.unit_cost * self.qty as f64
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Totals {
    pub price: f64,
    pub cost: f64,
    pub qty: u32,
}

/// 合计。**价格口径不可改**（D-008/009）：单价 = 用户参考价，成本价 = 工程商 / 普通渠道参考价。
pub fn totals(lines: &[Line]) -> Totals {
    let mut t = Totals { price: 0.0, cost: 0.0, qty: 0 };
    for l in lines {
        t.price += l.subtotal_price();
        t.cost += l.subtotal_cost();
        t.qty += l.qty;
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

/// 导出失败的原因。**自洽未过就导出**是最严重的一类，单列。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportError {
    /// 方案没通过自洽校验（R-07）
    NotSelfConsistent,
    /// 没有行可导
    Empty,
    /// 有偏离没注明完整
    IncompleteDeviation { item: String, missing: Vec<&'static str> },
}

/// 导出视图：同一份方案，内部核价与对外报价**分开生成**（D-318 / R-32）。
///
/// - `Internal`：内部核价表，保留成本价与小计成本；
/// - `External`：对外报价单，**结构性不含任何成本列/成本值**（不是靠调用方别打印）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportView {
    Internal,
    External,
}

impl ExportView {
    pub fn as_str(self) -> &'static str {
        match self {
            ExportView::Internal => "内部核价",
            ExportView::External => "对外报价",
        }
    }
}

/// 产出可直接落盘的二维表（第一行为表头）。
///
/// 列：层 / 型号 / 数量 / 单价 / 成本价 / 小计单价 / 小计成本 / 来源 / 置信度
///
/// 等价于 `export_rows_for(..., ExportView::Internal)`；对外件必须走
/// `export_rows_for(..., ExportView::External)`，不得拿内部表删列后手动外发。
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
/// 对外视图列：层 / 型号 / 数量 / 单价 / 小计单价 / 来源 / 置信度（**没有成本价、没有小计成本**）。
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

    let header: &[&str] = match view {
        ExportView::Internal => &["层", "型号", "数量", "单价", "成本价", "小计单价", "小计成本", "来源", "置信度"],
        ExportView::External => &["层", "型号", "数量", "单价", "小计单价", "来源", "置信度"],
    };
    let mut rows = Vec::with_capacity(lines.len() + 1);
    rows.push(header.iter().map(|s| s.to_string()).collect());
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
        let base = [
            l.layer.clone().unwrap_or_default(),
            l.sku.clone(),
            l.qty.to_string(),
            money(l.unit_price),
        ];
        let tail = [
            l.source.clone().unwrap_or_else(|| "未标注".into()),
            l.grade.as_str().to_string(),
        ];
        let mut row = Vec::with_capacity(header.len());
        match view {
            ExportView::Internal => {
                row.extend(base);
                row.push(cost_cell(l.unit_cost));
                row.push(money(l.subtotal_price()));
                row.push(cost_cell(l.subtotal_cost()));
                row.extend(tail);
            }
            ExportView::External => {
                row.extend(base);
                row.push(money(l.subtotal_price()));
                row.extend(tail);
            }
        }
        rows.push(row);
    }
    Ok(rows)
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

/// 原子落盘：先写同目录临时文件再 rename，失败清理临时文件，不留下半份或旧结果。
pub fn write_export_file(path: &str, content: &str) -> std::io::Result<()> {
    let tmp = format!("{path}.tmp");
    if let Err(e) = std::fs::write(&tmp, content.as_bytes()) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}
