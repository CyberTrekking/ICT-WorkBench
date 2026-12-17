//! M3 内置最小模型：规则前的自然语言归一化层（D-767 / 计划 043 v3）。
//!
//! 只做一件事：把不规则 / 口语 / 长尾自然语言改写成现有规则能识别的规范说法；
//! 槽位抽取、清单、选型、打分、硬约束全归规则（D-027 / D-625 修订 / R-01 / R-02）。
//! 权重随包内嵌，纯标准库、离线、无网络调用、无凭据字段、无数字置信阈值（R-15 / B-17）。

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

const MODEL_BYTES: &[u8] = include_bytes!("../../../../models/builtin-normalizer-v1.bin");

pub const MODEL_VERSION: &str = "builtin-normalizer-v1";
pub const MODEL_SHA256: &str = "6201e00f42d9e47799febc21f08a4062f060565eb414f25b921db2c3af2dfb82";
const MAGIC: &[u8; 8] = b"ICTWBNRM";
const FORMAT_VERSION: u32 = 1;
const UNITS: &str = "台套只件个口路根条块张片对间米人";
const NUM_CHARS: &str = "零〇一二两三四五六七八九十百千万廿卅壹贰叁肆伍陆柒捌玖拾佰仟俩";
const PRESERVE_FULLWIDTH: &str = "，；：。！？（）【】《》「」『』“”‘’、";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Normalization {
    pub original: String,
    pub normalized: String,
    pub changed: bool,
    pub model_version: &'static str,
    pub model_sha256: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    Unavailable,
    InvalidModel,
    EmptyOutput,
    Unchanged,
    FidelityMismatch(String),
}

impl std::fmt::Display for ModelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ModelError::Unavailable => write!(f, "model_unavailable"),
            ModelError::InvalidModel => write!(f, "invalid_model"),
            ModelError::EmptyOutput => write!(f, "empty_rewrite"),
            ModelError::Unchanged => write!(f, "rewrite_unchanged"),
            ModelError::FidelityMismatch(detail) => write!(f, "fidelity_mismatch:{detail}"),
        }
    }
}

/// 规则前归一化提供方统一接口：1 主实现（内置轻量改写模型）+ 2 编译期占位（D-626）。
pub trait InferenceProvider {
    fn name(&self) -> &'static str;
    fn is_available(&self) -> bool;
    fn normalize(&self, text: &str) -> Result<Normalization, ModelError>;
}

#[derive(Debug, Clone)]
struct Entry {
    from: String,
    to: String,
}

#[derive(Debug)]
struct ModelData {
    char_map: BTreeMap<char, char>,
    literals: Vec<Entry>,
}

fn load_model(blob: &[u8]) -> Result<ModelData, ModelError> {
    if blob.len() < 16 || &blob[..8] != MAGIC {
        return Err(ModelError::InvalidModel);
    }
    let u32_at = |off: usize| -> Result<u32, ModelError> {
        let bytes = blob.get(off..off + 4).ok_or(ModelError::InvalidModel)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    };
    let version = u32_at(8)?;
    let count = u32_at(12)? as usize;
    if version != FORMAT_VERSION || count > 100_000 {
        return Err(ModelError::InvalidModel);
    }
    let mut off = 16usize;
    let mut char_map = BTreeMap::new();
    let mut literals = Vec::new();
    for _ in 0..count {
        let kind = u32_at(off)?;
        let _weight = u32_at(off + 4)?;
        let from_len = u32_at(off + 8)? as usize;
        let to_len = u32_at(off + 12)? as usize;
        off += 16;
        let end_from = off.checked_add(from_len).ok_or(ModelError::InvalidModel)?;
        let end_to = end_from.checked_add(to_len).ok_or(ModelError::InvalidModel)?;
        let from_bytes = blob.get(off..end_from).ok_or(ModelError::InvalidModel)?;
        let to_bytes = blob.get(end_from..end_to).ok_or(ModelError::InvalidModel)?;
        off = end_to;
        let from = std::str::from_utf8(from_bytes)
            .map_err(|_| ModelError::InvalidModel)?
            .to_string();
        let to = std::str::from_utf8(to_bytes)
            .map_err(|_| ModelError::InvalidModel)?
            .to_string();
        if from.is_empty() || from == to {
            return Err(ModelError::InvalidModel);
        }
        match kind {
            0 => {
                let mut fc = from.chars();
                let mut tc = to.chars();
                let fch = fc.next().ok_or(ModelError::InvalidModel)?;
                let tch = tc.next().ok_or(ModelError::InvalidModel)?;
                if fc.next().is_some() || tc.next().is_some() {
                    return Err(ModelError::InvalidModel);
                }
                char_map.insert(fch, tch);
            }
            1 => literals.push(Entry { from, to }),
            _ => return Err(ModelError::InvalidModel),
        }
    }
    if off != blob.len() {
        return Err(ModelError::InvalidModel);
    }
    literals.sort_by(|a, b| {
        b.from
            .chars()
            .count()
            .cmp(&a.from.chars().count())
            .then_with(|| a.from.cmp(&b.from))
            .then_with(|| a.to.cmp(&b.to))
    });
    Ok(ModelData { char_map, literals })
}

