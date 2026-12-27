//! 无头参数表反推归槽（M3-3a，plans/022；D-629）。
//!
//! 客户经常直接丢一张**没有表头**的参数表（或 OCR 出来的单元格流）：第一列是型号、
//! 中间是参数名、最后一列是值；也有两列的「参数 | 值」。这类表**必须能解析**，
//! 不是一律拒答——用户 2026-12-14 当场纠正了旧口径（原 AGENTS M3 验收写「拒绝无头表格并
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
const ALIASES: [(&str, &str); 25] = [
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
    ("光口速率", "uplink_speed"),
    ("端口速率", "uplink_speed"),
    ("上联速率", "uplink_speed"),
];

/// 值里抽「数字 + 单位」，并按槽位语义换算。
/// - 端口类：只看整数；
/// - 容量类：`68.2Tbps` → 68200（Gbps）、`51200Mpps` → 51200；
/// - 瓦数：`30W` → 30。
fn parse_value(slot: &str, raw: &str) -> Option<String> {
    if crate::selected_constraints::is_selected(slot) {
        return crate::selected_constraints::parse_value(slot, raw);
    }
    let t = raw.trim();
    let num_start = t.find(|c: char| c.is_ascii_digit())?;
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
    let end = j;
    let num: f64 = b[i..end].iter().collect::<String>().parse().ok()?;
    let unit: String = b[end..].iter().take(10).collect::<String>().to_lowercase();

    match slot {
        s if s.ends_with("_ports") => {
            if num < 0.0 || num.fract() != 0.0 || num > 4096.0 {
                return None;
            }
            // 端口是「计数」，值域只认整数 + 可选计数单位；`1000M` / `10/100/1000M` / `10GbE`
            // 是速率不是口数（T28 round 494 P2-494-2 的实测反例）。
            let rest: String = b[end..].iter().collect();
            let rest = rest.trim().to_lowercase();
            // 允许「计数单位 + 可选介质词」：`24` / `24口` / `4个` / `4个SFP` / `24个电口`。
            // 只要介质词是口/端口类，仍是计数；出现速率词、字母型号（GbE）才拒。
            let body = rest.strip_prefix('个').or_else(|| rest.strip_prefix('口')).unwrap_or(&rest);
            let body = body.trim();
            let ok_body = body.is_empty()
                || body == "端口"
                || body == "sfp"
                || body == "电口"
                || body == "光口"
                || body == "网口"
                || body == "以太网口"
                || body == "rj45";
            if !ok_body {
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
    // 「光口速率 / 端口速率 / 光口带宽」说的是速率不是口数：端口类别名遇到这类后缀必须让位，
    // 否则 `光口速率 | 10G` 会被算成 10 个光口（T28 round 494 P2-494-2）。
    let rate_word = n.contains("速率") || n.contains("带宽") || n.contains("speed");
    for (alias, slot) in ALIASES {
        if rate_word && slot.ends_with("_ports") {
            continue;
        }
        if n.contains(alias) && !hits.contains(&slot) {
            hits.push(slot);
        }
    }
    // D-900 修正（R-30 P0-1）：既有 ALIASES 优先；选定参数只在既有未命中时按**整格精确名称**兜底，
    // 防止「最大整机带终端数 / 无线速率 / 千兆SFP / 电源功率」等被包含式误抢或误伤。
    if hits.is_empty() {
        if let Some(slot) = crate::selected_constraints::slot_for_param_name(&n) {
            return vec![slot];
        }
    }
    hits
}

/// round 591：「24个千兆电口」这类格**自己就带值**，不是「参数名 | 值」两格结构。
/// 原来它会被当成参数名、拿右边最近数字（常常是数量栏的 16）当值，
/// 于是冒出一条「同时命中多个槽位，需人工确认」的假待办——描述其实由 infer_from_desc 抽得好好的。
/// 判据：数字串后面紧跟「口 / 个 / 台 / 瓦」，就算自带值；`10G光口` 这种速率开头的不算。
fn carries_own_value(cell: &str) -> bool {
    let cs: Vec<char> = cell.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        if cs[i].is_ascii_digit() {
            let mut j = i;
            while j < cs.len() && cs[j].is_ascii_digit() {
                j += 1;
            }
            if j < cs.len() && matches!(cs[j], '口' | '个' | '台' | '瓦' | 'W' | 'w') {
                return true;
            }
            i = j;
        } else {
            i += 1;
        }
    }
    false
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
        // 长格（>20 字）是「项目特征」式描述句，交给 infer_from_desc 单独抽，
        // 不在这里当参数名/值配对——否则一句话会被当成「同时命中多个槽位」的假待办。
        let cells: Vec<&str> = row
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty() && s.chars().count() <= 20)
            .collect();
        if cells.len() < 2 {
            continue;
        }
        // 表头行 / 纯文字行（既没数字、别名也 0 命中）不算「参数表信号」，
        // 也不许当 B 档塞人工队列——否则带表头的表会先冒出一堆假待办。
        let has_num = cells.iter().any(|c| c.chars().any(|x| x.is_ascii_digit()));
        let has_alias = cells.iter().any(|c| !alias_slot(*c).is_empty());
        if !has_num && !has_alias {
            continue;
        }
        any_signal = true;
        let model_hint = cells.iter().find(|c| looks_like_model(*c)).map(|s| s.to_string());
        // 参数名与值：找「命中别名的格」，值取它右边最近的、能抽到数字的格（找不到就取本行其它数字格）。
        let mut emitted = false;
        let mut skipped_own = false;
        let mut skipped_model = false;
        for (i, cell) in cells.iter().enumerate() {
            let hits = alias_slot(cell);
            if hits.is_empty() {
                continue;
            }
            // round 593：整格是型号（`SW-24G4SFP`）时，里面带的 `SFP` 只是型号子串，
            // 不是「SFP 口数」参数名。原来会拿右边的数量（10）当光口数，
            // 硬约束变成「≥10 个光口」，客户 10 台普通交换机被逼成万兆机型。
            // 判据：纯 ASCII、够长、别名只是其中一段 → 当型号跳过；整格就是别名（`SFP`）仍照常认。
            let ascii_only = !cell.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c));
            if ascii_only && cell.chars().count() > 6 && hits.iter().any(|s| s.ends_with("_ports")) {
                skipped_model = true;
                continue;
            }
            // round 591：自带值的格（`24个千兆电口`）不走「参数名 | 值」配对，
            // 否则会拿数量栏当口数，冒一条假的「同时命中多槽」待办。
            if carries_own_value(cell) {
                skipped_own = true;
                continue;
            }
            // D-900：选定的官网布尔参数（IPTV / 4G / VLAN 等）值就是「支持 / 不支持」，没有数字；
            // 这类槽位只要下一格能被 parse_value 识别，就照样配对，不因「没数字」被丢进待人工。
            let value_cell = cells[i + 1..].iter().find(|c| {
                c.chars().any(|x| x.is_ascii_digit())
                    || (hits.len() == 1
                        && crate::selected_constraints::is_selected(hits[0])
                        && crate::selected_constraints::parse_value(hits[0], c).is_some())
            });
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
        if !emitted && skipped_own {
            // round 591：这一行的参数格是自带值的描述（`24个千兆电口`），由描述通道抽；
            // 不能在这里再报「没有可识别的参数名」，那是同一行自己打自己。
            continue;
        }
        if !emitted {
            // 有数字但认不出参数名 —— B 档（存疑转人工），不是拒答。
            // round 593：只写了型号（`SW-24G4SFP`）的行，别报「没有可识别的参数名」——
            // 参数确实没给，不是读不出来。话说清楚，客户才知道要补的是口数。
            // 只认真型号（有字母+数字、无中文）；名称里带「交换机」不算型号，否则会写成
            // 「只给了型号「接入交换机」」这种鬼话。
            let model_only = cells
                .iter()
                .find(|c| {
                    let has_cjk = c.chars().any(|x| ('\u{4e00}'..='\u{9fff}').contains(&x));
                    looks_like_model(c) && !has_cjk && c.chars().any(|x| x.is_ascii_digit())
                })
                .copied();
            let why = match model_only {
                Some(m) => format!(
                    "这一行只给了型号「{m}」，没写端口/规格参数——按型号建层，选型没有硬约束，建议补口数"
                ),
                None => "这一行有数值，但没有可识别的参数名（别名表 0 命中）——转人工，不猜列义".to_string(),
            };
            out.push(Inferred {
                slot: None,
                slot_version: 1,
                value: cells.last().copied().unwrap_or("").to_string(),
                grade: Grade::Manual,
                why,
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


// -------------------------------------------------------- 「项目特征」长文本 → 槽位
//
// 真实工程量清单里参数不在「参数名 | 值」这种竖表里，而是塞在一格长中文里：
// 「二层网管交换机，交换容量336Gbps，包转发率78Mpps，24口10/100/1000Mbps自适应电口交换机，
//  固化4个SFP千兆光口…」。这一节只做**就近**抽取：数值必须紧跟在指标名后面、
// 单位对得上才落 A 档；对不上就什么都不出（宁可漏，不许猜）。

/// 在 `text` 里找关键字后最近的一个数字，返回 `(数值, 数字结束位置)`。
fn number_after(text: &str, kw: &str, win: usize) -> Option<(f64, usize)> {
    let start = text.find(kw)? + kw.len();
    let tail = &text[start..];
    let mut begin: Option<usize> = None;
    let mut stray = 0usize;
    for (i, c) in tail.char_indices().take(win) {
        if c.is_ascii_digit() {
            begin = Some(i);
            break;
        }
        if !"最大为约≥≤>=:：".contains(c) {
            stray += 1;
            if stray > 4 {
                return None;
            }
        }
    }
    let b = begin?;
    let mut end = b;
    let mut seen_dot = false;
    for c in tail[b..].chars() {
        if c.is_ascii_digit() || (!seen_dot && c == '.') {
            seen_dot |= c == '.';
            end += c.len_utf8();
        } else {
            break;
        }
    }
    let num: f64 = tail[b..end].trim_end_matches('.').parse().ok()?;
    Some((num, start + end))
}

/// 数值后面必须出现的单位（允许几个同义写法）。
fn unit_follows(text: &str, at: usize, units: &[&str]) -> bool {
    let tail: String = text[at..].chars().take(8).collect();
    units.iter().any(|u| tail.contains(u))
}

#[allow(clippy::too_many_arguments)]
fn push_slot<'a>(
    out: &mut Vec<Inferred>,
    text: &str,
    kw: &str,
    units: &[&str],
    scale: f64,
    slot: &'static str,
    model: Option<&'a str>,
) {
    let Some((num, end)) = number_after(text, kw, 12) else { return };
    if !unit_follows(text, end, units) {
        return;
    }
    // 单位自带量级：`68.2Tbps` 必须落 68200 Gbps（与 `parse_value` 同口径），
    // 否则同一句话在两条通道差 1000 倍（T28 round 494 P2-494-1）。
    let tail: String = text[end..].chars().take(8).collect::<String>().to_lowercase();
    let unit_scale = if tail.contains("tbps") { 1000.0 } else { 1.0 };
    let v = num * scale * unit_scale;
    let v = if (v - v.round()).abs() < 1e-9 {
        format!("{}", v.round() as i64)
    } else {
        format!("{:.1}", v)
    };
    out.push(Inferred {
        slot: Some(slot),
        slot_version: 1,
        value: v,
        grade: Grade::Auto,
        why: format!("「{kw}」后紧接数值并带单位，直接归槽"),
        model_hint: model.map(|s| s.to_string()),
    });
}

/// 端口类：`N 口/个 …（电口|光口|SFP|RJ45）` 的「数字 + 量词 + 介质」就近匹配。
/// 名称里「N口」的 N（取第一个数字段，允许 `24口`、`18 口`、`24口(非POE)`）。
/// 只给「名称栏当参数读」那条路用：口径由调用方把住（必须是整机、且名字里没有介质词）。
fn bare_port_count(name: &str) -> Option<i64> {
    let chars: Vec<char> = name.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let b = i;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        let raw: String = chars[b..i].iter().collect();
        let Ok(n) = raw.parse::<i64>() else { continue };
        // 数字后允许一个空格再跟「口」；D-251 的「8+2口 / 24+2口」取第一个数
        let mut j = i;
        while j < chars.len() && chars[j] == ' ' {
            j += 1;
        }
        if j < chars.len() && chars[j] == '+' {
            let mut k = j + 1;
            while k < chars.len() && chars[k] == ' ' {
                k += 1;
            }
            while k < chars.len() && chars[k].is_ascii_digit() {
                k += 1;
            }
            while k < chars.len() && chars[k] == ' ' {
                k += 1;
            }
            if k < chars.len() && chars[k] == '口' {
                return Some(n);
            }
            continue;
        }
        if j < chars.len() && chars[j] == '口' {
            return Some(n);
        }
    }
    None
}

/// 无线制式（Wi-Fi 4/5/6/7）→ 4/5/6/7。round 539（D-676）。
///
/// 真实清单的写法五花八门：`支持Wi-Fi 6 协议`、`802.11ax双频四流WIFI6`、
/// `支持802.11a/b/g/n/ac Wave2`。一律按**最高**制式取——兼容列表是往下兼容，不是上限；
/// 把「Wi-Fi 6，兼容 802.11a/b/g/n」读成 4 会白白淘汰对的机器。
/// 只认得出 ≥4 的档；`802.11a/b/g`（Wi-Fi 3 及更早）不认，返回 None 不臆造档位。
pub fn wifi_standard_in(text: &str) -> Option<u8> {
    let low = text.to_lowercase();
    // 去掉空白再找：「Wi-Fi 6」「Wi - Fi 6」「WiFi6」都得认（真实清单三种写法都有）
    let compact: String = low.chars().filter(|c| !c.is_whitespace()).collect();
    let chars: Vec<char> = compact.chars().collect();
    let mut best: Option<u8> = None;
    let mut bump = |n: u8| {
        if best.is_none_or(|b| n > b) {
            best = Some(n);
        }
    };
    for pat in ["wi-fi", "wifi"] {
        let p: Vec<char> = pat.chars().collect();
        let mut i = 0usize;
        while i + p.len() < chars.len() {
            if chars[i..i + p.len()] == p[..] {
                let n = chars[i + p.len()];
                if ('4'..='7').contains(&n) {
                    bump(n as u8 - b'0');
                }
            }
            i += 1;
        }
    }
    // IEEE 代号：`802.11ax` / `802.11a/b/g/n/ac` 这类斜杠串一起处理——
    // 从每个 `802.11` 起，取到下一个非 [ASCII 字母数字 / . ] 为止的**词**，再看词尾是什么。
    // 逐个代号配子串会漏「/ac」写法（`802.11a/b/g/n/ac` 里根本没有 `802.11ac`）。
    for (idx, _) in low.match_indices("802.11") {
        let tail: String = low[idx + 6..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '/' || *c == '.')
            .collect();
        let n = if tail.contains("be") {
            Some(7u8)
        } else if tail.contains("ax") {
            Some(6)
        } else if tail.contains("ac") {
            Some(5)
        } else if tail.ends_with('n') {
            Some(4)
        } else {
            None
        };
        if let Some(n) = n {
            bump(n);
        }
    }
    best
}

/// 匹配「370W功率」这种数字在前、功率在后的 PoE 功率简写。
fn number_before_poe_watt(text: &str) -> Option<(i64, usize)> {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        let num: i64 = chars[start..i].iter().collect::<String>().parse().ok()?;
        if i >= chars.len() || (chars[i] != 'W' && chars[i] != 'w') {
            continue;
        }
        let tail: String = chars[i + 1..].iter().take(6).collect();
        if tail.contains("功率") || tail.contains("动率") || tail.contains("PoE") || tail.contains("POE") {
            return Some((num, i));
        }
    }
    None
}

fn push_ports(out: &mut Vec<Inferred>, text: &str, model: Option<&str>) {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let b = i;
        while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
            i += 1;
        }
        let raw: String = chars[b..i].iter().collect();
        let Ok(n) = raw.trim_end_matches('.').parse::<i64>() else { continue };
        // D-251：`24+2口` / `8+2口` 第一个数是下联口数，第二个数是上联口数；
        // 原来的循环会把第二个数误抽成 copper_ports=2（案例9 实测）。
        let mut j = i;
        while j < chars.len() && chars[j].is_whitespace() {
            j += 1;
        }
        if j < chars.len() && chars[j] == '+' {
            let mut k = j + 1;
            while k < chars.len() && chars[k].is_whitespace() {
                k += 1;
            }
            let s = k;
            while k < chars.len() && (chars[k].is_ascii_digit() || chars[k] == '.') {
                k += 1;
            }
            if k > s {
                i = k;
            }
        }
        // round 524：真实清单写「24 个千兆电口」「8 个万兆光口」——数字与量词之间有空格，
        // 原来要求量词紧贴数字，这类行整条抽不到口数（案例1 实测）。跳过空白再判量词。
        let mut q = i;
        while q < chars.len() && chars[q].is_whitespace() {
            q += 1;
        }
        // 紧凑写法（截图/清单常见）：`4SFP`、`24千兆电口`——数字后没有「口/个」量词。
        if q < chars.len() && chars[q] != '口' && chars[q] != '个' {
            let tail: String = chars[q..].iter().take(8).collect();
            let (slot, consumed) = if tail.starts_with("SFP") || tail.starts_with("sfp") {
                ("fiber_ports", q + 3)
            } else if tail.starts_with("千兆电口") || tail.starts_with("千兆电接口") {
                ("copper_ports", q + 4)
            } else if tail.starts_with("千兆光口") || tail.starts_with("千兆光接口") {
                ("fiber_ports", q + 4)
            } else if tail.starts_with("万兆电口") || tail.starts_with("万兆电接口") {
                ("copper_ports", q + 4)
            } else if tail.starts_with("万兆光口") || tail.starts_with("万兆光接口") {
                ("fiber_10g_ports", q + 4)
            } else if tail.starts_with("电口") || tail.starts_with("电接口") {
                ("copper_ports", q + 2)
            } else {
                continue;
            };
            out.push(Inferred {
                slot: Some(slot),
                slot_version: 1,
                value: format!("{n}"),
                grade: Grade::Auto,
                why: "「数字+介质词」紧凑写法，就近归槽".to_string(),
                model_hint: model.map(|s| s.to_string()),
            });
            i = consumed.min(chars.len());
            continue;
        }
        if q >= chars.len() {
            continue;
        }
        let i = q;
        // 拿「量词后到标点为止」那一段判介质：真实写法是「24个10/100/1000BASE-T电口」，
        // 中间隔了 10 个字符的速率串，固定窗口会切掉介质词。
        let mut end = i + 1;
        while end < chars.len() && end < i + 25 && !"，,。；;、+＋".contains(chars[end]) {
            end += 1;
        }
        let tail: String = chars[i + 1..end].iter().collect();
        // round 536：`4个Combo电接口` 与 `16个千兆电接口` 本是两种物理口，原来都归 copper_ports
        // 撞成一个槽两个值，白让人判一次。Combo / 复用口单独立槽（千兆进 combo_ports、万兆进
        // combo_10g_ports），两个槽都已登记在 slot-registry。
        let combo = tail.contains("Combo") || tail.contains("combo") || tail.contains("复用");
        let slot = if combo {
            if tail.contains("万兆") { "combo_10g_ports" } else { "combo_ports" }
        } else if tail.contains("万兆") && tail.contains('光') {
            "fiber_10g_ports"
        } else if tail.contains("光口") || tail.contains("光接口") || tail.contains("SFP") || tail.contains("光纤") {
            "fiber_ports"
        } else if tail.contains("电口")
            || tail.contains("电接口")
            || tail.contains("Combo")
            || tail.contains("以太网口")
            || tail.contains("RJ45")
            || tail.contains("网口")
        {
            "copper_ports"
        } else {
            continue;
        };
        out.push(Inferred {
            slot: Some(slot),
            slot_version: 1,
            value: format!("{n}"),
            grade: Grade::Auto,
            why: "「数字+口/个」后接介质词，就近归槽".to_string(),
            model_hint: model.map(|s| s.to_string()),
        });
    }
}

