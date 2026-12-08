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

use crate::prefer::Preference;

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
            ParseError::NoPattern => "没读懂这句：目前只认「在 X 场景下用 Y」「有 Z 时优先用 Y」这类说法".into(),
            ParseError::UnknownSceneValue { word } => {
                format!("「{word}」不是已登记的场景值，可用的是：别墅 / 办公 / 学校 / 酒店 / 商场 / 工厂 / 园区")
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

    // 条件：句首到「用 / 选 / 优先 / 配」之前的部分
    let cond_part = split_condition(t);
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
            // 没在库里找到，但句子里像是有个型号（带连字符 / 数字结尾的拉丁词）
            if let Some(m) = quoted.first() {
                return Err(ParseError::UnknownModel { model: m.clone() });
            }
            return Err(ParseError::NoPattern);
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

/// 条件部分 = 句子里「用 / 选 / 优先 / 配」之前的部分。
fn split_condition(text: &str) -> String {
    let marks = ["优先用", "优先", "使用", "选", "用", "配"];
    let mut cut = text.len();
    for m in marks {
        if let Some(i) = text.find(m) {
            // 取最靠前的一个切分点，但「优先」在「优先用」里会重复命中，取最短前缀位置即可
            cut = cut.min(i);
        }
    }
    text[..cut].to_string()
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
