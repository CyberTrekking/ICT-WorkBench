//! 无头参数表反推归槽（M3-3a，plans/022；D-629）。
//!
//! 客户经常直接丢一张**没有表头**的参数表（或 OCR 出来的单元格流）：第一列是型号、
//! 中间是参数名、最后一列是值；也有两列的「参数 | 值」。这类表**必须能解析**，
//! 不是一律拒答——用户 2026-14 当场纠正了旧口径（原 AGENTS M3 验收写「拒绝无头表格并
//! 返回规定错误码」），现行口径按 022 的三档：
//!
//! - **A 档**：归槽依据可回溯（参数名别名命中 + 值能落到该槽位的取值域），自动归槽；
//! - **B 档**：有数字但参数名认不出 / 多候选 —— 存疑，转人工，**不出阻断码**；
//! - **C 档**：整表没有任何可归槽依据（纯自由文本、无数字、结构解析不了）→ `E_NO_HEAD_TABLE`。
//!
//! 硬约束（R-05 延伸到需求侧）：**不按列序号猜列义**。列位置只用来切「参数名在哪一格」，
//! 归属必须来自别名表或值模式，理由写进 `why`，客户能复核。
//!
//! 本模块只做「表格单元格 → 槽位线索」，不参与打分与硬约束裁决（D-027）。

/// 整表无任何归槽依据时返回的错误码（`contracts/error-codes.yaml` 已有码）。
pub const NO_HEAD_TABLE: &str = "E_NO_HEAD_TABLE";

/// 一个推断结果的证据档位（对应 022 的 A/B/C）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grade {
    /// A 档：可自动归槽（别名命中 + 值合法）。
    Auto,
    /// B 档：存疑，转人工（不阻断）。
    Manual,
    /// C 档：无法归槽（拒答，返回 `E_NO_HEAD_TABLE`）。
    Refuse,
}

/// 一行推断结果。
#[derive(Debug, Clone, PartialEq)]
pub struct Inferred {
    /// 槽位 id（A 档必填；B/C 为 None）。
    pub slot: Option<&'static str>,
    /// 归一化目标空间版本（元契约必填字段）。
    pub slot_version: u8,
    /// 归一化后的值（A 档）；B/C 保留原文。
    pub value: String,
    /// 档位。
    pub grade: Grade,
    /// 可回溯依据（给客户看的理由）。
    pub why: String,
    /// 该行疑似属于哪个型号（有型号样单元格时填）。
    pub model_hint: Option<String>,
}

#[inline]
fn grade_of(slot: Option<&'static str>, ambiguous: bool) -> Grade {
    match (slot, ambiguous) {
        (Some(_), false) => Grade::Auto,
        _ => Grade::Manual,
    }
}

/// 参数名别名 → 槽位。**只收能落到现有 `slot-registry.yaml` 的写法**，
/// 认不出的写法一律走 B（转人工），不许硬猜。
const ALIASES: [(&str, &str); 22] = [
    ("千兆电口", "copper_gige_ports"),
    ("ge电口", "copper_gige_ports"),
    ("万兆光口", "fiber_10g_ports"),
    ("10g光口", "fiber_10g_ports"),
    ("电口", "copper_ports"),
    ("以太网口", "copper_ports"),
    ("网口", "copper_ports"),
    ("rj45", "copper_ports"),
    ("光口", "fiber_ports"),
    ("光纤口", "fiber_ports"),
    ("sfp", "fiber_ports"),
    ("poe端口数", "poe_in_ports"),
    ("poe口数", "poe_in_ports"),
    ("poe供电功率", "poe_budget_w"),
    ("poe功率", "poe_budget_w"),
    ("带机量", "client_capacity"),
    ("终端数", "client_capacity"),
    ("交换容量", "switch_capacity_gbps"),
    ("背板带宽", "switch_capacity_gbps"),
    ("包转发率", "forwarding_mpps"),
    ("转发率", "forwarding_mpps"),
    ("无线速率", "wifi_rate_mbps"),
];

/// 值里抽「数字 + 单位」，并按槽位语义换算。
/// - 端口类：只看整数；
/// - 容量类：`68.2Tbps` → 68200（Gbps）、`51200Mpps` → 51200；
/// - 瓦数：`30W` → 30。
fn parse_value(slot: &str, raw: &str) -> Option<String> {
    let t = raw.trim();
    let num_start = t.find(|c: char| c.is_ascii_digit())?;
    let mut end = num_start;
    let b: Vec<char> = t.chars().collect();
    // 数字段（含小数点）
    let mut i = 0usize;
    let mut seen = 0usize;
    for (k, c) in b.iter().enumerate() {
        if c.is_ascii_digit() {
            i = k;
            seen = k;
            break;
        }
    }
    if seen == 0 && !b.get(0).is_some_and(|c| c.is_ascii_digit()) {
        return None;
    }
    let _ = num_start;
    let mut j = i;
    while j < b.len() && (b[j].is_ascii_digit() || b[j] == '.') {
        j += 1;
    }
    end = j;
    let num: f64 = b[i..end].iter().collect::<String>().parse().ok()?;
    let unit: String = b[end..].iter().take(10).collect::<String>().to_lowercase();

    match slot {
        s if s.ends_with("_ports") => {
            if num < 0.0 || num.fract() != 0.0 {
                return None;
            }
            Some(format!("{}", num as i64))
        }
        "switch_capacity_gbps" => {
            if unit.contains("tbps") {
                Some(format!("{}", (num * 1000.0).round() as i64))
            } else if unit.contains("gbps") || unit.contains("gb") {
                Some(format!("{}", num.round() as i64))
            } else {
                None
            }
        }
        "forwarding_mpps" => {
            if unit.contains("mpps") || unit.contains("mpps") {
                Some(format!("{}", num.round() as i64))
            } else {
                None
            }
        }
        "poe_budget_w" | "power_max_w" => {
            if unit.contains('w') {
                Some(format!("{}", num.round() as i64))
            } else {
                None
            }
        }
        "wifi_rate_mbps" => {
            if unit.contains("gbps") {
                Some(format!("{}", (num * 1000.0).round() as i64))
            } else if unit.contains("mbps") || unit.contains('m') {
                Some(format!("{}", num.round() as i64))
            } else {
                None
            }
        }
        "client_capacity" => Some(format!("{}", num.round() as i64)),
        _ => Some(format!("{}", num.round() as i64)),
    }
}