/// 交换机规格里的「N 口以上 / N 口及以上」：端口下限。
fn port_at_least_in(text: &str) -> Option<i64> {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let b = i;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        let n: i64 = chars[b..i].iter().collect::<String>().parse().ok()?;
        let mut j = i;
        while j < chars.len() && chars[j].is_whitespace() {
            j += 1;
        }
        if j >= chars.len() || chars[j] != '口' {
            continue;
        }
        j += 1;
        while j < chars.len() && chars[j].is_whitespace() {
            j += 1;
        }
        let tail: String = chars[j..].iter().take(3).collect();
        if tail.starts_with("以上") || tail.starts_with("及以上") || tail.starts_with("或以上") {
            return Some(n);
        }
    }
    None
}

/// 一格长中文（项目特征列）→ 若干槽位。只认「指标名 + 数值 + 单位」紧邻的情形。
/// 判断一段规格里是否正向提到某个英文/中英混排能力词。
/// 要求英文词边界，且前面 8 个字符内没有「不支持 / 不具备 / 没有 / 无」，
/// 避免把「不支持 LACP」误读成要求支持 LACP。
fn positive_feature_keyword(text: &str, keyword: &str) -> bool {
    let low = text.to_lowercase();
    let kw = keyword.to_lowercase();
    let mut start = 0;
    while let Some(rel) = low[start..].find(&kw) {
        let abs = start + rel;
        let end = abs + kw.len();
        let left_ok = kw.chars().next().is_none_or(|c| !c.is_ascii_alphanumeric())
            || abs == 0
            || !low[..abs].chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric());
        let right_ok = kw.chars().last().is_none_or(|c| !c.is_ascii_alphanumeric())
            || end == low.len()
            || !low[end..].chars().next().is_some_and(|c| c.is_ascii_alphanumeric());
        let before: String = low[..abs].chars().rev().take(8).collect::<Vec<_>>().into_iter().rev().collect();
        let negated = before.contains("不支持")
            || before.contains("不具备")
            || before.contains("没有")
            || before.ends_with('无');
        if left_ok && right_ok && !negated {
            return true;
        }
        start = end;
    }
    false
}

pub fn infer_from_desc(text: &str, model: Option<&str>) -> Vec<Inferred> {
    let mut out: Vec<Inferred> = Vec::new();
    push_slot(&mut out, text, "交换容量", &["Gbps", "Tbps"], 1.0, "switch_capacity_gbps", model);
    push_slot(&mut out, text, "背板带宽", &["Gbps", "Tbps"], 1.0, "switch_capacity_gbps", model);
    push_slot(&mut out, text, "包转发率", &["Mpps"], 1.0, "forwarding_mpps", model);
    push_slot(&mut out, text, "整机最大PoE输出", &["W"], 1.0, "poe_budget_w", model);
    push_slot(&mut out, text, "整机最大PoE输出功率", &["W"], 1.0, "poe_budget_w", model);
    push_slot(&mut out, text, "整机PoE最大输出功率", &["W"], 1.0, "poe_budget_w", model);
    push_slot(&mut out, text, "整机PoE最大功率", &["W"], 1.0, "poe_budget_w", model);
    push_slot(&mut out, text, "PoE最大输出功率", &["W"], 1.0, "poe_budget_w", model);
    push_slot(&mut out, text, "整机最大PoE功率", &["W"], 1.0, "poe_budget_w", model);
    push_slot(&mut out, text, "最大PoE功率", &["W"], 1.0, "poe_budget_w", model);
    push_slot(&mut out, text, "整机PoE功率", &["W"], 1.0, "poe_budget_w", model);
    push_slot(&mut out, text, "PoE输出", &["W"], 1.0, "poe_budget_w", model);
    push_slot(&mut out, text, "PoE供电功率", &["W"], 1.0, "poe_budget_w", model);
    // 清单/截图简写「370W功率/网管交换机」：只有名称或本格明确带 PoE 时才按 PoE 供电功率读，
    // 避免把普通整机功耗误当 PoE 预算。
    let poe_ctx = text.to_lowercase().contains("poe")
        || model.is_some_and(|m| m.to_lowercase().contains("poe"));
    if poe_ctx {
        if let Some((num, _)) = number_before_poe_watt(text) {
            out.push(Inferred {
                slot: Some("poe_budget_w"),
                slot_version: 1,
                value: format!("{num}"),
                grade: Grade::Auto,
                why: "PoE 语境下「数字+W+功率」按整机 PoE 供电功率归槽".to_string(),
                model_hint: model.map(|s| s.to_string()),
            });
        }
    }
    push_slot(&mut out, text, "终端带机量", &["台", "个"], 1.0, "client_capacity", model);
    push_slot(&mut out, text, "带机量", &["台", "个"], 1.0, "client_capacity", model);
    push_slot(&mut out, text, "无线速率", &["Mbps"], 1.0, "wifi_rate_mbps", model);
    // round 539：先按制式识别（它不依赖「指标名+数字+单位」那种句式），再走端口
    if let Some(std) = wifi_standard_in(text) {
        out.push(Inferred {
            slot: Some("wifi_standard"),
            slot_version: 1,
            value: std.to_string(),
            grade: Grade::Auto,
            why: format!("描述里写了 Wi-Fi {} 制式（含兼容写法，取最高档）", std),
            model_hint: model.map(|s| s.to_string()),
        });
    }
    // 规格里直接写「2.5G路由器 / 2.5G网关」：至少要有 1 个 2.5G 电口。
    let low = text.to_lowercase();
    if low.contains("2.5g路由器") || low.contains("2.5g网关") {
        out.push(Inferred {
            slot: Some("copper_2_5g_ports"),
            slot_version: 1,
            value: "1".to_string(),
            grade: Grade::Auto,
            why: "规格写了 2.5G 路由器/网关，按至少 1 个 2.5G 电口建硬约束".to_string(),
            model_hint: model.map(|s| s.to_string()),
        });
    }
    // 截图/规格里的「8 口以上 2.5G Managed Switch」：没有「电口/光口」介质词，
    // 但对象明确是交换机；按端口下限建硬约束，2.5G 再补 2.5G 电口门槛。
    let switch_ctx = low.contains("交换机")
        || low.contains("switch")
        || model.is_some_and(|m| m.contains("交换机") || m.to_lowercase().contains("switch"));
    if switch_ctx {
        if let Some(n) = port_at_least_in(text) {
            out.push(Inferred {
                slot: Some("copper_ports"),
                slot_version: 1,
                value: format!("{n}"),
                grade: Grade::Auto,
                why: format!("交换机规格写了「{n} 口以上」，按至少 {n} 个电口建硬约束"),
                model_hint: model.map(|s| s.to_string()),
            });
            if low.contains("2.5g") {
                out.push(Inferred {
                    slot: Some("copper_2_5g_ports"),
                    slot_version: 1,
                    value: format!("{n}"),
                    grade: Grade::Auto,
                    why: format!("交换机规格同时写了 2.5G 和「{n} 口以上」，按至少 {n} 个 2.5G 电口建硬约束"),
                    model_hint: model.map(|s| s.to_string()),
                });
            }
        }
    }
    // D-897：交换机的 VLAN / Port VLAN / Trunk / LACP / DHCP Snooping / STP / RSTP
    // 都是官网直读能力槽。客户或截图规格明确写「支持」时转成硬约束，交给 match 淘汰不支持/缺证据机型，
    // 避免只按端口与 2.5G 挑出最便宜但不满足全部功能的机型。
    if switch_ctx {
        let feature_checks: [(&str, &[&str], &str); 7] = [
            ("ieee8021q_vlan", &["802.1q vlan", "802.1q"], "IEEE 802.1Q VLAN"),
            ("port_vlan", &["port vlan", "端口vlan", "接口支持配置vlan", "lan口支持配置vlan"], "Port VLAN"),
            ("trunk", &["trunk"], "Trunk"),
            ("lacp", &["lacp"], "LACP 链路聚合"),
            ("dhcp_snooping", &["dhcp snooping"], "DHCP Snooping"),
            ("stp", &["stp"], "STP 生成树"),
            ("rstp", &["rstp"], "RSTP 快速生成树"),
        ];
        for (slot, keywords, label) in feature_checks {
            if keywords.iter().any(|k| positive_feature_keyword(text, k)) {
                out.push(Inferred {
                    slot: Some(slot),
                    slot_version: 1,
                    value: "1".to_string(),
                    grade: Grade::Auto,
                    why: format!("交换机规格明确写了支持 {label}，按官网能力槽建硬约束"),
                    model_hint: model.map(|s| s.to_string()),
                });
            }
        }
    }
    push_ports(&mut out, text, model);
    // 同一 (槽位, 值) 只留第一条，避免一句话里重复描述翻倍
    let mut seen: Vec<String> = Vec::new();
    out.retain(|x| {
        let k = format!("{:?}:{}", x.slot, x.value);
        if seen.contains(&k) {
            false
        } else {
            seen.push(k);
            true
        }
    });
    out
}