fn model_data() -> Result<&'static ModelData, ModelError> {
    static MODEL: OnceLock<Result<ModelData, ModelError>> = OnceLock::new();
    match MODEL.get_or_init(|| load_model(MODEL_BYTES)) {
        Ok(m) => Ok(m),
        Err(e) => Err(e.clone()),
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct BuiltinMinimalModel;

impl BuiltinMinimalModel {
    pub fn new() -> Self {
        Self
    }

    pub fn validate_embedded() -> Result<(), ModelError> {
        model_data().map(|_| ())
    }

    pub fn embedded_bytes(&self) -> usize {
        MODEL_BYTES.len()
    }
}

impl InferenceProvider for BuiltinMinimalModel {
    fn name(&self) -> &'static str {
        MODEL_VERSION
    }

    fn is_available(&self) -> bool {
        Self::validate_embedded().is_ok()
    }

    fn normalize(&self, text: &str) -> Result<Normalization, ModelError> {
        let model = model_data()?;
        let normalized = normalize_text(text, model);
        if normalized.trim().is_empty() {
            return Err(ModelError::EmptyOutput);
        }
        if normalized == text {
            return Err(ModelError::Unchanged);
        }
        check_fidelity(text, &normalized)?;
        Ok(Normalization {
            original: text.to_string(),
            normalized: normalized.clone(),
            changed: true,
            model_version: MODEL_VERSION,
            model_sha256: MODEL_SHA256,
        })
    }
}

/// 后期可选本地完整模型：编译期占位，默认关闭、不加载任何外部权重（D-028 / D-626）。
#[derive(Debug, Default, Clone, Copy)]
pub struct OpenLocalModelAdapter;

impl InferenceProvider for OpenLocalModelAdapter {
    fn name(&self) -> &'static str {
        "open-local-model-adapter-placeholder"
    }
    fn is_available(&self) -> bool {
        false
    }
    fn normalize(&self, _text: &str) -> Result<Normalization, ModelError> {
        Err(ModelError::Unavailable)
    }
}

/// 第三方云模型：仅接口占位，无网络实现、无凭据字段、首版不接线（D-028 / R-15 / D-626）。
#[derive(Debug, Default, Clone, Copy)]
pub struct CloudProviderStub;

impl InferenceProvider for CloudProviderStub {
    fn name(&self) -> &'static str {
        "cloud-provider-stub-placeholder"
    }
    fn is_available(&self) -> bool {
        false
    }
    fn normalize(&self, _text: &str) -> Result<Normalization, ModelError> {
        Err(ModelError::Unavailable)
    }
}

fn is_cjk(ch: char) -> bool {
    ('\u{4e00}'..='\u{9fff}').contains(&ch)
}

