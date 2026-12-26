//! 自然语言规则 → 可执行规则（M2）。**只做本领域受限句型，不做通用理解。**
//!
//! 用户的原话口径（2026-12-09）：「规则就通过自然语言进行描述，通过 APP 解析后验证是否
//! 可以使用以及是否与在库规则冲突，有冲突提示，无冲突用结构化可执行规范直接入库。」
//!
//! 所以本模块承担三件事，顺序不能变：
//! 1. **解析**：把一句人话变成 [`Preference`]（槽位条件 + 偏好型号）；
//! 2. **验证**：槽位必须在册、取值必须在域内、型号必须真在库里——任一不过就拒绝，
//!    **不许猜**（D-415）；
//! 3. **查冲突**：与在库规则条件相同但偏好不同 → 报冲突，交用户裁决（D-417 第 6 条）。
//!
//! 为什么用句型而不是模型：本领域规则就那么几种说法（「X 场景用 Y」「有 Z 时优先 W」），
//! 句型命中不了就明确说「没读懂，请换个说法」——比一个 80% 靠猜的模型安全得多。
//! 这也符合 2.3「不追求通用多模态能力，只做本领域受限结构化理解」。

use std::collections::BTreeMap;

use crate::prefer::{encode_attr, AttrCond, Preference};

/// 解析失败的每一种原因都要能说给用户听，不能只说「格式错」。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    /// 一句都没匹配上任何句型
    NoPattern,
    /// 句子里认出了场景，但那个词不在场景值域里
    UnknownSceneValue { word: String },
    /// 条件句里提到的槽位没在登记表里
    UnknownSlot { slot: String },
    /// 偏好的型号不在产品库（停产的、写错的、外部型号都归这里）
    UnknownModel { model: String },
    /// 一句话里出现了两个以上的型号，不知道要选哪个
    AmbiguousModel { models: Vec<String> },
    /// 句子太短 / 缺主语
    Empty,
}

impl ParseError {
    pub fn message(&self) -> String {
        match self {
            ParseError::NoPattern => "没读懂这句：支持「某场景优先推荐 某个库内型号」或「某场景优先推荐 2.5G / Wi-Fi 6 / Wi-Fi 7 / 千兆 / 万兆 / PoE / 三层 等可识别参数」".into(),
            ParseError::UnknownSceneValue { word } => {
                format!("「{word}」不是已登记的场景值，可用的是：别墅 / 办公 / 学校 / 酒店 / 商场 / 工厂 / 园区 / 电竞")
            }
            ParseError::UnknownSlot { slot } => format!("「{slot}」不在槽位登记表里，无法作为规则条件"),
            ParseError::UnknownModel { model } => {
                format!("型号 {model} 不在产品库里（停产 / 写错 / 外购型号都不能写成规则）")
            }
            ParseError::AmbiguousModel { models } => {
                format!("一句里出现了多个型号（{}），请一条规则只说一个", models.join(" / "))
            }
            ParseError::Empty => "规则内容为空".into(),
        }
    }
}

/// 场景词 → `scene` 槽位取值（与 `contracts/demand-schema.yaml` 的枚举一致）。
pub const SCENE_WORDS: &[(&str, &str)] = &[
    ("别墅", "residential"),
    ("住宅", "residential"),
    ("家庭", "residential"),
    ("办公", "office"),
    ("写字楼", "office"),
    ("学校", "school"),
    ("校园", "school"),
    ("教室", "school"),
    ("酒店", "hotel"),
    ("客房", "hotel"),
    ("商场", "mall"),
    ("门店", "mall"),
    ("工厂", "factory"),
    ("车间", "factory"),
    ("园区", "campus"),
    ("电竞", "other"),
    ("网咖", "other"),
];

/// 解析所需的「已知事实」：哪些槽位在册、哪些型号在库。
/// 由调用方从登记表与数据库传入——本模块自己去读库就成了第二份真相。
pub struct Known<'a> {
    pub slots: &'a [String],
    pub models: &'a [String],
}