/// 库外物料：库里**不经营**的品类（线材、管材、空调、强弱电施工、软件与调试…）。
///
/// round 520（M3 真实清单）：这些行原来一律落成「长描述里没抽到可识别的指标——转人工」，
/// 于是 案例1 一次塞给人工 68 条、案例5 32 条，全是「双绞线缆 / 配管 / 出入口系统调试」这种
/// 永远抽不出网络参数的项——人工队列被淹，真正的缺口反而看不见。
/// 它们不是「参数没读出来」，是**本来就不该按设备读**：按「另需采购」单列即可。
/// 词表刻意窄：只收与网络设备无关的品类（`面板`/`模块`/`电源`/`授权` 这些库里有的不动）。
fn out_of_scope_material(name: &str) -> bool {
    // 词表是**绊线**不是证明：命中即判「库外物料」；没命中的仍按原路转人工（不猜它的品类）。
    const KEYS: [&str; 50] = [
        "双绞线", "网线", "网络线", "光缆", "跳线", "配管", "桥架", "线槽", "穿管", "开槽",
        "空调", "新风", "排风", "消防", "灭火", "软件", "调试", "安装", "施工", "辅材",
        "接地", "防雷", "理线", "机柜",
        // 案例1 实测补的 15 类：信息插座 / 语音模块 / 尾纤 / 配线 / 配线架 / 分纤箱 / 弱电箱 /
        // 光纤测试 / 铠装光缆 / UTP·CAT6 线材 / 插箱·台架（案例5）。
        "信息插座", "插座", "语音模块", "尾纤", "配线", "分纤箱", "弱电箱", "光纤测试",
        "铠装", "UTP", "CAT6", "CAT5", "插箱", "台架",
        // 案例1 的弱电系统（视频监控 / 门禁 / 广播 / 智能照明）——同样不是本产品库经营的品类。
        "NVR", "读卡器", "LCD", "屏幕", "功放", "解码器", "视频分析", "模块箱", "开关模块",
        "对讲", "道闸", "报警",
    ];
    KEYS.iter().any(|k| name.contains(k))
        || name.contains("摄像机")
        || name.contains("摄像头")
}

/// 结构件 / 安装配件（round 547，T28 P2-544-2）。
///
/// `交换机支架`、`AP 底座`、`立杆抱箍` 这类名字里带品类词，`device_class_of` 会判成设备，
/// 于是一行「交换机支架 个 12」被配成 **12 台交换机**（T28 实测小计 4188）。
/// 清单里这类行不少，判据优先于「有没有口」：
/// 词尾命中结构件表，且单位不是「台」（单位写成台的多半真是设备，宁可留给人工）。
/// round 582：表格里的「同上」省略写法。只认这几种，`—` / 空单元格不当同上
/// （那两种在清单里常常表示「无此项」，按上一行展开会把不需要的型号配出去）。
/// round 590：清单里的「合计 / 小计 / 税金」和重复表头不是要买的东西。
/// 以前它们被归成「名称看不出是网络设备」进「另需采购」，客户会以为还要去别家买台「合计」；
/// 页脚行还常带合计数，混进选型就会被当成一台设备。判据只认**整格就是**这些词/以其开头。
fn is_summary_or_header(name: &str) -> bool {
    let n = name.trim();
    const HEADER: [&str; 14] = [
        "名称", "品名", "设备名称", "项目名称", "清单项目名称", "货物名称", "序号", "单位", "数量", "单价", "合价", "金额", "总价", "备注",
    ];
    if HEADER.contains(&n) {
        return true;
    }
    const SUMMARY: [&str; 9] = [
        "合计", "小计", "总计", "总价", "税金", "含税", "不含税", "价税合计", "其中",
    ];
    SUMMARY.iter().any(|k| n == *k || n.starts_with(k))
}

fn is_ditto(cell: &str) -> bool {
    matches!(
        cell.trim().trim_matches(|c: char| c == '。' || c == '.' || c == ' '),
        "同上" | "同上型号" | "同上设备" | "同上规格" | "同" | "〃" | "″"
    )
}

fn is_part_row(name: &str, unit: Option<&str>) -> bool {
    const TAILS: [&str; 10] = [
        "支架", "底座", "立杆", "抱箍", "托盘", "导轨", "护罩", "挂架", "卡箍", "扣板",
    ];
    let hit = TAILS.iter().any(|t| name.ends_with(t) || name.contains(t));
    if !hit {
        return false;
    }
    // 单位写「台」的多半真是设备；「套」要排除机柜那类成套件（机柜不在结构件表里，这里再兜一层）
    if unit == Some("台") {
        return false;
    }
    if unit == Some("套") && name.contains("机柜") {
        return false;
    }
    true
}

/// 这行像不像网络设备（round 544，T28 P2-539-1）。
///
/// 只看名称里有没有品类词，**不猜型号、不看参数**。用途是把人工队列收紧到
/// 「本该是网络设备、但参数读不出来」：`电控锁`/`开门按钮`/`双门控制器`/`发卡器`/
/// `一卡通卡片`/`流媒体服务器`/`视频综合管理服务器`/`系统电源`/`数据采集器`/`远程抄表`
/// 这类按名字就不是网络设备，也不是线材（进不了库外词表），抽不出交换容量是**正常的**；
/// 它们各占一条「转人工」只会把真正的 7 条缺口（无线AP/路由器/AC/广播/网关…）淹掉。
/// 名称里带「口」（`12口`）一律算网络设备——清单常用纯口数当设备名。
fn looks_like_network_device(name: &str) -> bool {
    const KEYS: &[&str] = &[
        "交换机", "路由", "网关", "防火墙", "无线", "AP", "OLT", "ONU", "光猫",
        "面板", "摄像头", "摄像机", "网桥", "收发器", "光模块", "网管", "集线器",
        "上网行为", "PoE",
        "AC控制器", "无线控制器", "网络控制器",
        // 宁可多留几条人工队列，也别把网络设备静默丢进「另行采购」：
        // `多链路负载设备` / `网络音频管理器` 这类名字里没有标准品类词的，留着让人看一眼。
        "网络", "负载", "广播", "音频",
    ];
    name.contains('口') || KEYS.iter().any(|k| name.contains(k))
}

/// 表头里「名称/型号」所在列（用于把长描述归到某个设备名下）。
fn name_column(rows: &[Vec<String>]) -> Option<usize> {
    for r in rows.iter().take(10) {
        for (i, c) in r.iter().enumerate() {
            let c = c.trim();
            // 清单表头常写「清单项目名称」——含「名称」就是名称列，不能因为带「清单」整列跳过；
            // 真正要排除的是编码/序号/汇总类列，否则 RD04.1 这种编码会被当成设备名。
            if c.chars().count() > 12 || c.contains("汇总") || c.contains("编码") || c.contains("序号") {
                continue;
            }
            if c.contains("项目名称") || c.contains("设备名称") || c.contains("名称") || c.contains("型号") {
                return Some(i);
            }
        }
    }
    // 无表头截图：选出「短且像设备名」最集中的一列（归属靠内容模式，不靠列序号）。
    let max_col = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut best: Option<(usize, usize)> = None;
    for i in 0..max_col {
        let score = rows
            .iter()
            .filter_map(|r| r.get(i).map(|s| s.trim()))
            .filter(|c| {
                !c.is_empty()
                    && c.chars().count() <= 20
                    && (device_class_of(c).is_some() || looks_like_model(c) || looks_like_network_device(c))
            })
            .count();
        if score > 0 && best.is_none_or(|(_, s)| score > s) {
            best = Some((i, score));
        }
    }
    best.map(|(i, _)| i)
}

/// 长描述格通道：每行取最长的、>20 字的格，用 `infer_from_desc` 就近抽槽位。
/// 一个都没抽到时报 B（「长描述里没抽到可识别指标」），不静默吞掉。
pub fn desc_rows(rows: &[Vec<String>]) -> Vec<Inferred> {
    let name_col = name_column(rows);
    let mut out: Vec<Inferred> = Vec::new();
    for row in rows {
        let name = name_col
            .and_then(|i| row.get(i))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let Some(desc) = row
            .iter()
            .map(|s| s.trim())
            .filter(|s| s.chars().count() > 20)
            .max_by_key(|s| s.chars().count())
        else {
            continue;
        };
        // round 520：库外物料（线材/管材/空调/施工调试…）不按设备读，也就不该进人工队列。
        if name.as_deref().is_some_and(out_of_scope_material) {
            continue;
        }
        let got = infer_from_desc(desc, name.as_deref());
        if got.is_empty() {
            out.push(Inferred {
                slot: None,
                slot_version: 1,
                value: desc.chars().take(40).collect(),
                grade: Grade::Manual,
                why: "长描述里没抽到可识别的指标（交换容量/包转发率/口数/PoE 功率都没对上）——转人工".to_string(),
                model_hint: name.clone(),
            });
        } else {
            out.extend(got);
        }
    }
    out
}


/// 型号/条目名里的「N口」（`24口接入层交换机POE` → 24）。
fn label_ports(label: &str) -> Option<i64> {
    let chars: Vec<char> = label.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let b = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            if i < chars.len() && (chars[i] == '口' || chars[i] == '个') {
                let n: String = chars[b..i].iter().collect();
                return n.parse().ok();
            }
            continue;
        }
        i += 1;
    }
    None
}


/// 清单网格里「数量」列的下标（合同数量 / 工程量 / 数量）。
fn qty_column(rows: &[Vec<String>]) -> Option<usize> {
    for r in rows.iter().take(10) {
        for (i, c) in r.iter().enumerate() {
            let c = c.trim();
            // 只认短表头格：标题行（「工程量清单勘误汇总表…」）也含「工程量」，
            // 但它不是列名，按它定位会把数量读到编码列。
            if c.chars().count() > 8 || c.contains("清单") || c.contains("汇总") {
                continue;
            }
            if c.contains("合同数量") || c.contains("工程量") || c.contains("数量") {
                return Some(i);
            }
        }
    }
    // 无表头截图（例如从表格中间截的几行）：不按列序号猜，只认「单位格（台/个/套…）
    // 右边紧邻一个纯数字格」这种值模式，且至少两行一致（只有一行时也允许，但必须有单位）。
    let mut best: Option<(usize, usize)> = None;
    let max_col = rows.iter().map(Vec::len).max().unwrap_or(0);
    for i in 0..max_col.saturating_sub(1) {
        let mut hits = 0usize;
        let mut seen = 0usize;
        for r in rows {
            let Some(unit) = r.get(i).map(|s| s.trim()) else { continue };
            let Some(qty) = r.get(i + 1).map(|s| s.trim()) else { continue };
            if unit.is_empty() && qty.is_empty() {
                continue;
            }
            seen += 1;
            if is_unit_token(unit) && qty_value(qty).is_some() {
                hits += 1;
            }
        }
        let need = if seen >= 3 { 2 } else { 1 };
        if hits >= need && best.is_none_or(|(_, h)| hits > h) {
            best = Some((i + 1, hits));
        }
    }
    best.map(|(col, _)| col)
}

/// 数量格：`5.00` → `5`，`12` → `12`；带非数字尾巴一律不认（宁可空着，不猜）。
fn qty_value(cell: &str) -> Option<String> {
    // round 534：空单元格经 `trim_end_matches` 后仍是空串，而 `"".chars().all(..)` 恒为真（空真），
    // 于是「没有数量」被读成 `Some("")`——既有「数量 空」这种鬼话，也让分部标题判据永远不成立。
    if cell.trim().is_empty() {
        return None;
    }
    // round 592：原来无条件 `trim_end_matches(['.', '0'])`，把「10」读成「1」、「100」读成「1」——
    // 整十/整百的台数全被腰斩（10 台交换机配成 1 台），而且不出声。
    // 只允许去掉**小数尾巴**的 0：`5.00` → `5`，`10` 仍是 `10`。
    let raw = cell.trim();
    let t = match raw.split_once('.') {
        Some((int_part, frac)) => {
            let frac2 = frac.trim_end_matches('0');
            if frac2.is_empty() {
                int_part
            } else {
                &raw[..int_part.len() + 1 + frac2.len()]
            }
        }
        None => raw,
    };
    let t = if t.is_empty() { raw } else { t };
    if !t.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(t.to_string())
}

// ---------------------------------------------------------------- Markdown 表格 → 行

/// 一张表：逐行单元格（已去掉 Markdown 的竖线与对齐行）。
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub rows: Vec<Vec<String>>,
}