fn digit_value(ch: char) -> Option<u64> {
    match ch {
        '零' | '〇' => Some(0),
        '一' | '壹' => Some(1),
        '二' | '两' | '贰' | '俩' => Some(2),
        '三' | '叁' => Some(3),
        '四' | '肆' => Some(4),
        '五' | '伍' => Some(5),
        '六' | '陆' => Some(6),
        '七' | '柒' => Some(7),
        '八' | '捌' => Some(8),
        '九' | '玖' => Some(9),
        _ => None,
    }
}

fn mult_value(ch: char) -> Option<u64> {
    match ch {
        '十' | '拾' => Some(10),
        '百' | '佰' => Some(100),
        '千' | '仟' => Some(1000),
        '万' => Some(10_000),
        _ => None,
    }
}

fn parse_cn_number(s: &str) -> Option<u64> {
    if s.is_empty() {
        return None;
    }
    let chars: Vec<char> = s.chars().collect();
    if chars[0] == '廿' || chars[0] == '卅' {
        let mut total = if chars[0] == '廿' { 20u64 } else { 30u64 };
        if chars.len() == 1 {
            return Some(total);
        }
        if chars.len() == 2 {
            if let Some(d) = digit_value(chars[1]) {
                total += d;
                return Some(total);
            }
        }
        return None;
    }
    let mut total: u64 = 0;
    let mut section: u64 = 0;
    let mut number: u64 = 0;
    let mut saw = false;
    for &ch in &chars {
        if let Some(d) = digit_value(ch) {
            number = d;
            saw = true;
        } else if let Some(mult) = mult_value(ch) {
            if ch == '万' {
                section = section.checked_add(number)?.checked_mul(mult)?;
                total = total.checked_add(section)?;
                section = 0;
                number = 0;
            } else {
                if number == 0 {
                    number = 1;
                }
                section = section.checked_add(number.checked_mul(mult)?)?;
                number = 0;
            }
            saw = true;
        } else {
            return None;
        }
    }
    if !saw {
        return None;
    }
    total.checked_add(section)?.checked_add(number)
}