/// 把一句人话解析成规则。成功即「可以使用」；失败给出可读原因。
pub fn parse(text: &str, known: &Known<'_>) -> Result<Preference, ParseError> {
    let t = text.trim();
    if t.is_empty() {
        return Err(ParseError::Empty);
    }

    // 型号先认：出现在句中的、在库的型号。允许带空格差异。
    let found = find_models(t, known.models);
    if found.len() > 1 {
        return Err(ParseError::AmbiguousModel { models: found });
    }
    // 「优先用 X」里的 X 如果在库外，也要报出来（不能因为不在库就当作没写型号）
    let quoted = quote_candidates(t);

    // 条件：句首到「用 / 选 / 优先 / 配」之前的部分；后面是偏好描述
    let (cond_part, prefer_part) = split_sentence(t);
    let mut when: Vec<(String, Vec<String>)> = Vec::new();

    // 场景条件
    let mut scene_hit: Option<&str> = None;
    for (word, value) in SCENE_WORDS {
        if cond_part.contains(word) {
            scene_hit = Some(value);
            break;
        }
    }
    if cond_part.contains("场景") && scene_hit.is_none() {
        // 说了「场景」却找不到已知场景词——这是要认真报的，不能当无条件规则收下
        if let Some(w) = guess_scene_like(&cond_part) {
            return Err(ParseError::UnknownSceneValue { word: w });
        }
    }
    if let Some(v) = scene_hit {
        require_slot(known, "scene")?;
        when.push(("scene".into(), vec![v.to_string()]));
    }

    if when.is_empty() && !cond_part.trim().is_empty() {
        // 有条件但不是场景——目前只支持场景条件，明确拒绝而不是退化成无条件规则
        return Err(ParseError::NoPattern);
    }

    let prefer = match found.first() {
        Some(m) => m.clone(),
        None => {
            // 没点名固定型号：尝试把偏好解析成参数条件（如 2.5G 口或 Wi-Fi 7）
            if let Some(encoded) = parse_attr_prefer(&prefer_part, known) {
                encoded
            } else {
                // 没在库里找到，但句子里像是有个型号（带连字符 / 数字结尾的拉丁词）
                if let Some(m) = quoted.first() {
                    return Err(ParseError::UnknownModel { model: m.clone() });
                }
                return Err(ParseError::NoPattern);
            }
        }
    };

    Ok(Preference { rule_id: String::new(), when, prefer })
}

fn require_slot(known: &Known<'_>, slot: &str) -> Result<(), ParseError> {
    if known.slots.iter().any(|s| s == slot) {
        Ok(())
    } else {
        Err(ParseError::UnknownSlot { slot: slot.into() })
    }
}

/// 句中出现的、在库的型号（去空格比较，保留库里原名）。
fn find_models(text: &str, models: &[String]) -> Vec<String> {
    let norm: String = text.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_uppercase();
    let mut hit = Vec::new();
    for m in models {
        let key: String = m.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_uppercase();
        if key.len() >= 4 && norm.contains(&key) && !hit.contains(m) {
            hit.push(m.clone());
        }
    }
    hit
}

/// 句子里「像型号」的拉丁词（用于把「型号不在库」与「根本没写型号」区分开）。
fn quote_candidates(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for tok in text.split(|c: char| c.is_whitespace() || "，。、；：,;:".contains(c)) {
        let t = tok.trim();
        if t.len() >= 4
            && t.chars().any(|c| c.is_ascii_alphabetic())
            && t.chars().any(|c| c.is_ascii_digit() || c == '-')
        {
            out.push(t.to_string());
        }
    }
    out
}

/// 句子拆成「条件部分」与「偏好部分」：切在最早出现的动作词处。
fn split_sentence(text: &str) -> (String, String) {
    let marks = ["优先用", "优先推荐", "优先", "使用", "推荐", "选", "用", "配"];
    let mut cut = text.len();
    let mut cut_len = 0usize;
    for m in marks {
        if let Some(i) = text.find(m) {
            if i < cut || (i == cut && m.len() > cut_len) {
                cut = i;
                cut_len = m.len();
            }
        }
    }
    (text[..cut].to_string(), text[cut + cut_len..].to_string())
}