/// 修正本地 OCR 在中文设备清单里常见的固定错字（只改明确的词形错认，不猜业务值）。
fn normalize_ocr_cell(s: &str) -> String {
    let mut t = s.trim().replace('\u{00a0}', " ");
    for (bad, good) in [
        ("控刳器", "控制器"),
        ("控製器", "控制器"),
        ("交換机", "交换机"),
        ("交換機", "交换机"),
        ("交換器", "交换机"),
        ("交换機", "交换机"),
        ("交換", "交换"),
        ("支援", "支持"),
        ("鏈路", "链路"),
        ("網路", "网络"),
        ("網管", "网管"),
        ("埠", "口"),
        ("交浜机", "交换机"),
        ("交关机", "交换机"),
        ("落由器", "路由器"),
        ("动率", "功率"),
        ("動率", "功率"),
        ("分率", "功率"),
        ("FSP", "SFP"),
    ] {
        t = t.replace(bad, good);
    }
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 把 OCR 的「7 POE交换机/AP」这种合并了序号列的文字拆回两格（只认 1~3 位序号 + 空白）。
fn split_leading_index(o: &crate::ocr::OcrObservation) -> Vec<crate::ocr::OcrObservation> {
    let text = o.text.trim();
    let chars: Vec<char> = text.chars().collect();
    let mut n = 0usize;
    while n < chars.len() && chars[n].is_ascii_digit() && n < 3 {
        n += 1;
    }
    if n == 0 || n >= chars.len() || !chars[n].is_whitespace() {
        return vec![o.clone()];
    }
    let rest: String = chars[n..].iter().collect::<String>().trim().to_string();
    if rest.is_empty() {
        return vec![o.clone()];
    }
    let total = chars.len() as f32;
    let prefix_ratio = n as f32 / total;
    let idx_text: String = chars[..n].iter().collect();
    vec![
        crate::ocr::OcrObservation {
            left: o.left,
            top: o.top,
            width: (o.width * prefix_ratio).max(1.0),
            height: o.height,
            confidence: o.confidence,
            text: idx_text,
        },
        crate::ocr::OcrObservation {
            left: o.left + o.width * prefix_ratio,
            top: o.top,
            width: (o.width * (1.0 - prefix_ratio)).max(1.0),
            height: o.height,
            confidence: o.confidence,
            text: rest,
        },
    ]
}

/// 处理「左侧一个合并单元格设备名 + 右侧多行规格」的单行截图表。
///
/// 例如 `管理型交換器 | 8埠以上 2.5G Managed Switch / 支援 VLAN / 支援 Trunk …`：
/// 左列只有一个短设备名（垂直居中），右列多行文字在同一列；普通按行聚类会把
/// 左列和右列拆成互不重叠的单格行，最后整张表被丢弃。这里只在几何与内容都很窄
/// 的条件下合并为一行，避免把设备照片 / 拓扑图 / 单列文字误当表格。
fn reconstruct_ocr_merged_label_row(
    items: &[crate::ocr::OcrObservation],
    median_h: f32,
) -> Option<Table> {
    let label = items.iter().min_by(|a, b| a.left.total_cmp(&b.left))?;
    if items.iter().filter(|o| (o.left - label.left).abs() <= median_h).count() != 1 {
        return None;
    }
    let label_text = label.text.trim();
    if label_text.is_empty() || label_text.chars().count() > 20 {
        return None;
    }
    if device_class_of(label_text).is_none() && !looks_like_network_device(label_text) {
        return None;
    }
    let label_right = label.left + label.width.max(1.0);
    let right: Vec<&crate::ocr::OcrObservation> = items
        .iter()
        .filter(|o| !std::ptr::eq(*o, label))
        .collect();
    if right.len() < 3 {
        return None;
    }
    // 右侧各行必须都在设备名右边，并且基本落在同一列（允许首行换行/Bullet 缩进差一点）。
    let min_left = right.iter().map(|o| o.left).fold(f32::INFINITY, f32::min);
    let max_left = right.iter().map(|o| o.left).fold(f32::NEG_INFINITY, f32::max);
    if right.iter().any(|o| o.left < label_right - 2.0) || max_left - min_left > median_h * 4.0 {
        return None;
    }
    let col_tol = (median_h * 0.5).max(8.0);
    let aligned = right
        .iter()
        .map(|o| right.iter().filter(|p| (p.left - o.left).abs() <= col_tol).count())
        .max()
        .unwrap_or(0);
    if aligned < 3 {
        return None;
    }
    let min_top = right.iter().map(|o| o.top).fold(f32::INFINITY, f32::min);
    let max_bottom = right.iter().map(|o| o.top + o.height.max(1.0)).fold(f32::NEG_INFINITY, f32::max);
    let label_center = label.top + label.height.max(1.0) / 2.0;
    if max_bottom - min_top < median_h * 4.0
        || label_center < min_top + (max_bottom - min_top) * 0.1
        || label_center > max_bottom - (max_bottom - min_top) * 0.1
    {
        return None;
    }
    let mut right_sorted = right;
    right_sorted.sort_by(|a, b| a.top.total_cmp(&b.top).then(a.left.total_cmp(&b.left)));
    let detail = right_sorted
        .iter()
        .map(|o| o.text.trim())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if detail.is_empty() {
        return None;
    }
    // 内容侧再卡一层：规格里至少要有数字或常见网络参数词，防止把照片说明文字配成表。
    let low = detail.to_lowercase();
    if !detail.chars().any(|c| c.is_ascii_digit())
        && !["支持", "vlan", "switch", "managed", "poe", "端口", "口"]
            .iter()
            .any(|k| low.contains(k))
    {
        return None;
    }
    Some(Table { rows: vec![vec![label_text.to_string(), detail]] })
}

/// 从本地 OCR 文字框按「行（上下坐标）+ 列（左右起点聚类）」重建简单网格表。
/// 只有至少 2 行 × 2 列、且出现网络设备词时才返回 `Some`；单列文字/照片/拓扑图返回 `None`。
pub fn reconstruct_ocr_table(
    obs: &[crate::ocr::OcrObservation],
) -> Option<Table> {
    let mut items: Vec<crate::ocr::OcrObservation> = Vec::new();
    for o in obs {
        let mut norm = o.clone();
        norm.text = normalize_ocr_cell(&o.text);
        if norm.text.is_empty() {
            continue;
        }
        items.extend(split_leading_index(&norm));
    }
    if items.len() < 4 {
        return None;
    }
    let mut heights: Vec<f32> = items.iter().map(|o| o.height.max(1.0)).collect();
    heights.sort_by(f32::total_cmp);
    let median_h = heights[heights.len() / 2];
    let row_tol = (median_h * 0.65).max(6.0);

    if let Some(table) = reconstruct_ocr_merged_label_row(&items, median_h) {
        return Some(table);
    }

    items.sort_by(|a, b| a.top.total_cmp(&b.top).then(a.left.total_cmp(&b.left)));
    let mut rows_obs: Vec<Vec<crate::ocr::OcrObservation>> = Vec::new();
    let mut row_centers: Vec<f32> = Vec::new();
    for it in items {
        let cy = it.top + it.height.max(1.0) / 2.0;
        if let Some((last_row, last_center)) = rows_obs.last_mut().zip(row_centers.last_mut()) {
            if (cy - *last_center).abs() <= row_tol {
                let n = last_row.len() as f32;
                *last_center = (*last_center * n + cy) / (n + 1.0);
                last_row.push(it);
                continue;
            }
        }
        row_centers.push(cy);
        rows_obs.push(vec![it]);
    }
    if rows_obs.len() < 2 {
        return None;
    }

    let mut lefts: Vec<f32> = rows_obs.iter().flatten().map(|o| o.left).collect();
    lefts.sort_by(f32::total_cmp);
    let col_tol = (median_h * 0.5).max(8.0);
    let mut anchors: Vec<f32> = Vec::new();
    for x in lefts {
        if let Some(last) = anchors.last_mut() {
            if (x - *last).abs() <= col_tol {
                *last = (*last + x) / 2.0;
                continue;
            }
        }
        anchors.push(x);
    }
    if anchors.len() < 2 || anchors.len() > 12 {
        return None;
    }

    let ncol = anchors.len();
    let mut grid: Vec<Vec<String>> = Vec::new();
    for row in rows_obs {
        let mut cells = vec![String::new(); ncol];
        for o in row {
            let idx = anchors
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| {
                    (o.left - **a).abs().total_cmp(&(o.left - **b).abs())
                })
                .map(|(i, _)| i)?;
            if !cells[idx].is_empty() {
                cells[idx].push(' ');
            }
            cells[idx].push_str(o.text.trim());
        }
        if cells.iter().filter(|c| !c.trim().is_empty()).count() >= 2 {
            grid.push(cells);
        }
    }
    if grid.len() < 2 || grid.iter().any(|r| r.len() < 2) {
        return None;
    }
    let has_device = grid.iter().flatten().any(|c| {
        device_class_of(c).is_some() || looks_like_network_device(c) || looks_like_model(c)
    });
    if !has_device {
        return None;
    }
    Some(Table { rows: grid })
}

/// 从 AnyDoc 产出的 GFM Markdown 里切表格。
///
/// 只认 `|` 打头的行；`|---|---|` 这类分隔行丢掉。表格之间以非 `|` 行断开。
/// 空单元格保留成空串（不吞），否则「型号 | 空 | 24」会错位成两列。
pub fn markdown_tables(md: &str) -> Vec<Table> {
    let mut out: Vec<Table> = Vec::new();
    let mut cur: Vec<Vec<String>> = Vec::new();
    for line in md.lines() {
        let t = line.trim();
        if !t.starts_with('|') {
            if !cur.is_empty() {
                out.push(Table { rows: std::mem::take(&mut cur) });
            }
            continue;
        }
        // 去掉首尾竖线后按 `|` 切
        let inner = t.trim_matches('|');
        let cells: Vec<String> = inner.split('|').map(|c| c.trim().to_string()).collect();
        // 对齐分隔行：全是 --- / :--- / ---:
        let is_sep = cells.iter().all(|c| {
            let c = c.trim();
            !c.is_empty() && c.chars().all(|x| x == '-' || x == ':')
        });
        if is_sep {
            continue;
        }
        cur.push(cells);
    }
    if !cur.is_empty() {
        out.push(Table { rows: cur });
    }
    out
}

/// 一个型号下面归到的槽位（A 档）与待人工确认项（B 档）。
#[derive(Debug, Clone, PartialEq)]
pub struct ModelDraft {
    /// 型号线索；没有型号列时是 `None`（汇总里写成「未标注型号」）。
    pub model: Option<String>,
    /// 清单网格里的数量（`5.00` → `5`）；参数表没有数量列时为 `None`。
    pub qty: Option<String>,
    /// `(slot, 归一值)`。
    pub slots: Vec<(String, String)>,
    /// B 档待确认（理由原样带出，客户能复核）。
    pub unresolved: Vec<String>,
    /// 这一行的「项目特征描述」原文（round 555）。品类判定要看它：
    /// 工程项目清单常把真实设备写在特征里（名称列写「路由器」、特征写「名称:无线网络(AP)」）。
    pub desc: Option<String>,
    /// 这一行所有单元格文本（含短特征格），只供网管/工业等线索判定使用，
    /// 不替代 desc 的规格合并口径（D-344 / D-346）。
    pub feature_text: Option<String>,
}

/// 清单里明确写出的光模块行（名称 + 数量 + 单模/多模）。
/// 光模块是库内可报价的子件，不能因为“名称判不出整机品类”就丢进另需采购。
#[derive(Debug, Clone, PartialEq)]
pub struct ExplicitModule {
    pub ten_gig: bool,
    pub multimode: bool,
    pub qty: u32,
    pub label: String,
}

/// 整份文档的反推结果。
#[derive(Debug, Clone, PartialEq)]
pub struct DocDemand {
    pub models: Vec<ModelDraft>,
    /// 给结果页/日志的总账（含 C 档拒答码与 B 档计数）。
    pub notes: Vec<String>,
    /// 是否整份文档没有任何可归槽依据（C 档）。
    pub refused: bool,
    /// 库外物料行名（D-657）：不进选型，但要能带进方案页「另需采购」，整行去重。
    pub out_of_scope: Vec<String>,
    /// 清单明确写出的光模块（按清单数量配，不按交换机光口数推定）。
    pub explicit_modules: Vec<ExplicitModule>,
}

/// 一行是不是清单明确写出的通用光模块（千兆/万兆，单模/多模），并从名称/特征里读出速率与介质。
/// 排除 OLT/ONU 的分光模块，那些属于全光系统专用件。
fn explicit_optical_module(
    name: &str,
    desc: Option<&str>,
    qty: Option<u32>,
) -> Option<ExplicitModule> {
    if !name.contains("光模块")
        || ["分光", "OLT", "ONU"].iter().any(|k| name.contains(k))
    {
        return None;
    }
    let text = format!("{} {}", name, desc.unwrap_or(""));
    let ten_gig = if text.contains("万兆") || text.contains("10G") || text.contains("SFP+") {
        true
    } else if text.contains("千兆") || text.contains("GE") || text.contains("SFP") {
        false
    } else {
        return None;
    };
    if ["25G", "40G", "100G"].iter().any(|k| text.contains(k)) {
        return None;
    }
    let qty = qty.filter(|n| *n > 0)?;
    let multimode = text.contains("多模")
        || text.contains("850nm")
        || text.to_ascii_uppercase().contains("MM");
    Some(ExplicitModule {
        ten_gig,
        multimode,
        qty,
        label: name.to_string(),
    })
}