fn normalize_numerals(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        if NUM_CHARS.contains(chars[i]) {
            let mut j = i;
            while j < chars.len() && NUM_CHARS.contains(chars[j]) {
                j += 1;
            }
            let is_unit = j < chars.len() && UNITS.contains(chars[j]);
            let port_after = j < chars.len()
                && "电光网".contains(chars[j])
                && chars.get(j + 1).is_some_and(|c| *c == '口' || NUM_CHARS.contains(*c));
            if is_unit || port_after {
                let mut k = i;
                while k > 0 && (chars[k - 1] == ' ' || "，,;；:：".contains(chars[k - 1])) {
                    k -= 1;
                }
                let prev = if k > 0 { Some(chars[k - 1]) } else { None };
                let run: String = chars[i..j].iter().collect();
                let approx_before = prev.is_some_and(|p| {
                    if p == '上' {
                        run.chars().any(|c| "百千万十".contains(c))
                    } else {
                        "几数约近超多成余".contains(p)
                    }
                });
                let lone_nienser = (chars[i] == '廿' || chars[i] == '卅') && j - i == 1;
                if !approx_before && !lone_nienser {
                    if let Some(val) = parse_cn_number(&run) {
                        if val > 0 {
                            out.push_str(&val.to_string());
                            if is_unit {
                                out.push(chars[j]);
                                i = j + 1;
                            } else {
                                i = j;
                            }
                            continue;
                        }
                    }
                }
            }
            for ch in &chars[i..j] {
                out.push(*ch);
            }
            i = j;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// 只在原句/规范句两侧都做的确定性预处理：全半角、换行、空格、中文数字、24电4光。
fn normalize_pre(text: &str) -> String {
    let mut stage = String::with_capacity(text.len());
    for ch in text.chars() {
        let code = ch as u32;
        if code == 0x3000 {
            stage.push(' ');
        } else if (0xFF01..=0xFF5E).contains(&code) && !PRESERVE_FULLWIDTH.contains(ch) {
            if let Some(ascii) = char::from_u32(code - 0xFEE0) {
                stage.push(ascii);
            } else {
                stage.push(ch);
            }
        } else {
            stage.push(ch);
        }
    }
    let stage = stage.replace('\r', "，").replace('\n', "，").replace('\t', " ");
    let chars: Vec<char> = stage.chars().collect();
    let mut no_space = String::with_capacity(stage.len());
    for (i, &ch) in chars.iter().enumerate() {
        if ch == ' ' {
            let prev = if i > 0 { Some(chars[i - 1]) } else { None };
            let next = chars.get(i + 1).copied();
            let prev_cjk = prev.is_some_and(|p| is_cjk(p) || p.is_ascii_digit());
            let next_cjk = next.is_some_and(|n| is_cjk(n) || n.is_ascii_digit());
            if prev_cjk || next_cjk {
                continue;
            }
        }
        no_space.push(ch);
    }
    let s = normalize_numerals(no_space.trim());
    normalize_compact_ports(&s)
}

fn normalize_compact_ports(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let mut j = i;
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1;
            }
            if j < chars.len() && chars[j] == '电' {
                let mut k = j + 1;
                while k < chars.len() && chars[k].is_ascii_digit() {
                    k += 1;
                }
                if k > j + 1 && k < chars.len() && chars[k] == '光' {
                    let d1: String = chars[i..j].iter().collect();
                    let d2: String = chars[j + 1..k].iter().collect();
                    out.push_str(&d1);
                    out.push_str("电口");
                    out.push_str(&d2);
                    out.push_str("光口");
                    i = k + 1;
                    continue;
                }
            }
            for ch in &chars[i..j] {
                out.push(*ch);
            }
            i = j;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

fn fact_text(text: &str) -> String {
    let s = normalize_pre(text);
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        let mapped = match ch {
            '電' => '电', '網' => '网', '臺' => '台', '兩' => '两', '個' => '个', '隻' => '只',
            '萬' => '万', '雙' => '双', '機' => '机', '換' => '换', '線' => '线', '絡' => '络',
            '無' => '无', '層' => '层', '樓' => '楼', '辦' => '办', '區' => '区', '廠' => '厂',
            '監' => '监', '攝' => '摄', '頭' => '头', '門' => '门', '診' => '诊', '圖' => '图',
            '書' => '书', '館' => '馆', '廳' => '厅', '場' => '场', '鐵' => '铁', '倉' => '仓',
            '庫' => '库', '園' => '园', '學' => '学', '會' => '会', '議' => '议', '訓' => '训',
            '寫' => '写', '醫' => '医', '連' => '连', '鎖' => '锁', '帶' => '带', '數' => '数',
            '據' => '据', '預' => '预', '儲' => '储', '轉' => '转', '發' => '发', '認' => '认',
            '證' => '证', '級' => '级', '點' => '点', '訊' => '讯', '視' => '视', '頻' => '频',
            '話' => '话', '組' => '组', '滿' => '满', '齊' => '齐', '單' => '单', '餘' => '余',
            '疊' => '叠', '虛' => '虚', '擬' => '拟', '權' => '权', '號' => '号', '寬' => '宽',
            '傳' => '传', '輸' => '输', '務' => '务', '時' => '时', '長' => '长', '擴' => '扩',
            '囗' => '口', '杌' => '机', '枝' => '机', '涣' => '换', '纖' => '纤', '繫' => '系',
            _ => ch,
        };
        out.push(mapped);
    }
    let mut cleaned = out
        .replace("干兆", "千兆")
        .replace("万照", "万兆")
        .replace("网观", "网关")
        .replace("路油器", "路由器")
        .replace("防火强", "防火墙");
    for (from, to) in [("rj45接口", "电口"), ("rj45口", "电口"), ("RJ45接口", "电口"), ("RJ45口", "电口")] {
        cleaned = cleaned.replace(from, to);
    }
    cleaned = cleaned.replace("1+1电源", "双电源");
    replace_standalone_ge(&cleaned)
}

fn replace_standalone_ge(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == 'G' && chars.get(i + 1) == Some(&'E') {
            let prev_alnum = i > 0 && chars[i - 1].is_ascii_alphanumeric();
            let next_alnum = chars.get(i + 2).is_some_and(|c| c.is_ascii_alphanumeric());
            if !prev_alnum && !next_alnum {
                out.push_str("千兆");
                i += 2;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn apply_char_map(text: &str, model: &ModelData) -> String {
    let mut current = text.to_string();
    for _ in 0..3 {
        let mut next = String::with_capacity(current.len());
        let mut changed = false;
        for ch in current.chars() {
            if let Some(&to) = model.char_map.get(&ch) {
                if to != ch {
                    next.push(to);
                    changed = true;
                } else {
                    next.push(ch);
                }
            } else {
                next.push(ch);
            }
        }
        current = next;
        if !changed {
            break;
        }
    }
    current
}

fn apply_literals(text: &str, model: &ModelData) -> String {
    let mut current = text.to_string();
    for _ in 0..3 {
        let mut next = String::with_capacity(current.len());
        let mut i = 0usize;
        let mut changed = false;
        while i < current.len() {
            let mut matched = false;
            for entry in &model.literals {
                if current[i..].starts_with(&entry.from) {
                    next.push_str(&entry.to);
                    i += entry.from.len();
                    changed = true;
                    matched = true;
                    break;
                }
            }
            if !matched {
                let ch = current[i..].chars().next().expect("valid char boundary");
                next.push(ch);
                i += ch.len_utf8();
            }
        }
        current = next;
        if !changed {
            break;
        }
    }
    current
}

fn normalize_text(text: &str, model: &ModelData) -> String {
    let s = normalize_pre(text);
    let s = apply_char_map(&s, model);
    apply_literals(&s, model)
}

// ---------------------------------------------------------------------------
// 保真硬约束：数字 / 台数 / 单位 / 端口 / 否定词 / 限定词 / 型号专名 / 特性概念
// ---------------------------------------------------------------------------

fn parse_decimal_milli(s: &str) -> Option<u64> {
    let mut parts = s.split('.');
    let int_part = parts.next()?;
    let frac_part = parts.next().unwrap_or("");
    if int_part.is_empty()
        || !int_part.chars().all(|c| c.is_ascii_digit())
        || !frac_part.chars().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let int_val: u64 = int_part.parse().ok()?;
    let mut frac = 0u64;
    let mut mul = 100u64;
    for ch in frac_part.chars().take(3) {
        frac += (ch as u8 - b'0') as u64 * mul;
        mul /= 10;
    }
    int_val.checked_mul(1000)?.checked_add(frac)
}

fn contains_any(hay: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| hay.contains(n))
}

fn extract_numbers(s: &str) -> BTreeMap<(String, String), usize> {
    let chars: Vec<char> = s.chars().collect();
    let mut facts: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            if i + 1 < chars.len() && chars[i] == '.' && chars[i + 1].is_ascii_digit() {
                i += 1;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let num_str: String = chars[start..i].iter().collect();
            let milli = parse_decimal_milli(&num_str).unwrap_or(0);
            let rest: String = chars[i..].iter().take(16).collect();
            let lower = rest.to_ascii_lowercase();
            let second_alpha = rest.chars().nth(1).is_some_and(|c| c.is_ascii_alphabetic());
            let mut recorded = false;
            if lower.starts_with("gbps") || lower.starts_with("gbe") || lower.starts_with("gb") || lower.starts_with("ge") || lower.starts_with("gpoe") {
                *facts.entry(((milli * 1000).to_string(), "rate_mbps".to_string())).or_insert(0) += 1;
                recorded = true;
            } else if lower.starts_with("mbps") || lower.starts_with("mpoe") {
                *facts.entry((milli.to_string(), "rate_mbps".to_string())).or_insert(0) += 1;
                recorded = true;
            } else if lower.starts_with('g') && !second_alpha {
                *facts.entry(((milli * 1000).to_string(), "rate_mbps".to_string())).or_insert(0) += 1;
                recorded = true;
            } else if lower.starts_with('m') && !second_alpha {
                *facts.entry((milli.to_string(), "rate_mbps".to_string())).or_insert(0) += 1;
                recorded = true;
            } else if lower.starts_with('w') && !second_alpha {
                *facts.entry((milli.to_string(), "power_w".to_string())).or_insert(0) += 1;
                recorded = true;
            } else if lower.starts_with('v') && !second_alpha {
                *facts.entry((milli.to_string(), "volt".to_string())).or_insert(0) += 1;
                recorded = true;
            } else if rest.starts_with('%') {
                *facts.entry((milli.to_string(), "percent".to_string())).or_insert(0) += 1;
                recorded = true;
            }
            if recorded {
                continue;
            }
            let next = chars.get(i).copied();
            let key: Option<String> = match next {
                Some('台') => Some("qty".to_string()),
                Some(u) if "套只件路根条块张片对间米人层元".contains(u) => Some(format!("unit:{u}")),
                Some('口') => {
                    let after: String = chars[i + 1..].iter().take(8).collect();
                    if after.starts_with('电') || after.starts_with('网') || after.starts_with("RJ45") || after.starts_with("rj45") {
                        Some("copper_port".to_string())
                    } else if after.starts_with('光') || after.starts_with("SFP") || after.starts_with("sfp") {
                        Some("fiber_port".to_string())
                    } else {
                        Some("port".to_string())
                    }
                }
                Some('电') => Some("copper_port".to_string()),
                Some('光') => Some("fiber_port".to_string()),
                Some('个') => {
                    let look: String = chars[i + 1..].iter().take(24).collect();
                    if contains_any(&look, &[
                        "光口", "光纤口", "光接口", "光纤接口", "SFP口", "SFP插槽", "SFP光接口",
                    ]) {
                        Some("fiber_port".to_string())
                    } else if contains_any(&look, &[
                        "电口", "网口", "网线口", "网线插口", "插口", "以太网口", "以太网接口",
                        "网络接口", "网线接口", "RJ45口", "RJ45接口",
                    ]) {
                        Some("copper_port".to_string())
                    } else if contains_any(&look, &["AP", "ap", "无线接入点", "无线热点", "无线AP", "面板", "吸顶"]) {
                        Some("qty".to_string())
                    } else {
                        Some("unit:个".to_string())
                    }
                }
                _ => Some("bare".to_string()),
            };
            if let Some(unit) = key {
                *facts.entry((milli.to_string(), unit)).or_insert(0) += 1;
            }
        } else {
            i += 1;
        }
    }
    // 中文速率词 千兆/万兆/百兆（数字速率已在上面记账，这里只补中文写法）
    let mut idx = 0usize;
    while idx < s.len() {
        let tail = &s[idx..];
        let mut next_pos: Option<(usize, &str, &str)> = None;
        for (word, rate) in [("万兆", "10000000"), ("千兆", "1000000"), ("百兆", "100000")] {
            if let Some(pos) = tail.find(word) {
                if next_pos.map_or(true, |(p, _, _)| pos < p) {
                    next_pos = Some((pos, word, rate));
                }
            }
        }
        match next_pos {
            Some((pos, word, rate)) => {
                *facts.entry((rate.to_string(), "rate_mbps".to_string())).or_insert(0) += 1;
                idx += pos + word.len();
            }
            None => break,
        }
    }
    facts
}

fn extract_concepts(s: &str) -> (BTreeSet<&'static str>, BTreeSet<&'static str>) {
    let lower = s.to_ascii_lowercase();
    let mut devices = BTreeSet::new();
    if s.contains("交换") {
        devices.insert("switch");
    }
    if contains_any(s, &["无线控制器", "AC控制器", "无线控制设备", "无线管理控制器"]) {
        devices.insert("controller");
    }
    if contains_any(s, &["网关", "路由器", "路由盒子", "路由设备", "出口路由", "出口网关", "上网网关"]) {
        devices.insert("gateway");
    }
    if s.contains("防火墙") {
        devices.insert("firewall");
    }
    if contains_any(s, &["摄像头", "摄像机", "监控探头", "监控头"]) {
        devices.insert("camera");
    }
    if contains_any(s, &["AP", "ap", "接入点", "无线热点", "无线信号发射点", "无线接入设备", "吸顶", "面板"]) {
        devices.insert("ap");
    }
    let mut features = BTreeSet::new();
    if lower.contains("poe") || s.contains("供电") {
        features.insert("poe");
    }
    if contains_any(s, &["网管", "可管理", "管理型"]) {
        features.insert("managed");
    }
    if lower.contains("vlan") {
        features.insert("vlan");
    }
    if contains_any(s, &["三层", "三层路由", "三层交换", "路由功能"]) {
        features.insert("layer3");
    }
    if s.contains("堆叠") {
        features.insert("stack");
    }
    if contains_any(s, &["双电源", "冗余电源", "1+1电源"]) {
        features.insert("dual_psu");
    }
    if contains_any(s, &["机架", "机柜"]) {
        features.insert("rack");
    }
    if contains_any(s, &["满配", "配齐光模块", "光模块全套"]) {
        features.insert("full_modules");
    }
    (devices, features)
}

fn extract_negation_limiters(s: &str) -> BTreeMap<&'static str, usize> {
    const TOKENS: &[&str] = &[
        "不支持", "不要", "不能", "不用", "不含", "不配", "没有", "无需", "禁止", "禁用",
        "非网管", "除外", "仅", "只", "只要", "只需", "必须", "务必", "一定",
    ];
    let mut out = BTreeMap::new();
    for tok in TOKENS {
        let count = s.matches(tok).count();
        if count > 0 {
            out.insert(*tok, count);
        }
    }
    out
}

fn extract_proper_tokens(s: &str) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    let mut cur = String::new();
    fn flush(cur: &mut String, out: &mut BTreeMap<String, usize>) {
        if cur.is_empty() {
            return;
        }
        let low = cur.to_ascii_lowercase();
        let compact: String = low.chars().filter(|c| *c != '-' && *c != '_').collect();
        let excluded = matches!(compact.as_str(), "poe" | "poe+" | "ap" | "wifi" | "ac" | "ge" | "g" | "m" | "w" | "v" | "gbps" | "mbps")
            || compact.starts_with("wifi")
            || low.contains("poe");
        let has_alpha = low.chars().any(|c| c.is_ascii_alphabetic());
        let prefix_digits = low.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
        let pure_rate = low.chars().next().is_some_and(|c| c.is_ascii_digit())
            && (matches!(prefix_digits, "g" | "m" | "gbps" | "mbps" | "ge" | "gbe")
                || low.chars().all(|c| c.is_ascii_digit() || matches!(c, 'g' | 'm' | 'k' | 'e')));
        if !excluded && has_alpha && !pure_rate && low.chars().count() >= 2 {
            *out.entry(low).or_insert(0) += 1;
        }
        cur.clear();
    }
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() || ch == '+' || ch == '-' || ch == '_' || ch == '.' {
            cur.push(ch);
        } else {
            flush(&mut cur, &mut out);
        }
    }
    flush(&mut cur, &mut out);
    out
}