/// 参数名命中别名表（大小写不敏感、去空白）。
fn alias_slot(name: &str) -> Vec<&'static str> {
    let n = name.replace(' ', "").to_lowercase();
    let mut hits: Vec<&'static str> = Vec::new();
    for (alias, slot) in ALIASES {
        if n.contains(alias) && !hits.contains(&slot) {
            hits.push(slot);
        }
    }
    hits
}

/// 型号样单元格：含设备词、或大写字母 + 数字的组合（`S5735-L24T4S`）。
fn looks_like_model(cell: &str) -> bool {
    let c = cell.trim();
    if c.is_empty() || c.len() > 40 {
        return false;
    }
    if ["交换机", "路由器", "网关", "防火墙", "AP", "OLT", "面板"].iter().any(|w| c.contains(w)) {
        return true;
    }
    let has_upper = c.chars().any(|x| x.is_ascii_uppercase());
    let has_digit = c.chars().any(|x| x.is_ascii_digit());
    has_upper && has_digit && !c.chars().any(|x| x.is_whitespace())
}

/// 无头表反推：输入是逐行单元格，输出每行一条推断结论。
///
/// 只切「参数名所在格」与「值所在格」，**归属不来自列位置**：
/// 参数名必须命中别名表（A/多候选 B），否则有数字也判 B 转人工。
pub fn infer_headerless(rows: &[Vec<String>]) -> Vec<Inferred> {
    let mut out: Vec<Inferred> = Vec::new();
    let mut any_signal = false;
    for row in rows {
        let cells: Vec<&str> = row.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
        if cells.len() < 2 {
            continue;
        }
        any_signal = true;
        let model_hint = cells.iter().find(|c| looks_like_model(*c)).map(|s| s.to_string());
        // 参数名与值：找「命中别名的格」，值取它右边最近的、能抽到数字的格（找不到就取本行其它数字格）。
        let mut emitted = false;
        for (i, cell) in cells.iter().enumerate() {
            let hits = alias_slot(cell);
            if hits.is_empty() {
                continue;
            }
            let value_cell = cells[i + 1..].iter().find(|c| c.chars().any(|x| x.is_ascii_digit()));
            let Some(v) = value_cell else { continue };
            if hits.len() > 1 {
                out.push(Inferred {
                    slot: None,
                    slot_version: 1,
                    value: (*v).to_string(),
                    grade: Grade::Manual,
                    why: format!("参数名「{cell}」同时命中多个槽位（{}），需人工确认", hits.join(" / ")),
                    model_hint: model_hint.clone(),
                });
                emitted = true;
                continue;
            }
            let slot = hits[0];
            match parse_value(slot, *v) {
                Some(norm) => out.push(Inferred {
                    slot: Some(slot),
                    slot_version: 1,
                    value: norm,
                    grade: grade_of(Some(slot), false),
                    why: format!("参数名「{cell}」命中别名 → `{slot}`；值「{}」落在该槽取值域", v.trim()),
                    model_hint: model_hint.clone(),
                }),
                None => out.push(Inferred {
                    slot: None,
                    slot_version: 1,
                    value: (*v).to_string(),
                    grade: Grade::Manual,
                    why: format!("参数名认得出（`{slot}`），但值「{}」的单位/形态不符合该槽取值域，转人工", v.trim()),
                    model_hint: model_hint.clone(),
                }),
            }
            emitted = true;
        }
        if !emitted {
            // 有数字但认不出参数名 —— B 档（存疑转人工），不是拒答。
            let has_num = cells.iter().any(|c| c.chars().any(|x| x.is_ascii_digit()));
            out.push(Inferred {
                slot: None,
                slot_version: 1,
                value: cells.last().copied().unwrap_or("").to_string(),
                grade: Grade::Manual,
                why: if has_num {
                    "这一行有数值，但没有可识别的参数名（别名表 0 命中）——转人工，不猜列义".to_string()
                } else {
                    "这一行没有数值也没有参数名——不构成参数表行".to_string()
                },
                model_hint,
            });
        }
    }
    if !any_signal {
        return vec![Inferred {
            slot: None,
            slot_version: 1,
            value: String::new(),
            grade: Grade::Refuse,
            why: format!("整表没有任何「参数名 + 值」结构，无法归槽（{NO_HEAD_TABLE}）"),
            model_hint: None,
        }];
    }
    out
}

/// 把「布尔式」参数名（`是否PoE`）折成布尔线索。值只认三种确定写法，
/// 其它（`支持 / 可选 / 视型号`）返回 `None`——不猜，交人工。
pub fn maybe_bool(name: &str, value: &str) -> Option<bool> {
    let n = name.to_lowercase().replace(' ', "");
    if !n.contains("poe") {
        return None;
    }
    match value.trim() {
        v if ["支持", "是", "有", "yes", "true", "1"].iter().any(|w| v.eq_ignore_ascii_case(w)) => Some(true),
        v if ["不支持", "否", "无", "no", "false", "0"].iter().any(|w| v.eq_ignore_ascii_case(w)) => Some(false),
        _ => None,
    }
}