/// 表格 → 需求草稿。**按型号分组，不按列位置归槽**（归属来自 `infer_headerless`）。
pub fn tables_to_demand(tables: &[Table]) -> DocDemand {
    let mut models: Vec<ModelDraft> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut refused_tables = 0usize;
    let mut b_count = 0usize;
    let mut oos_rows: Vec<String> = Vec::new();
    let mut explicit_modules: Vec<ExplicitModule> = Vec::new();
    // round 544：按名称就不是网络设备的行（电控锁/发卡器/流媒体服务器…）——单列，不占人工队列。
    let mut nonnet_rows: Vec<String> = Vec::new();
    // round 547：结构件/安装配件（交换机支架、AP 底座…）——不进选型，单列。
    let mut part_rows: Vec<String> = Vec::new();
    // round 557：电话交换设备（程控交换机）——名字带「交换机」但不是数据网设备。
    let mut telephony_rows: Vec<String> = Vec::new();
    let mut conflict = 0usize;
    let mut section_rows = 0usize;
    // round 562（T28 P2-554-1）：同名同量、连规格也一模一样的行，台数要相加并出声。
    let mut same_spec_rows: Vec<String> = Vec::new();
    // round 562：`models[i].qty` 会被「合计」改写，不能再当合并键——另存建层时的台数。
    // 否则同一行第二个槽位就拿改写后的 10 去比原来的 5，比不中又新建一层（实测拆成三层）。
    let mut model_qty_key: Vec<Option<String>> = Vec::new();

    for tb in tables {
        let grid = is_bom_grid(&tb.rows);
        let name_col = name_column(&tb.rows);
        let qty_col = qty_column(&tb.rows);
        let mut any_slot = false;
        // round 582：「同上」行——第二行名字写「同上」时，原来既没有名字也没有台数，
        // 整行直接消失（或被当分部标题跳过），客户写了 12 行只配出 1 行。
        let mut last_label: Option<String> = None;
        let mut last_qty: Option<String> = None;
        let mut ditto_rows: usize = 0;

        for row in &tb.rows {
            let cells: Vec<&str> = row.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
            if cells.len() < 2 {
                continue;
            }
            // 名称：清单网格取「名称列」那一格；其它表沿用型号样单元格的识别。
            let mut row_qty = qty_col.and_then(|i| row.get(i)).and_then(|c| qty_value(c));
            let mut label = name_col
                .and_then(|i| row.get(i))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .or_else(|| cells.iter().find(|c| looks_like_model(*c)).map(|s| s.to_string()));
            // round 582：`同上` / `〃` 只继承**上一行**（不跨表、不猜更上面的）；
            // 名字写同上、台数自己写了 → 只继承名字；台数写同上 → 只继承台数。
            if label.as_deref().is_some_and(is_ditto) {
                label = last_label.clone();
                if row_qty.is_none() {
                    row_qty = last_qty.clone();
                }
                ditto_rows += 1;
            } else if qty_col
                .and_then(|i| row.get(i))
                .is_some_and(|c| is_ditto(c))
            {
                row_qty = last_qty.clone();
                ditto_rows += 1;
            }
            // round 583：Excel 合并单元格——名称只写在第一行，续行的名称格是空字符串。
            // 这种行和「同上」是一个意思：原来名字为空 → 整行丢掉（清单网格里尤其常见）。
            // 只在**有名称列**（表头认得出）且本行还带着数量或特征时才继承，避免把分段空行也配出去。
            if label.is_none() && grid {
                // 名称列认出来就看名称格，认不出（无表头清单）就看行首格——合并单元格两种都会留空。
                let name_idx = name_col.unwrap_or(0);
                let blank_name = row
                    .get(name_idx)
                    .map(|c| c.trim().is_empty())
                    .unwrap_or(true);
                let has_content = row_qty.is_some() || cells.len() >= 3;
                if blank_name && has_content && last_label.is_some() {
                    label = last_label.clone();
                    if row_qty.is_none() {
                        row_qty = last_qty.clone();
                    }
                    ditto_rows += 1;
                }
            }

            // round 590：合计/小计/税金/重复表头不进选型，也不进「另需采购」——
            // 它们不是物料，列进去等于让客户去别家买一台「合计」。
            if label.as_deref().is_some_and(is_summary_or_header) {
                continue;
            }
            let short: Vec<&str> = cells.iter().copied().filter(|c| c.chars().count() <= 20).collect();
            let long = cells
                .iter()
                .copied()
                .filter(|c| c.chars().count() > 20 || c.contains("路由器") || c.contains("网关"))
                .max_by_key(|c| c.chars().count());
            // round 570：安全设备的授权年限常写在「项目特征」长格里（`3年IPS、AV、URL特征库升级授权license`），
            // 名称列只写「防火墙」。原来这句在解析层就丢了——BOM 里按 1 年配，第二年就停更。
            // 这里把年限并进层名，配授权时按它走（`requested_license_years` 读层名）。
            if let (Some(lbl), Some(desc)) = (label.as_deref(), long) {
                if is_security_label(lbl) {
                    if let Some(y) = license_years_in_text(desc) {
                        label = Some(format!("{lbl}（含{y}年特征库授权）"));
                    }
                }
            }

            // round 571：特征格里写「堆叠」也不能静默——库里没有堆叠参数，台数仍按独立设备配，
            // 但总账里要说清楚，客户才知道型号要自己去确认。
            if let (Some(lbl), Some(desc)) = (label.as_deref(), long) {
                if desc.contains("堆叠") && !notes.iter().any(|n| n.contains("堆叠")) {
                    notes.push(format!(
                        "「{lbl}」特征里写了堆叠——已按独立设备配；同型号、同软件版本、堆叠口或堆叠模块请人工确认"
                    ));
                }
            }

            // round 534（用户 2026-12-14 拍板「当分部标题，不配设备」）：
            // 工程量清单的**分部标题行**只写「编码 + 名称」，没有单位、数量、项目特征
            // （案例1 的 `916-10-2 弱电交换机`，下面 -2-1…-2-12 才是设备）。
            // 以前按「只写名字就当要一台」配出去——案例1 白配了一台 1503 元的网关，
            // 客户拿到会问「这台是什么」。判据刻意窄：**只有两格** + 没有数量，才当标题。
            // 表格里金额格常写成 `0`，不算「有内容」，否则这条判据永远不成立（案例1 实测）。
            // round 543（收 T28 P3-534-1）：判据原来硬等号「有内容格 == 2」，于是标题行一旦
            // 在单位栏写了「项 / 个」，多出一格就漏判、回落成「配一台」——而且**不出声**。
            // 现在把纯单位词先从计数里剔掉再数（单位栏写什么不该决定这是不是标题）。
            let meaningful = cells
                .iter()
                .filter(|c| **c != "0" && **c != "0.00" && !is_unit_token(c))
                .count();
            if meaningful == 2 && row_qty.is_none() && is_bom_grid_row(&cells) {
                section_rows += 1;
                continue;
            }
            // round 547（T28 P2-544-2）：结构件/安装配件先拦——`交换机支架 个 12` 不能被配成 12 台交换机。
            // 单位取「个/根/副/套/块/只」那一格；判不出单位就看词尾（宁可当配件，也不按设备报价）。
            let unit_cell = cells
                .iter()
                .find(|c| matches!(**c, "个" | "根" | "副" | "套" | "块" | "只" | "台" | "米" | "m"));
            if let Some(name) = label.as_deref() {
                if is_part_row(name, unit_cell.copied()) {
                    part_rows.push(name.to_string());
                    continue;
                }
                // 客户明确写出的千兆/万兆光模块行：库里有对应光模块 SKU，按清单数量配。
                let qty_num = row_qty
                    .as_deref()
                    .and_then(|q| q.trim().parse::<f64>().ok())
                    .map(|v| v.round() as u32);
                if let Some(m) = explicit_optical_module(name, long, qty_num) {
                    explicit_modules.push(m);
                    continue;
                }
            }
            // round 520：库外物料整行跳过（不进人工队列），最后按一条总账说清「这些要另行采购」。
            if label.as_deref().is_some_and(out_of_scope_material) {
                oos_rows.push(label.clone().unwrap_or_default());
                continue;
            }
            let mut items: Vec<Inferred> = Vec::new();
            // round 517（M3 真实清单）：**名称栏也要当参数读**。
            // 工程量清单的写法是「名称=18口全千兆POE交换机」，口数就写在名字里；
            // 只看「项目特征」那一栏，这类行会被判成「没抽到任何指标」整行转人工
            // （案例2 的 18口/8口 POE 交换机、案例5 的 24口 交换机都是这样丢的）。
            // 名字里的值先放，特征里的值后放——同一槽位以特征为准（与下面「以特征为准」的口径一致）。
            let mut name_items: Vec<Inferred> = Vec::new();
            if let Some(name) = label.as_deref() {
                if name.chars().count() <= 20 {
                    let mut got: Vec<Inferred> = infer_from_desc(name, Some(name))
                        .into_iter()
                        .filter(|x| x.grade == Grade::Auto)
                        .collect();
                    // 清单的命名惯例：「18口全千兆POE交换机」「8口POE交换机」「24口(非POE)」——
                    // 光写「N口」不写介质，指的就是电口；写了光/SFP/万兆才算光。
                    // 只在名字确实是整机（含交换机/路由器/网关）且没出现介质词时才这么读，
                    // 免得把「24口配线架」「4芯光缆」也读成交换机端口。
                    let has_port_slot = got
                        .iter()
                        .any(|x| matches!(x.slot, Some("copper_ports") | Some("fiber_ports")));
                    let media_word = ["光", "SFP", "万兆", "光纤"].iter().any(|k| name.contains(k));
                    let is_box = ["交换机", "路由器", "网关"].iter().any(|k| name.contains(k));
                    if !has_port_slot && !media_word && is_box {
                        if let Some(n) = bare_port_count(name) {
                            got.push(Inferred {
                                slot: Some("copper_ports"),
                                slot_version: 1,
                                value: format!("{n}"),
                                grade: Grade::Auto,
                                why: "名称里的「N口」没写介质，按电口读（清单命名惯例）".to_string(),
                                model_hint: Some(name.to_string()),
                            });
                        }
                    }
                    name_items = got;
                }
            }
            // ① 短格「参数名 → 值」通道
            // round 591：**自带值的短格**（`24个千兆电口，4个千兆光口`）先按描述抽，
            // 否则它只够当「参数名格」，第二个指标（4 个光口）会整条丢掉——案例里光口就是这样消失的。
            let owned: Vec<&str> = short.iter().copied().filter(|c| carries_own_value(c)).collect();
            for seg in &owned {
                let got = infer_from_desc(seg, label.as_deref());
                items.extend(got);
            }
            let has_alias = short.iter().any(|c| !alias_slot(*c).is_empty());
            if has_alias {
                items.extend(infer_headerless(std::slice::from_ref(row)).into_iter().filter(|x| x.grade != Grade::Refuse));
            }
            // ② 长描述通道（项目特征栏）
            if let Some(desc) = long {
                let got = infer_from_desc(desc, label.as_deref());
                // round 517：名称栏已经抽到指标时，就不能再说「长描述里一个指标都没抽到」——
                // 同一行既报「1 项归槽」又报「什么都没抽到」，等于自己打自己。
                if got.is_empty() && !has_alias && items.is_empty() && name_items.is_empty() {
                    items.push(Inferred {
                        slot: None,
                        slot_version: 1,
                        value: desc.chars().take(40).collect(),
                        grade: Grade::Manual,
                        why: "长描述里没抽到可识别的指标（交换容量/包转发率/口数/PoE 功率都没对上）——转人工"
                            .to_string(),
                        model_hint: label.clone(),
                    });
                } else {
                    items.extend(got);
                }
            }
            // ②' 名称栏兜底：只在特征/别名都没给出这个槽位时才用名字里的值——
            // 两边口径不一致时以特征为准，并由上面的「名称写 N 口 / 特征抽到 M 口」出声。
            for ni in name_items {
                if items.iter().any(|x| x.slot == ni.slot) {
                    continue;
                }
                items.push(ni);
            }
            // ③ 都没有：清单网格里的纯编码/数量行不是参数表行，静默跳过；
            //    非网格表才算「有数字没参数名」的 B 档。
            if items.is_empty() && !has_alias && !grid {
                let has_num = cells.iter().any(|c| c.chars().any(|x| x.is_ascii_digit()));
                if has_num {
                    items.push(Inferred {
                        slot: None,
                        slot_version: 1,
                        value: cells.last().copied().unwrap_or("").to_string(),
                        grade: Grade::Manual,
                        why: "这一行有数值，但没有可识别的参数名（别名表 0 命中）——转人工，不猜列义".to_string(),
                        model_hint: label.clone(),
                    });
                }
            }

            // round 583：合并单元格续行自己那一格是空的，参数是从「特征」列读出来的，
            // item.model_hint 于是变成 None——层建出来了却没有型号名（配单时没法按名找料）。
            // 名字已从上一行继承过来，这里给所有缺 hint 的项补上。
            for it in items.iter_mut() {
                if it.model_hint.is_none() {
                    it.model_hint = label.clone();
                }
            }
            // round 544（T28 P2-539-1）：按名称就不是网络设备、而且这行一个网络槽位都没读出来的
            // （`电控锁 12V` / `发卡器 USB 接口` / `流媒体服务器 2U`…），不占人工队列那一条。
            // 判据用「有没有读到槽位」兜底：名字不像设备但写出了 `24 个千兆电口` 的，照旧按设备走。
            // round 547（T28 P2-544-1）：判据从「名字不像网络设备」扩到「连品类都判不出来」。
            // 原来 `上网行为管理 / 多链路负载设备 / 单模万兆光模块 / 出入口控制服务器` 这几行
            // 既进了 `models`（转人工）又进了 `out_of_scope`（另需采购）—— 同一行两处都算，
            // 12 台变 13 条、客户还得在人工队列里读它一遍。判不出品类 → 归「另需采购」，不进 models。
            // round 557：电话交换（程控交换机 / 集团电话）先单独捞出来——它名字里有「交换机」，
            // 上面几条判据都会把它当数据交换机放过去。案例5 因此多出一层「交换机 1 台」。
            let telephony_row = label.as_deref().is_some_and(is_telephony_switch)
                || long.is_some_and(|d| feature_name(d).is_some_and(is_telephony_switch));
            if telephony_row {
                telephony_rows.push(label.clone().unwrap_or_else(|| "电话交换设备".to_string()));
                continue;
            }
            if !items.iter().any(|x| x.slot.is_some()) {
                let no_class = label.as_deref().is_some_and(|n| device_class_of(n).is_none());
                let not_net = label.as_deref().is_some_and(|n| !looks_like_network_device(n));
                if no_class || not_net {
                    nonnet_rows.push(label.clone().unwrap_or_default());
                    continue;
                }
            }
            // round 521：清单里「只有名称和台数、一个参数都没写」的设备行也要成层。
            // `吸顶AP 6 台` 原来在这一步被静默丢掉（items 空、网格表又不进 B 档），
            // 于是整份清单的 AP 全不见了——AP 只要台数就能配（D-488 同一口径）。
            if items.is_empty() {
                if let Some(name) = label.as_deref() {
                    if device_class_of(name).is_some() {
                        // round 554：同名同数量才算同一样；同名**不同数量**是清单里的两行
                        // （工程量清单同一个项目名称常出现多次，规格各不相同）。
                        // round 562（T28 P2-554-1）：同名同量还不够——还要看规格是不是同一件事。
                        // 「接入层交换机」两行各 5 台、特征分别写 24 口 / 48 口，以前按名字+台数
                        // 合并成一层 5 台 24 口，48 口那 5 台连台数带规格一起消失。
                        match models.iter().enumerate().position(|(i, m)| {
                            m.model.as_deref() == Some(name)
                                && model_qty_key[i] == row_qty
                                && spec_key(m.desc.as_deref()) == spec_key(long)
                        }) {
                            Some(i) => {
                                if models[i].qty.is_none() && row_qty.is_some() {
                                    models[i].qty = row_qty.clone();
                                } else if sum_qty(&mut models[i].qty, row_qty.as_deref()) {
                                    same_spec_rows.push(name.to_string());
                                }
                            }
                            None => {
                                models.push(ModelDraft {
                                    model: Some(name.to_string()),
                                    qty: row_qty.clone(),
                                    slots: Vec::new(),
                                    unresolved: Vec::new(),
                                    desc: long.map(str::to_string),
                                    feature_text: Some(cells.join(" ")),
                                });
                                model_qty_key.push(row_qty.clone());
                            }
                        }
                        continue;
                    }
                }
            }
            // 一行有几个槽位就会走几遍下面的合并分支，台数只许加一次（round 562 实测：加了 4 遍）。
            let mut credited: Vec<usize> = Vec::new();
            for item in items {
                any_slot |= item.grade == Grade::Auto;
                let key = item.model_hint.clone();
                // round 554：同上——同名但数量不同就各算一行，别把后一行并进前一行。
                // 案例5 实测：`路由器` 两行（1 台 / 13 台，第二行规格其实是 802.11ax 无线 AP），
                // 按名字合并后只剩 1 台，13 台整段静默消失，连提示都没有。
                // round 562：同上，规格不同的同名同量行各算一层（合并键加规格指纹）。
                let idx = match models.iter().enumerate().position(|(i, m)| {
                    m.model == key && model_qty_key[i] == row_qty && spec_key(m.desc.as_deref()) == spec_key(long)
                }) {
                    Some(i) => {
                        if models[i].qty.is_none() && row_qty.is_some() {
                            models[i].qty = row_qty.clone();
                        } else if !credited.contains(&i) {
                            if let Some(n) = key.clone() {
                                if sum_qty(&mut models[i].qty, row_qty.as_deref()) {
                                    same_spec_rows.push(n);
                                }
                            }
                        }
                        i
                    }
                    None => {
                        models.push(ModelDraft {
                            model: key,
                            qty: row_qty.clone(),
                            slots: Vec::new(),
                            unresolved: Vec::new(),
                            desc: long.map(str::to_string),
                            feature_text: Some(cells.join(" ")),
                        });
                        model_qty_key.push(row_qty.clone());
                        models.len() - 1
                    }
                };
                // 本行已经为这一层记过台数（新建的那一层也算），后面同行的槽位不许再加。
                credited.push(idx);
                match item.grade {
                    Grade::Auto => {
                        let slot = item.slot.expect("A 档必有槽位").to_string();
                        let prev = models[idx]
                            .slots
                            .iter()
                            .find(|(k, _)| *k == slot)
                            .map(|(_, v)| v.clone());
                        if let Some(prev_v) = prev {
                            if prev_v != item.value {
                                // 同一设备同一槽位两个口径：留第一个，第二个报冲突（不静默覆盖）。
                                conflict += 1;
                                let note = format!(
                                    "「{slot}」出现两个取值（{prev_v} / {}），已取前者，后者需人工确认",
                                    item.value
                                );
                                models[idx].unresolved.push(note);
                            }
                        }
                        if models[idx].slots.iter().all(|(k, _)| *k != slot) {
                            if slot == "copper_ports" {
                                if let (Some(named), Ok(found)) =
                                    (models[idx].model.as_deref().and_then(label_ports), item.value.parse::<i64>())
                                {
                                    if named != found {
                                        conflict += 1;
                                        let note = format!(
                                            "名称写「{named}口」，特征里抽到电口 {found} 个——以特征为准，差异需人工确认"
                                        );
                                        models[idx].unresolved.push(note);
                                    }
                                }
                            }
                            models[idx].slots.push((slot, item.value));
                        }
                    }
                    Grade::Manual => {
                        b_count += 1;
                        models[idx].unresolved.push(item.why);
                    }
                    Grade::Refuse => unreachable!("上面已过滤"),
                }
            }
            // 只有真正当成设备行处理过的，才成为下一行「同上」的对象。
            if let Some(l) = label.clone() {
                if !l.trim().is_empty() {
                    last_label = Some(l);
                }
            }
            if row_qty.is_some() {
                last_qty = row_qty.clone();
            }
        }

        if ditto_rows > 0 {
            notes.push(format!(
                "{ditto_rows} 行名字或台数写的是「同上」，已按它上面的那一行展开（名字与台数都继承）；跨分部或跨表不继承，请核对"
            ));
        }

        if !any_slot {
            refused_tables += 1;
        }
    }

    // 全是「有名字没参数」的空壳型号，不算归槽成功（C 档：整份文档无依据）。
    let has_any = models.iter().any(|m| !m.slots.is_empty());
    if !has_any {
        // round 594：原来这句写「无法归槽（拒答）」，可层照样返回、下游照样出价——
        // 10 台只写了型号的接入交换机被挑了最便宜的 8 口机，还给两个价位方案。
        // 拒答就别出价这句话做不到（型号本身是可采购的，安全设备也常只写授权年限），
        // 于是改成实话：参数没读到、按型号名建层、没有硬约束、价格仅供参考。
        if models.is_empty() {
            notes.push(format!("整份文档没有任何「参数名 + 值」结构，无法归槽（{NO_HEAD_TABLE}）"));
            return DocDemand { models, notes, refused: true, out_of_scope: dedup_names(&oos_rows), explicit_modules };
        }
        notes.push(format!(
            "整份文档没读到端口/规格参数（{}）：下面只按名称/型号建层，选型没有硬约束，价格仅供参考——补上口数或规格后可再出一版",
            NO_HEAD_TABLE
        ));
    }
    // round 532（T28 P3-527-1）：这句话以前数的是 `b_count`（只数 Manual 分支），而
    // `models[].unresolved` 另有来源（同槽位冲突、名称/特征口数冲突）也在往里 push——
    // 于是文本说「24 项」、JSON 明细求和 26 条，客户照 24 去核会核出 26。
    // 汇总口径统一为「各型号 unresolved 之和」：一句话一个数，且能逐条对上。
    let _ = b_count;
    if let Some(n) = unresolved_note(&models) {
        notes.push(n);
    }
    if section_rows > 0 {
        notes.push(format!(
            "{section_rows} 行只有编码和名称（分部标题），按分类处理、没配设备——若其中某项真要买，请补上单位与数量后重出"
        ));
    }
    if conflict > 0 {
        notes.push(format!("{conflict} 处同一槽位两个取值，已取前者并留冲突记录"));
    }
    if refused_tables > 0 {
        // round 594：有层的时候不能说「已跳过」——层是按名称建出来的，没跳。
        if has_any || !models.is_empty() {
            notes.push(format!("{refused_tables} 张表没读到任何端口/规格参数（已按名称建层，未跳过；{NO_HEAD_TABLE}）"));
        } else {
            notes.push(format!("{refused_tables} 张表没有任何可归槽依据，已跳过（{NO_HEAD_TABLE}）"));
        }
    }
    if !oos_rows.is_empty() {
        // 去重保序：同一份清单里「双绞线缆」常常出现十几行，逐个列出去只会把屏刷满。
        let mut seen: Vec<&str> = Vec::new();
        for r in &oos_rows {
            if !seen.contains(&r.as_str()) {
                seen.push(r.as_str());
            }
        }
        let preview: Vec<&str> = seen.iter().take(8).copied().collect();
        let more = if seen.len() > preview.len() {
            format!("…等 {} 类", seen.len())
        } else {
            String::new()
        };
        notes.push(format!(
            "另有 {} 行属于库外物料（线材/管材/空调/强弱电施工/软件调试这类，库里不经营）：{}{}——按「另需采购」单列，不需要抽网络参数，也没进人工队列",
            oos_rows.len(),
            preview.join("、"),
            more
        ));
    }
    if !part_rows.is_empty() {
        let mut seen: Vec<&str> = Vec::new();
        for r in &part_rows {
            if !seen.contains(&r.as_str()) {
                seen.push(r.as_str());
            }
        }
        let preview: Vec<&str> = seen.iter().take(8).copied().collect();
        let more = if seen.len() > preview.len() {
            format!("…等 {} 类", seen.len())
        } else {
            String::new()
        };
        notes.push(format!(
            "另有 {} 行是安装配件/结构件（支架、底座、立杆这类）：{}{}——不是设备，没按台数配机器；要买请走辅材",
            part_rows.len(),
            preview.join("、"),
            more
        ));
    }
    if !same_spec_rows.is_empty() {
        let mut seen: Vec<&str> = Vec::new();
        for r in &same_spec_rows {
            if !seen.contains(&r.as_str()) {
                seen.push(r.as_str());
            }
        }
        notes.push(format!(
            "这几样在清单里有多行同名、同台数、同规格（{}）：已按**合计台数**配，不是只算第一行——若本来就是重复登记，请删掉多余行后重出",
            seen.join("、")
        ));
    }
    if !nonnet_rows.is_empty() {
        let mut seen: Vec<&str> = Vec::new();
        for r in &nonnet_rows {
            if !seen.contains(&r.as_str()) {
                seen.push(r.as_str());
            }
        }
        let preview: Vec<&str> = seen.iter().take(8).copied().collect();
        let more = if seen.len() > preview.len() {
            format!("…等 {} 类", seen.len())
        } else {
            String::new()
        };
        notes.push(format!(
            "另有 {} 行按名称看不出是网络设备（不是线材那类库外物料，是弱电/安防/机房配套）：{}{}——没进选型，也没占人工队列；若其中确有要买的设备，补一下品类就行",
            nonnet_rows.len(),
            preview.join("、"),
            more
        ));
    }
    // round 557：电话交换设备单列一句——它名字里有「交换机」，混进「看不出是网络设备」那一句
    // 会让人以为自己写错了名字；实际是这东西本来就不在数据网络设备库里。
    if !telephony_rows.is_empty() {
        let mut seen: Vec<&str> = Vec::new();
        for r in &telephony_rows {
            if !seen.contains(&r.as_str()) {
                seen.push(r.as_str());
            }
        }
        notes.push(format!(
            "另有 {} 行是电话交换设备（{}）：程控交换机/集团电话走的是语音系统，不是数据交换机，库里也没有这一类——没进选型，也没占人工队列；要买请单独走电话系统采购",
            telephony_rows.len(),
            seen.join("、")
        ));
    }
    if !explicit_modules.is_empty() {
        let desc: Vec<String> = explicit_modules
            .iter()
            .map(|m| {
                format!(
                    "{}（{}×{}）",
                    m.label,
                    if m.multimode { "多模" } else { "单模" },
                    m.qty
                )
            })
            .collect();
        notes.push(format!(
            "清单明确写了光模块：{}——已按清单数量配，不按交换机光口数推定",
            desc.join("、")
        ));
    }
    let mut out_of_scope = oos_rows.clone();
    out_of_scope.extend(nonnet_rows.iter().cloned());
    out_of_scope.extend(part_rows.iter().cloned());
    out_of_scope.extend(telephony_rows.iter().cloned());
    DocDemand { models, notes, refused: false, out_of_scope: dedup_names(&out_of_scope), explicit_modules }
}