/// 对原句与改写句做独立保真断言：硬事实不一致即拒绝改写（回退原规则）。
pub fn check_fidelity(original: &str, normalized: &str) -> Result<(), ModelError> {
    let a = fact_text(original);
    let b = fact_text(normalized);
    if extract_numbers(&a) != extract_numbers(&b) {
        return Err(ModelError::FidelityMismatch("numbers".to_string()));
    }
    let (da, fa) = extract_concepts(&a);
    let (db, fb) = extract_concepts(&b);
    if da != db {
        return Err(ModelError::FidelityMismatch("device_concepts".to_string()));
    }
    if fa != fb {
        return Err(ModelError::FidelityMismatch("feature_concepts".to_string()));
    }
    if extract_negation_limiters(&a) != extract_negation_limiters(&b) {
        return Err(ModelError::FidelityMismatch("negation_limiter".to_string()));
    }
    if extract_proper_tokens(&a) != extract_proper_tokens(&b) {
        return Err(ModelError::FidelityMismatch("proper_tokens".to_string()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_model_header_and_size_are_valid() {
        assert_eq!(MODEL_BYTES.len(), 6719);
        assert!(BuiltinMinimalModel::validate_embedded().is_ok());
        assert!(BuiltinMinimalModel::new().is_available());
        assert_eq!(BuiltinMinimalModel::new().embedded_bytes(), 6719);
    }

    #[test]
    fn normalizes_colloquial_variants() {
        let model = BuiltinMinimalModel::new();
        let cases = [
            ("麻烦帮忙办公楼需要两台廿四个网线插口接入交换器，谢谢", "办公楼需要2台24个电口接入交换机"),
            ("我们这边需要贰台48个千兆PoE交换机，要千兆，在线等", "需要2台48个千兆PoE交换机"),
            ("办公楼要24电4光千兆交换机2台", "办公楼要24电口4光口千兆交换机2台"),
        ];
        for (src, want_part) in cases {
            let out = model.normalize(src).expect("should normalize");
            assert!(out.normalized.contains(want_part), "src={src} got={}", out.normalized);
            assert_eq!(out.model_version, MODEL_VERSION);
            assert_eq!(out.model_sha256, MODEL_SHA256);
        }
    }

    #[test]
    fn canonical_sentence_is_unchanged_and_falls_back() {
        let model = BuiltinMinimalModel::new();
        let canonical = "办公楼需要2台24个千兆电口接入交换机，支持网管";
        assert_eq!(model.normalize(canonical), Err(ModelError::Unchanged));
    }

    #[test]
    fn fidelity_rejects_number_and_concept_tampering() {
        assert!(check_fidelity("办公楼需要2台24口交换机", "办公楼需要3台24口交换机").is_err());
        assert!(check_fidelity("办公楼需要2台24口交换机", "办公楼需要2台48口交换机").is_err());
        assert!(check_fidelity("办公楼需要2台24口交换机，不要百兆", "办公楼需要2台24口交换机").is_err());
        assert!(check_fidelity("办公楼需要2台24口交换机", "办公楼需要2台24口防火墙").is_err());
        assert!(check_fidelity("办公楼需要两台廿四个网线插口接入交换器", "办公楼需要2台24个电口接入交换机").is_ok());
        assert!(check_fidelity("办公楼需要4个10G光口交换机", "办公楼需要4个万兆光口交换机").is_ok());
    }

    #[test]
    fn approximate_quantities_are_not_turned_into_fake_numbers() {
        let model = BuiltinMinimalModel::new();
        for (src, must_keep) in [
            ("24 口交换机 几十台", "几十台"),
            ("24 口交换机 上百台", "上百台"),
            ("24 口交换机 廿台", "廿台"),
            ("24 口交换机 上\t百台", "上百台"),
        ] {
            match model.normalize(src) {
                Ok(out) => assert!(out.normalized.contains(must_keep), "src={src} got={}", out.normalized),
                Err(ModelError::Unchanged | ModelError::FidelityMismatch(_)) => {}
                Err(e) => panic!("unexpected error {e} for {src}"),
            }
            assert!(!model.normalize(src).map(|n| n.normalized.contains("10台") || n.normalized.contains("100台")).unwrap_or(false));
        }
    }

    #[test]
    fn placeholders_are_compile_time_disabled_without_network() {
        let open = OpenLocalModelAdapter;
        let cloud = CloudProviderStub;
        assert!(!open.is_available());
        assert!(!cloud.is_available());
        assert_eq!(open.normalize("任意文本"), Err(ModelError::Unavailable));
        assert_eq!(cloud.normalize("任意文本"), Err(ModelError::Unavailable));
    }
}