/// 偏好的参数条件解析：只认系统已有槽位 / 能力词，识别不了就返回 `None`（不猜，D-415）。
fn parse_attr_prefer(part: &str, known: &Known<'_>) -> Option<String> {
    let trimmed = part.trim_start_matches(|c: char| {
        c.is_whitespace() || "推荐用选使配给：:，,、优先使用".contains(c)
    });
    let low = trimmed.to_lowercase();
    let compact: String = low.chars().filter(|c| !c.is_whitespace()).collect();
    let mut conds: Vec<AttrCond> = Vec::new();
    let mut labels: Vec<String> = Vec::new();

    if compact.contains("2.5g") {
        push_feature(&mut conds, known, "copper_2_5g_ports", 1.0, &mut labels, "2.5G");
    }
    let wifi = if compact.contains("wi-fi7") || compact.contains("wifi7") || compact.contains("802.11be") {
        Some((7u8, "Wi-Fi 7"))
    } else if compact.contains("wi-fi6") || compact.contains("wifi6") || compact.contains("802.11ax") {
        Some((6u8, "Wi-Fi 6"))
    } else if compact.contains("wi-fi5") || compact.contains("wifi5") || compact.contains("802.11ac") {
        Some((5u8, "Wi-Fi 5"))
    } else if compact.contains("wi-fi4") || compact.contains("wifi4") || compact.contains("802.11n") {
        Some((4u8, "Wi-Fi 4"))
    } else {
        None
    };
    if let Some((generation, text)) = wifi {
        push_feature(&mut conds, known, "wifi_standard", f64::from(generation), &mut labels, text);
    }
    if compact.contains("万兆光口") || compact.contains("10g光口") {
        push_feature(&mut conds, known, "fiber_10g_ports", 1.0, &mut labels, "万兆光口");
    } else if compact.contains("万兆电口") || compact.contains("10g电口") {
        push_feature(&mut conds, known, "copper_10g_ports", 1.0, &mut labels, "万兆电口");
    } else if compact.contains("万兆") || compact.contains("10g") {
        push_feature(&mut conds, known, "fiber_10g_ports", 1.0, &mut labels, "万兆");
        push_feature(&mut conds, known, "copper_10g_ports", 1.0, &mut labels, "万兆");
    }
    if compact.contains("千兆光口") {
        push_feature(&mut conds, known, "fiber_ports", 1.0, &mut labels, "千兆光口");
    } else if compact.contains("千兆电口") || compact.contains("ge电口") {
        push_feature(&mut conds, known, "copper_gige_ports", 1.0, &mut labels, "千兆电口");
    } else if compact.contains("千兆") {
        push_feature(&mut conds, known, "copper_gige_ports", 1.0, &mut labels, "千兆");
        push_feature(&mut conds, known, "fiber_ports", 1.0, &mut labels, "千兆");
    }
    if compact.contains("poe") {
        push_feature(&mut conds, known, "poe", 1.0, &mut labels, "PoE");
    }
    if compact.contains("三层") || compact.contains("layer3") {
        push_feature(&mut conds, known, "layer3", 1.0, &mut labels, "三层");
    }
    for slot in known.slots {
        if conds.iter().any(|c| c.slot == *slot) {
            continue;
        }
        if let Some(min) = comparator_after(&compact, slot) {
            let text = format!("{}≥{}", slot, num_text(min));
            push_feature(&mut conds, known, slot, min, &mut labels, &text);
        }
    }
    if conds.is_empty() {
        return None;
    }
    Some(encode_attr(&labels.join(" 或 "), &conds))
}

fn push_feature(
    conds: &mut Vec<AttrCond>,
    known: &Known<'_>,
    slot: &str,
    min: f64,
    labels: &mut Vec<String>,
    label: &str,
) {
    if !known.slots.iter().any(|s| s == slot) {
        return;
    }
    if !conds.iter().any(|c| c.slot == slot) {
        conds.push(AttrCond { slot: slot.to_string(), min });
    }
    if !labels.iter().any(|x| x == label) {
        labels.push(label.to_string());
    }
}

fn num_text(v: f64) -> String {
    if (v.fract()).abs() < 1e-9 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

fn comparator_after(compact: &str, term: &str) -> Option<f64> {
    let pos = compact.find(term)?;
    let rest = &compact[pos + term.len()..];
    let rest = rest.trim_start_matches(|c: char| c.is_whitespace());
    let rest = rest
        .strip_prefix(">=")
        .or_else(|| rest.strip_prefix('≥'))
        .or_else(|| rest.strip_prefix("至少"))
        .or_else(|| rest.strip_prefix("不少于"))
        .or_else(|| rest.strip_prefix('>'))?;
    let num: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    num.parse::<f64>().ok()
}

/// 「场景」二字后有未知词时，把它捞出来报错用。
fn guess_scene_like(cond: &str) -> Option<String> {
    let i = cond.find("场景")?;
    let tail = &cond[..i];
    let tail = tail.trim_end_matches(|c: char| c.is_whitespace() || "在的下当".contains(c));
    let word: String = tail
        .chars()
        .rev()
        .take_while(|c| !c.is_whitespace() && !"，。、；：,;:".contains(*c))
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    // 去掉「在 / 对于」这类引导词：用户看到的是「机房」，不是「在机房」
    let word: String = word.trim_start_matches(['在', '对', '于', '的']).to_string();
    if word.is_empty() {
        None
    } else {
        Some(word)
    }
}

/// 两条规则是否冲突：**条件完全相同、偏好不同**。
/// 条件不同不算冲突（各管一段场景）；偏好相同也不算（重复但结论一致）。
pub fn conflict(new: &Preference, existing: &[Preference]) -> Option<(String, String)> {
    for e in existing {
        if e.rule_id == new.rule_id {
            continue;
        }
        if same_when(&e.when, &new.when) && e.prefer != new.prefer {
            return Some((e.rule_id.clone(), e.prefer.clone()));
        }
    }
    None
}

fn same_when(a: &[(String, Vec<String>)], b: &[(String, Vec<String>)]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let to_map = |v: &[(String, Vec<String>)]| -> BTreeMap<String, Vec<String>> {
        v.iter().cloned().collect()
    };
    let (ma, mb) = (to_map(a), to_map(b));
    ma == mb
}