/// 工程量清单网格：表头同时有「名称/品名」与「数量或单位」列。
/// 这类表的每一行是**一个条目**（名称 + 长特征 + 数量），不是「参数名 | 值」。
/// 一行是不是「工程量清单里的分部标题」：只有「子目编码 + 名称」两格，没有单位/数量/特征。
///
/// round 534（用户 2026-12-14 拍板）：这种行是分类标题，不是设备——案例1 的
/// `916-10-2 弱电交换机` 底下一行台设备都没有，专家成品里它也没有型号。
/// round 543：工程量清单的单位栏可能写「项 / 个 / 台 / 套 / 批…」。
/// 分部标题行只在单位栏写这类词，不该因为多这一格就判成设备行。
fn is_unit_token(c: &str) -> bool {
    const UNITS: [&str; 22] = [
        "项", "个", "台", "套", "批", "组", "条", "只", "根", "块", "张", "座", "间", "处", "点",
        "站", "樘", "米", "m", "mm", "平方米", "m2",
    ];
    let c = c.trim();
    UNITS.iter().any(|u| c.eq_ignore_ascii_case(u))
}

fn is_bom_grid_row(cells: &[&str]) -> bool {
    let Some(code) = cells.first() else { return false };
    !code.is_empty()
        && code.chars().all(|c| c.is_ascii_digit() || c == '-')
        && code.chars().filter(char::is_ascii_digit).count() >= 3
}

pub fn is_bom_grid(rows: &[Vec<String>]) -> bool {
    let mut has_name = false;
    let mut has_qty = false;
    for r in rows.iter().take(10) {
        for c in r.iter() {
            let c = c.trim();
            if c.contains("名称") || c.contains("品名") || c.contains("子目") {
                has_name = true;
            }
            if c.contains("数量") || c == "单位" || c.contains("工程量") {
                has_qty = true;
            }
        }
    }
    has_name && has_qty
}

/// 名称里的裸「N口」（`8口接入层交换机`）——只认 1~3 位数字紧跟「口」，配线架/光缆不是口数，
/// 但这条只用于「与特征比对」，不参与取值，所以不必像 `infer_from_desc` 那样严格排除。
fn bare_port_in_name(name: &str) -> Option<u32> {
    let b: Vec<char> = name.chars().collect();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() {
            let st = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            let n: String = b[st..i].iter().collect();
            if i < b.len() && b[i] == '口' {
                if let Ok(v) = n.parse::<u32>() {
                    if (1..=999).contains(&v) {
                        return Some(v);
                    }
                }
            }
        } else {
            i += 1;
        }
    }
    None
}

/// 同名同量的两行，规格是不是同一件事（round 562，T28 P2-554-1）。
/// 用「项目特征」原文当比较键：空白归一后逐字比，不同就各算一层。
/// 没写特征的行键为空，回到 round 554 的「同名同量即同一样」老行为。
fn spec_key(desc: Option<&str>) -> String {
    desc.map(|d| d.split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default()
}

/// 同名同量同规格的行把台数加起来（round 562）。返回是否真的加了。
fn sum_qty(dst: &mut Option<String>, add: Option<&str>) -> bool {
    let (Some(d), Some(a)) = (dst.clone(), add) else { return false };
    let (Ok(dv), Ok(av)) = (d.parse::<u64>(), a.parse::<u64>()) else { return false };
    *dst = Some((dv + av).to_string());
    true
}

fn dedup_names(rows: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for r in rows {
        let r = r.trim();
        if !r.is_empty() && !out.iter().any(|x| x == r) {
            out.push(r.to_string());
        }
    }
    out
}

/// 行名 → 需求层品类（`plan_network` 用的那一套 class）。
///
/// 顺序有意义：`无线控制器` / `机框` 必须先于 `AP` / `交换机` 判，否则会被更大的词吃掉
/// （`AC控制器` 里没有「AP」，但 `无线AP控制器` 这类写法会被 `AP` 抢走）。
/// 项目特征描述里的「名称：」子字段（`(1)名称:无线网络(AP) (2)规格:…`）。
///
/// round 555：工程量清单里**名称列**写的是清单项目名，真实设备常写在特征第一项里。
/// 案例5 实测：21 行名称「路由器」、特征「名称:无线网络(AP) 规格:802.11ax…」，
/// 按名称判成路由器 → 13 台 AP 被当路由器配，和人工成品（13 台吸顶 AP）差一个品类。
fn feature_name(desc: &str) -> Option<&str> {
    // round 557：全角冒号的写法（`名称：程控交换机`）原来会 panic——`find` 到的是
    // 「名称：」的位置，却按半角「名称:」的长度（7 字节）往后切，正好切进「：」的中间
    // （`start byte index 9 is not a char boundary`）。案例1 一跑就崩，557 才撞到。
    let (marker, i) = if let Some(i) = desc.find("名称:") {
        ("名称:", i)
    } else if let Some(i) = desc.find("名称：") {
        ("名称：", i)
    } else {
        return None;
    };
    let rest = &desc[i + marker.len()..];
    // 截到下一个字段标记为止：`2.` / `（2）` / `(2)` / `;` / `；`。
    // 不能截在任意括号上——`名称:无线网络(AP)` 的括号是名字的一部分，截了就只剩「无线网络」，
    // 品类判不出来（案例5 的 13 台 AP 就是这么漏的）。
    // 也不能一路读到底——`名称:10口全千兆PoE一体化路由器 2.类别:…集成统一网络控制器功能…`
    // 在整段里搜类别词，会先命中「网络控制器」→ 判成 AC（案例2 实测）。
    let bytes = rest.as_bytes();
    let mut end = rest.len();
    for (idx, ch) in rest.char_indices() {
        if idx == 0 {
            continue;
        }
        let prev = rest[..idx].chars().next_back().unwrap_or(' ');
        let field_mark = matches!(ch, ';' | '；')
            || (ch.is_ascii_digit()
                && idx + 1 < rest.len()
                && matches!(bytes[idx + 1] as char, '.' | '．' | '、' | ')' | '）')
                && (prev.is_whitespace() || matches!(prev, '（' | '(' | '、')));
        if field_mark {
            end = idx;
            break;
        }
    }
    // 截点常在字段号前，会把字段号的左括号留下（`无线网络(AP) (`）——收尾时抹掉。
    let v = rest[..end]
        .trim()
        .trim_end_matches(['(', '（', '、', ',', '，', ' '])
        .trim();
    (!v.is_empty()).then_some(v)
}

/// 品类判定：特征里的「名称:」优先，其次名称列。
///
/// 例外：名称列写「AC控制器」、特征/规格明确写「路由器 / 网关」时，
/// 按路由器（gateway）判，不把这类带 AC 管理功能的路由器误当成独立 AC。
/// 例：`AC控制器 | 2.5G路由器ac管理AI多业务AI分析`。
pub fn device_class_of_desc(name: &str, desc: Option<&str>) -> Option<&'static str> {
    if let Some(f) = desc.and_then(feature_name) {
        // 特征说是电话交换，就不许拿名称列的「交换机」二字把它救回 switch——
        // 案例5 那行正是「名称 交换机 / 特征 程控交换机」，两边都含「交换机」。
        if is_telephony_switch(f) {
            return None;
        }
        if let Some(c) = device_class_of(f) {
            return Some(c);
        }
    }
    let by_name = device_class_of(name);
    if by_name == Some("ac") {
        if let Some(desc) = desc {
            if device_class_of(desc) == Some("gateway") {
                return Some("gateway");
            }
        }
    }
    by_name
}

/// 这一行是不是安全设备（防火墙 / 上网行为管理 / UAC）。round 570。
fn is_security_label(s: &str) -> bool {
    ["防火墙", "上网行为管理", "行为管理", "UAC", "入侵防御", "入侵检测"].iter().any(|k| s.contains(k))
}

/// 从一段长描述里认授权年限（`3年IPS、AV、URL特征库升级授权license` → 3）。round 570。
///
/// 要求同一段里既有「N 年」又有授权语境（授权 / 特征库 / IPS / 病毒 / URL / 入侵），
/// 否则像「3 年质保」这种也会被当成授权年限。
fn license_years_in_text(t: &str) -> Option<u32> {
    let licish = ["授权", "特征库", "IPS", "ips", "病毒", "URL", "入侵", "license", "License"]
        .iter()
        .any(|k| t.contains(k));
    if !licish {
        return None;
    }
    let chars: Vec<char> = t.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        if *c != '年' || i == 0 {
            continue;
        }
        let mut j = i;
        let mut num = String::new();
        while j > 0 {
            let p = chars[j - 1];
            let is_digit = p.is_ascii_digit()
                || matches!(p, '一' | '二' | '三' | '四' | '五' | '六' | '七' | '八' | '九');
            if !is_digit || num.chars().count() >= 2 {
                break;
            }
            num.insert(0, p);
            j -= 1;
        }
        let n: u32 = match num.as_str() {
            "一" => 1,
            "二" => 2,
            "三" => 3,
            "四" => 4,
            "五" => 5,
            "六" => 6,
            "七" => 7,
            "八" => 8,
            "九" => 9,
            s => match s.parse() {
                Ok(v) => v,
                Err(_) => continue,
            },
        };
        if (1..=10).contains(&n) {
            return Some(n);
        }
    }
    None
}

/// 电话交换设备（程控交换机 / 集团电话 / 语音交换 / 话务台）**不是**数据交换机。
///
/// round 557（案例5 第 38 行）：名称列写「交换机」、特征写「(1)名称:程控交换机
/// (2)规格:按系统配置，接入通信网络」——`交换机` 这个字把它判成 switch，于是配了一台
/// 数据交换机过去（案例5 多出「交换机 1 台」这一层，人工成品的 BOM 里根本没有它，
/// 那是电话系统，不在网络设备库里）。名字里带「交换机」不等于就是数据网交换机。
pub fn is_telephony_switch(s: &str) -> bool {
    ["程控", "电话交换", "集团电话", "语音交换", "话务", "PBX", "pbx", "电话机"]
        .iter()
        .any(|k| s.contains(k))
}

pub fn device_class_of(name: &str) -> Option<&'static str> {
    if is_telephony_switch(name) {
        return None;
    }
    for (k, c) in [
        ("网络控制器", "ac"),
        ("无线控制器", "ac"),
        ("AC控制器", "ac"),
        // round 547（T28 P1-521-2）：上网行为管理是库内品类（库里有两型整机 + 三个授权 SKU），
        // 类词表里一直没有它，于是这行判不出品类、被当「另需采购」，46221/17465 的机型从来没被选过。
        ("上网行为管理", "uac"),
        ("上网行为", "uac"),
        ("行为管理", "uac"),
        ("机框", "chassis"),
        ("框式", "chassis"),
        ("OLT", "olt"),
        ("防火墙", "firewall"),
        ("网桥", "bridge"),
        ("面板", "ap"),
        ("吸顶", "ap"),
        ("无线AP", "ap"),
        ("交换机/AP", "switch"),
        ("交换机／AP", "switch"),
        ("AP", "ap"),
        ("路由器", "gateway"),
        ("网关", "gateway"),
        ("交换机", "switch"),
    ] {
        if name.contains(k) {
            return Some(c);
        }
    }
    None
}

/// 清单 → 需求 JSON（`plan_network --demand` 的输入）。
///
/// 三件事刻意不做：① 不猜品类——名称里没有设备词的行整行跳过并列进 `out_of_scope`；
/// ② 不把容量/转发率当硬约束（D-525 是期望项，超了写偏离，不淘汰）；
/// ③ 不替客户补端口数——缺端口的那层照样出，交给下游出声。
/// round 527（D-664）：型号草稿 → JSON 的**唯一**实现，放这里才测得到。
///
/// 原来这段字符串拼装在 `bin/parse_doc_table.rs` 里：`unresolved` 只写计数，可 notes 里
/// 明写着「清单见各型号 unresolved」——JSON 这条路上一份清单都拿不到，是句空承诺。
/// 现在两边字段都给：`unresolved`（计数，老读取方不破）+ `unresolved_items`（清单）。
/// 用 serde_json 序列化清单，避免手拼引号时踩到含 `"` 或反斜杠的说明文字。
/// 一份清单里「待人工」的总条数，口径**等于各型号 `unresolved` 之和**。
///
/// round 532（T28 P3-527-1）：这句话以前数的是 `b_count`（只数「参数名/取值认不准」那一支），
/// 而 `models[].unresolved` 另有来源（同槽位冲突、名称与特征口数冲突）也往里 push——
/// 于是文本说「24 项」、JSON 明细求和 26 条。汇总与明细必须同源，客户才能逐条核。
pub fn unresolved_note(models: &[ModelDraft]) -> Option<String> {
    let total: usize = models.iter().map(|m| m.unresolved.len()).sum();
    if total == 0 {
        return None;
    }
    Some(format!(
        "{total} 项参数名/取值认不准，已转人工确认（不阻断；清单见各型号 unresolved）"
    ))
}

pub fn models_json(d: &DocDemand) -> String {
    let mut buf = String::from("{\"models\":[");
    for (i, m) in d.models.iter().enumerate() {
        if i > 0 {
            buf.push(',');
        }
        let slots: Vec<String> = m
            .slots
            .iter()
            .map(|(k, v)| format!("{{\"slot\":\"{k}\",\"value\":\"{}\"}}", v.replace('"', "\\\"")))
            .collect();
        let unresolved_items = serde_json::to_string(&m.unresolved).unwrap_or_else(|_| "[]".into());
        buf.push_str(&format!(
            "{{\"model\":{},\"qty\":{},\"slots\":[{}],\"unresolved\":{},\"unresolved_items\":{}}}",
            m.model
                .as_ref()
                .map(|s| format!("\"{}\"", s.replace('"', "\\\"")))
                .unwrap_or_else(|| "null".to_string()),
            m.qty
                .as_ref()
                .map(|q| format!("\"{q}\""))
                .unwrap_or_else(|| "null".to_string()),
            slots.join(","),
            m.unresolved.len(),
            unresolved_items
        ));
    }
    buf.push_str("],\"notes\":[");
    buf.push_str(
        &d.notes
            .iter()
            .map(|s| format!("\"{}\"", s.replace('"', "\\\"")))
            .collect::<Vec<_>>()
            .join(","),
    );
    buf.push_str("]}");
    buf
}

/// 清单行是否明确要 PoE 交换机（名称带 POE，或特征写支持 POE/POE+）。
/// 明确要就必须是带 PoE 的机型，不能只当评分偏好——否则会配出不带 PoE 的便宜交换机。
fn wants_poe_line(name: &str, feat: &str) -> bool {
    let up_name = name.to_uppercase();
    let up_feat = feat.to_uppercase();
    let neg = ["不支持POE", "不支持 POE", "不带POE", "不带 POE", "非POE", "非 POE", "无POE", "无 POE", "不需要POE", "不需要 POE", "无需POE", "无需 POE"];
    if neg.iter().any(|k| up_feat.contains(k) || up_name.contains(k)) {
        return false;
    }
    if up_name.contains("POE") {
        return true;
    }
    ["支持POE", "支持 POE", "POE/POE+", "POE+/POE", "POE供电", "POE 供电"]
        .iter()
        .any(|k| up_feat.contains(k))
}

pub fn to_demand_json(path: &std::path::Path, d: &DocDemand) -> (String, Vec<String>) {
    let mut lines: Vec<serde_json::Value> = Vec::new();
    // 两类都算「另需采购」：① 解析阶段就判成库外物料的（线材/施工…）；② 有型号但名称里没有设备词的。
    let mut skipped: Vec<String> = d.out_of_scope.clone();
    let mut lost_slots: Vec<String> = Vec::new();
    let mut class_clashes: Vec<String> = Vec::new();
    for m in &d.models {
        let Some(name) = m.model.clone() else { continue };
        // round 555：特征里的「名称:」优先于名称列（见 device_class_of_desc）。
        let class = device_class_of_desc(&name, m.desc.as_deref());
        // 冲突时层名也换成特征里的写法：`路由器（13 台）` 实际是 AP，结果页照名称写会让人
        // 以为配错了品类；写「无线网络(AP)」才对得上客户手里的清单。
        let mut label = name.clone();
        if let (Some(by_name), Some(by_desc)) = (device_class_of(&name), class) {
            if by_name != by_desc {
                if let Some(fname) = m.desc.as_deref().and_then(feature_name) {
                    label = fname.to_string();
                } else if by_desc == "gateway" && by_name == "ac" {
                    // 名称列写 AC控制器、规格写 2.5G路由器：按路由器成层，
                    // 层名也别再显示成独立 AC。
                    label = "路由器".to_string();
                }
                class_clashes.push(format!("{name}（名称读作 {by_name}，特征写的是 {by_desc}：{label}）"));
            }
        }
        let Some(class) = class else {
            if !skipped.iter().any(|x| x == &name) {
                skipped.push(name);
            }
            continue;
        };
        let qty = m
            .qty
            .as_deref()
            .and_then(|q| q.trim().parse::<f64>().ok())
            .map(|q| q.round().max(1.0) as u64)
            .unwrap_or(1);
        let mut hard: Vec<serde_json::Value> = Vec::new();
        let mut expect: Vec<serde_json::Value> = Vec::new();
        for (slot, v) in &m.slots {
            let n: Option<f64> = v.trim().parse().ok();
            match slot.as_str() {
                // 端口 = 硬约束（不满足就淘汰）
                // `copper_gige_ports` 是引擎认的独立硬约束（`24 个千兆电口`≠`24 个电口`），原样透传；
                // `poe_in_ports` 是**设备的 PoE 受电口数**（供给侧语义），当需求读是错义，留在 lost_slots。
                "copper_ports" | "copper_gige_ports" | "copper_2_5g_ports" | "fiber_ports" | "fiber_10g_ports" | "poe_ports" => {
                    if let Some(n) = n {
                        hard.push(serde_json::json!({"slot": slot, "at_least": n}));
                    }
                }
                "poe_budget_w" => {
                    if let Some(n) = n {
                        hard.push(serde_json::json!({"slot": "poe_budget_w", "at_least": n}));
                    }
                }
                // D-897 / D-899：交换机二层功能能力为软约束（用户口径：LACP、STP 这类参数可偏离但必须注明；
                // 端口数、端口速率、PoE、网管才是硬约束）。写进 expect，由评分优先、不淘汰。
                "ieee8021q_vlan" | "port_vlan" | "trunk" | "lacp" | "dhcp_snooping" | "stp" | "rstp" => {
                    if n.is_some_and(|x| x > 0.0) {
                        expect.push(serde_json::json!({"slot": slot, "demand": 1.0}));
                    }
                }
                // 容量 / 转发率 = 期望项（D-525：不进淘汰线）
                "switch_capacity_gbps" | "forwarding_mpps" | "client_capacity" => {
                    if let Some(n) = n {
                        expect.push(serde_json::json!({"slot": slot, "demand": n}));
                    }
                }
                // D-900：用户选定的官网参数按配置档位落 hard / expect。
                _ if crate::selected_constraints::is_selected(slot) => {
                    if let Some(n) = n {
                        if n > 0.0 {
                            if crate::selected_constraints::is_hard(slot) {
                                hard.push(serde_json::json!({"slot": slot, "at_least": n}));
                            } else {
                                expect.push(serde_json::json!({"slot": slot, "demand": n}));
                            }
                        }
                    }
                }
                _ => lost_slots.push(format!("{name}:{slot}")),
            }
        }
        let feat = m
            .feature_text
            .as_deref()
            .or(m.desc.as_deref())
            .unwrap_or("");
        // 名称或特征明确要 PoE 的交换行：补成硬约束（要求至少 1 个 PoE 口），
        // 防止「24口POE交换机」只按端口/容量选到不带 PoE 的便宜机型。
        if matches!(class, "switch" | "chassis" | "olt" | "fe_switch")
            && wants_poe_line(&name, feat)
            && !hard.iter().any(|r| r.get("slot").and_then(|v| v.as_str()) == Some("poe"))
        {
            hard.push(serde_json::json!({"slot": "poe", "at_least": 1}));
        }
        let line_text = format!("{} {}", name, feat);
        let managed_only = matches!(class, "switch" | "olt" | "fe_switch" | "gateway" | "router")
            && crate::nlq::wants_managed_line(&line_text);
        let layer2_only = matches!(class, "switch" | "chassis")
            && crate::nlq::wants_layer2_line(&line_text);
        let industrial_only = matches!(class, "switch" | "olt" | "fe_switch")
            && ["工业级", "工业以太网", "工业交换机", "工业POE", "工业PoE", "宽温", "导轨", "IP40", "三冗余", "-40℃", "-40°C", "-40度"]
                .iter()
                .any(|k| line_text.contains(k));
        lines.push(serde_json::json!({
            "label": label,
            "class": class,
            "qty": qty,
            "hard": hard,
            "expect": expect,
            "managed_only": managed_only,
            "layer2_only": layer2_only,
            "industrial_only": industrial_only
        }));
    }
    // round 521：名称写「8口」、项目特征写「24 口」这种自相矛盾，硬约束仍按特征配（规格优先），
    // 但必须在结果页点名——否则「8 口机被要求 24 口」这件事没人看得见，客户只会看到一台贵机器。
    let mut clashes: Vec<String> = Vec::new();
    for m in &d.models {
        let (Some(name), Some(v)) = (m.model.as_deref(), m.slots.iter().find(|(k, _)| k == "copper_ports")) else {
            continue;
        };
        let Some(in_name) = bare_port_in_name(name) else { continue };
        let in_desc: Option<u32> = v.1.trim().parse::<f64>().ok().map(|x| x.round() as u32);
        if let Some(in_desc) = in_desc {
            if in_name != in_desc {
                clashes.push(format!("{name}：名称 {in_name} 口 / 特征 {in_desc} 口"));
            }
        }
    }
    // 冲突提示必须先于 `obj` 构建——早先放在 `obj` 之后，结果只出现在解析窗口，
    // 需求 JSON 的 `parse_notes` 里一条都没有，方案页照样看不见。
    // 结果页要看到的全部提示 = 解析层自带的（d.notes）+ 本函数新加的，先拼好再写进 JSON。
    // round 554：清单里同一个项目名称常常出现好几行（不同规格、不同工程量）。
    // 以前按名字合并，后面几行只留下端口、台数被前一行吃掉——案例5 的 `路由器` 两行
    // （1 台 / 13 台）实测只剩 1 台，13 台一个字都不剩。现在同名不同量各算一层，
    // 但必须点名，否则结果页会出现两个同名层、客户以为是重复出单。
    let mut dup_names: Vec<(String, usize)> = Vec::new();
    for l in &lines {
        let Some(name) = l["label"].as_str() else { continue };
        match dup_names.iter_mut().find(|(n, _)| n == name) {
            Some((_, c)) => *c += 1,
            None => dup_names.push((name.to_string(), 1)),
        }
    }
    let dup_names: Vec<(String, usize)> = dup_names.into_iter().filter(|(_, c)| *c > 1).collect();
    let mut obj_notes: Vec<String> = d.notes.clone();
    let mut notes = vec![format!(
        "需求 JSON：{} 层（有设备词的行），{} 项进「另需采购」（库外物料，或名称里没有可判的设备词）",
        lines.len(),
        skipped.len()
    )];
    obj_notes.extend(notes.iter().cloned());
    if !clashes.is_empty() {
        notes.push(format!(
            "这几行名称与项目特征的口数对不上，硬约束按特征配（规格优先、不欠功能，但可能买贵）：{}——请核对是不是同一项",
            clashes.join("；")
        ));
    }
    if !class_clashes.is_empty() {
        notes.push(format!(
            "这几行的名称与项目特征写的品类不一样，已按**特征**判（工程项目清单常在特征里写真实设备）：{}——请核对，若确实是名称那样请改特征",
            class_clashes.join("；")
        ));
    }
    if !dup_names.is_empty() {
        notes.push(format!(
            "这几样在清单里出现了多行（同名，但规格或工程量不同），已各算一层、台数不相加：{}——若其实是同一项，请把两行合并后重出",
            dup_names
                .iter()
                .map(|(n, c)| format!("{n}×{c} 行"))
                .collect::<Vec<_>>()
                .join("、")
        ));
    }
    if !lost_slots.is_empty() {
        notes.push(format!(
            "另有 {} 项参数没有对应的需求槽位（不进选型，人工核）：{}",
            lost_slots.len(),
            lost_slots.iter().take(6).cloned().collect::<Vec<_>>().join("、")
        ));
    }
    // 除了第一条「需求 JSON：N 层」是解析窗口自用，其余（冲突、丢槽、层数）方案页都要看见。
    obj_notes.extend(notes.iter().skip(1).cloned());
    let mut doc_corpus = String::new();
    for m in &d.models {
        if let Some(n) = m.model.as_deref() {
            doc_corpus.push_str(n);
        }
        if let Some(x) = m.desc.as_deref() {
            doc_corpus.push_str(x);
        }
    }
    let mut obj = serde_json::json!({
        "title": path.file_name().and_then(|s| s.to_str()).unwrap_or("清单"),
        "lines": lines,
        "parse_notes": obj_notes
    });
    let mut ctx = serde_json::Map::new();
    for m in &d.explicit_modules {
        let key = match (m.ten_gig, m.multimode) {
            (true, false) => "module_10g_sm_qty",
            (true, true) => "module_10g_mm_qty",
            (false, false) => "module_gigabit_sm_qty",
            (false, true) => "module_gigabit_mm_qty",
        };
        let prev = ctx
            .get(key)
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0);
        ctx.insert(key.to_string(), serde_json::json!((prev + m.qty).to_string()));
    }
    if ["监控", "安防", "摄像头", "摄像机", "camera", "CCTV"]
        .iter()
        .any(|k| doc_corpus.contains(k) || doc_corpus.to_uppercase().contains(&k.to_uppercase()))
    {
        ctx.insert("monitoring".into(), serde_json::json!("true"));
    }
    if !ctx.is_empty() {
        obj["context"] = serde_json::Value::Object(ctx);
    }
    if !skipped.is_empty() {
        obj["out_of_scope"] = serde_json::json!(skipped);
    }
    (obj.to_string(), notes)
}

/// 本地 OCR 结果：原始文本 + 明确「没有表格结构」的拒答需求（R-21）。
#[derive(Debug, Clone, PartialEq)]
pub struct OcrDocument {
    /// 本地 OCR 识别出的文字（按行整理，供人工核对）。
    pub text: String,
    /// 重建出表格时走 A/B/C 三档；重建不出时整份 C 档拒答。
    pub demand: DocDemand,
    /// 是否已从 OCR 坐标重建出表格结构（照片/拓扑图/单列文字为 false）。
    pub structured: bool,
}

/// 把 OCR 原始文本包成「结构缺失」的拒答需求：不自动建层、不出价。
/// 设备照片 / 拓扑图也走这里——图片一律不做自动结构化。
pub fn ocr_unstructured_demand(text: &str) -> DocDemand {
    let nonempty_lines = text.lines().filter(|l| !l.trim().is_empty()).count();
    let mut notes = vec![
        "本地 OCR 只识别图片里的原始文字，未重建单元格/表格结构——不能按无头参数表自动归槽，也不把设备照片/拓扑图当结构化设备清单（R-21）".to_string(),
    ];
    if nonempty_lines > 0 {
        notes.push(format!(
            "OCR 识别到 {nonempty_lines} 行非空文字；原文仅供人工核对，未进选型、未出价"
        ));
    } else {
        notes.push(
            "OCR 没有识别出任何文字（可能是空白图、设备照片、拓扑图或分辨率不足）——未重建结构、未进选型"
                .to_string(),
        );
    }
    notes.push(format!(
        "整份文档只有 OCR 原始文本，没有可归槽的表格结构，整份 C 档（{NO_HEAD_TABLE}）"
    ));
    DocDemand { models: Vec::new(), notes, refused: true, out_of_scope: Vec::new(), explicit_modules: Vec::new() }
}

/// 对一张本地图片做本地 OCR（B 版首选随包 PP-OCR，模型缺失时回退本地 Tesseract；无网络、无 Token），
/// 能按文字坐标重建出表格就交现有 `tables_to_demand` 归槽；重建不出才按 C 档拒答。
pub fn ocr_image_document(path: &std::path::Path) -> Result<OcrDocument, crate::ocr::OcrError> {
    let obs = crate::ocr::ocr_image_observations(path)?;
    let mut text = obs
        .iter()
        .map(|o| o.text.trim())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if let Some(table) = reconstruct_ocr_table(&obs) {
        let rows = table.rows.len();
        let cols = table.rows.first().map(Vec::len).unwrap_or(0);
        let rebuilt_text = table
            .rows
            .iter()
            .map(|r| r.join(" | "))
            .collect::<Vec<_>>()
            .join("\n");
        let mut demand = tables_to_demand(&[table]);
        demand.notes.insert(
            0,
            format!(
                "本地 OCR 已按文字坐标重建为 {rows} 行 × {cols} 列表格（本机完成、无网络；OCR 可能有错字，请核对原文）"
            ),
        );
        if !text.trim().is_empty() {
            text = rebuilt_text;
        }
        let structured = !demand.refused && !demand.models.is_empty();
        if structured {
            return Ok(OcrDocument { text, demand, structured });
        }
        // 重建失败/被拒：继续按无结构原文处理，避免把噪声表当设备清单。
    }
    // 没有随包 PP-OCR（纯 Tesseract 兜底）时，无结构文本沿用旧版原文输出（不带 TSV 词间空格）。
    if crate::ocr::ppocr_models_dir().is_none() {
        if let Ok(legacy) = crate::ocr::ocr_image(path) {
            text = legacy;
        }
    }
    let demand = ocr_unstructured_demand(&text);
    Ok(OcrDocument { text, demand, structured: false })
}

/// 对扫描 PDF 整份逐页栅格化（纯 Rust hayro，内存页图）后交本地指定 Tesseract；
/// 只返回 OCR 原文 + 整份 C 档拒答需求，不重建单元格 / 表格结构、不自动建层。
pub fn ocr_pdf_document_with_bin(
    path: &std::path::Path,
    bin: &std::path::Path,
) -> Result<OcrDocument, crate::ocr::OcrError> {
    let mut page_texts = Vec::new();
    let page_count = crate::ocr::with_rasterized_pdf_pages(path, |_, png| {
        page_texts.push(crate::ocr::ocr_image_bytes_with_bin(png, bin)?);
        Ok(())
    })?;
    let text = page_texts
        .iter()
        .filter(|t| !t.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join("\n\n");
    let mut demand = ocr_unstructured_demand(&text);
    demand.notes.insert(
        0,
        format!(
            "扫描 PDF 命中 AnyDoc NeedsOcr：已用纯 Rust hayro 整份逐页栅格化（{} 页，逐页内存页图，不落盘）并交本地 Tesseract OCR；只出原文，未重建单元格/表格结构",
            page_count
        ),
    );
    Ok(OcrDocument { text, demand, structured: false })
}

/// 对扫描 PDF 调用本地 OCR（三端首选随包 PP-OCR；模型缺失时回退 Tesseract；
/// 无网络 / 无 Token / 无云端兜底），返回原文 + 拒答需求。
pub fn ocr_pdf_document(path: &std::path::Path) -> Result<OcrDocument, crate::ocr::OcrError> {
    if let Some(dir) = crate::ocr::ppocr_models_dir() {
        let mut page_texts = Vec::new();
        let page_count = crate::ocr::with_rasterized_pdf_pages(path, |_, png| {
            let obs = crate::ocr::ppocr_observations_bytes_with_dir(png, &dir)?;
            let text = obs
                .iter()
                .map(|o| o.text.trim())
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            page_texts.push(text);
            Ok(())
        })?;
        let text = page_texts
            .iter()
            .filter(|t| !t.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join("\n\n");
        let mut demand = ocr_unstructured_demand(&text);
        demand.notes.insert(
            0,
            format!(
                "扫描 PDF 命中 AnyDoc NeedsOcr：已用纯 Rust hayro 整份逐页栅格化（{} 页，逐页内存页图，不落盘）并交本地 PP-OCR OCR；只出原文，未重建单元格/表格结构",
                page_count
            ),
        );
        return Ok(OcrDocument { text, demand, structured: false });
    }
    ocr_pdf_document_with_bin(path, &crate::ocr::tesseract_bin())
}
