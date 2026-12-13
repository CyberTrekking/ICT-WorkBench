//! 补参提问业务化（plans/038 / D-422）：**只问客户能答的生意问题，不问参数名**。
//!
//! 为什么需要这一层：补参的缺口是「引擎要的槽位没值」，但客户不懂「PoE 预算」「上联介质」。
//! 让客户答参数名，等于把引擎该干的活推给客户。正确做法是问「这里做什么用、多大、要不要 WiFi」，
//! 由推导表把答案换成槽位值，推不出来的才问，且一次不超过 3 题。
//!
//! 三条铁律（测试守）：
//! 1. 问题文案不得出现参数名（端口数 / PoE / 上联介质 / 光纤 / 预算 / 带宽）；
//! 2. 能推出来的不问，直接填并标 `Basis::Derived`；
//! 3. 一次最多 `max_questions` 题，按 priority 升序。
//!
//! 与 D-415（判不出就明说缺什么、不猜）的边界：D-415 禁的是**不告知的猜**；
//! 本层在客户答不出时按常见值先配，但必须标 `Basis::Assumed` 且可改——是**告知的假设**。

use std::collections::BTreeMap;

use serde_json::Value;

const BUILTIN: &str = include_str!("../../../config/ask-flow.json");

/// 一个槽位值的来源。界面上要能区分「客户说的」「推出来的」「我们假设的」。
#[derive(Debug, Clone, PartialEq)]
pub enum Basis {
    /// 客户直接答的（问题 id）
    Answered { question: String },
    /// 由其他答案推出来的（推导式说明）
    Derived { from: Vec<String> },
    /// 客户答不出，按常见值先配（必须可改）
    Assumed { why: String },
}

#[derive(Debug, Clone, PartialEq)]
pub struct SlotValue {
    pub slot: String,
    pub value: String,
    pub basis: Basis,
}

#[derive(Debug, Clone, PartialEq)]
pub enum QKind {
    /// 单选
    Choice,
    /// 数量或面积，任填一个
    CountOrArea,
    /// 多台设备各几台
    DeviceCounts { fields: Vec<String> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Opt {
    pub label: String,
    pub value: String,
    /// 选中后直接写进哪些槽位
    pub sets: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    pub id: String,
    pub priority: u32,
    pub text: String,
    pub kind: QKind,
    pub options: Vec<Opt>,
    pub fills: Vec<String>,
    /// 该不该问只看这几个槽位：全都已知就不问。
    /// `fills` 是「答完能填哪些」，范围比 gates 宽——用它判断会一直问下去
    /// （「要不要 WiFi」顺带能填整机速率，速率永远没值，就永远问）。
    pub gates: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct AskFlow {
    pub version: u64,
    pub max_questions: usize,
    pub questions: Vec<Question>,
    pub assumed_defaults: BTreeMap<String, String>,
    /// 每间房点位 / 每工位点位 / 每平米点位 / 富余系数
    pub copper_rule: CopperRule,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CopperRule {
    pub per_room: BTreeMap<String, f64>,
    pub per_workstation: f64,
    pub per_sqm: BTreeMap<String, f64>,
    pub headroom: f64,
}

impl AskFlow {
    pub fn builtin() -> Self {
        Self::from_json(BUILTIN).expect("内置 ask-flow.json 必须可解析")
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        let v: Value = serde_json::from_str(text).map_err(|e| format!("ask-flow.json 非法: {e}"))?;
        let version = v.get("version").and_then(Value::as_u64).unwrap_or(0);
        let max_questions = v
            .get("max_questions")
            .and_then(Value::as_u64)
            .unwrap_or(3) as usize;

        let raw_qs = v
            .get("questions")
            .and_then(Value::as_array)
            .ok_or("缺 questions")?;
        let mut questions = Vec::with_capacity(raw_qs.len());
        for q in raw_qs {
            let kind = if q.get("input").and_then(Value::as_str) == Some("count_or_area") {
                QKind::CountOrArea
            } else if q.get("input").and_then(Value::as_str) == Some("device_counts") {
                QKind::DeviceCounts {
                    fields: q
                        .get("fields")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().filter_map(Value::as_str).map(ToString::to_string).collect())
                        .unwrap_or_default(),
                }
            } else {
                QKind::Choice
            };
            let gates = q
                .get("gates")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(ToString::to_string).collect())
                .unwrap_or_default();
            let options = q
                .get("options")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|o| Opt {
                            label: str_of(o, "label").unwrap_or_default(),
                            value: str_of(o, "value").unwrap_or_default(),
                            sets: o
                                .get("sets")
                                .and_then(Value::as_object)
                                .map(|m| {
                                    m.iter()
                                        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                                        .collect()
                                })
                                .unwrap_or_default(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            questions.push(Question {
                id: str_of(q, "id").ok_or("问题缺 id")?,
                priority: q.get("priority").and_then(Value::as_u64).unwrap_or(99) as u32,
                text: str_of(q, "text").ok_or("问题缺 text")?,
                kind,
                options,
                fills: q
                    .get("fills")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(ToString::to_string).collect())
                    .unwrap_or_default(),
                gates,
            });
        }
        questions.sort_by_key(|q| q.priority);

        let assumed_defaults = v
            .get("assumed_defaults")
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                    .collect()
            })
            .unwrap_or_default();

        let copper_rule = parse_copper(v.get("derive").and_then(|d| d.get("copper_ports")))?;

        Ok(Self {
            version,
            max_questions,
            questions,
            assumed_defaults,
            copper_rule,
        })
    }

    /// 按「还缺哪些槽位」挑问题：命中越多越靠前，同等命中按 priority。
    /// 返回至多 `max_questions` 题。
    pub fn plan(&self, missing: &[&str]) -> Vec<&Question> {
        let mut scored: Vec<(usize, &Question)> = self
            .questions
            .iter()
            .map(|q| {
                let keys: &[String] = if q.gates.is_empty() { &q.fills } else { &q.gates };
                (keys.iter().filter(|f| missing.contains(&f.as_str())).count(), q)
            })
            .filter(|(hits, _)| *hits > 0)
            .collect();
        // 先按业务重要性（priority），再按「能补几个槽位」。
        // 反过来排会出现「楼栋之间要连吗」挤掉「这里是做什么用的」——
        // 前者能补 3 个槽位，后者只补 1 个，但客户答不出场景，后面全是瞎配。
        scored.sort_by(|a, b| a.1.priority.cmp(&b.1.priority).then(b.0.cmp(&a.0)));
        scored.into_iter().take(self.max_questions).map(|(_, q)| q).collect()
    }

    /// 客户选了某题的某个选项 → 得到哪些槽位值。
    pub fn apply_choice(&self, question_id: &str, option_value: &str) -> Vec<SlotValue> {
        let Some(q) = self.questions.iter().find(|q| q.id == question_id) else {
            return Vec::new();
        };
        q.options
            .iter()
            .find(|o| o.value == option_value)
            .map(|o| {
                o.sets
                    .iter()
                    .map(|(slot, val)| SlotValue {
                        slot: slot.clone(),
                        value: val.clone(),
                        basis: Basis::Answered {
                            question: question_id.to_string(),
                        },
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// 由「场所 + 规模」推电口数。规模语义由调用方说明（间 / 工位 / 平米）。
    /// 返回 (值, 推导说明)。推不出返回 None。
    pub fn derive_copper_ports(&self, scene: &str, size: SizeInput) -> Option<(u32, String)> {
        let per = match size {
            SizeInput::Rooms(n) => self.copper_rule.per_room.get(scene).copied().map(|p| p * n as f64),
            SizeInput::Workstations(n) => Some(self.copper_rule.per_workstation * n as f64),
            SizeInput::Sqm(s) => self.copper_rule.per_sqm.get(scene).copied().map(|p| p * s),
        }?;
        if per <= 0.0 {
            return None;
        }
        let with_headroom = (per * self.copper_rule.headroom).ceil();
        Some((
            with_headroom as u32,
            format!("按 {scene} 的常见密度 {} / 单位，富余 {} 倍", per.floor(), self.copper_rule.headroom),
        ))
    }

    /// 客户答不出时：给缺失槽位按常见值先配，全部标 Assumed。
    pub fn assume_for(&self, missing: &[&str]) -> Vec<SlotValue> {
        missing
            .iter()
            .filter_map(|slot| {
                self.assumed_defaults.get(*slot).map(|v| SlotValue {
                    slot: (*slot).to_string(),
                    value: v.clone(),
                    basis: Basis::Assumed {
                        why: "客户未答，按常见情况先配，可改".to_string(),
                    },
                })
            })
            .collect()
    }
}

/// 规模输入的三种口径，由界面决定传哪个。
#[derive(Debug, Clone, Copy)]
pub enum SizeInput {
    Rooms(u32),
    Workstations(u32),
    Sqm(f64),
}

fn str_of(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(ToString::to_string)
}

fn parse_copper(v: Option<&Value>) -> Result<CopperRule, String> {
    let d = v.ok_or("缺 derive.copper_ports")?;
    let map_f64 = |key: &str| -> BTreeMap<String, f64> {
        d.get(key)
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| v.as_f64().map(|x| (k.clone(), x)))
                    .collect()
            })
            .unwrap_or_default()
    };
    Ok(CopperRule {
        per_room: map_f64("per_room"),
        per_workstation: d.get("per_workstation").and_then(Value::as_f64).unwrap_or(1.0),
        per_sqm: map_f64("per_sqm"),
        headroom: d.get("headroom").and_then(Value::as_f64).unwrap_or(1.2),
    })
}

// ── 答案落进需求（N-173-5） ────────────────────────────────────────────────
//
// 在这之前，「问什么」有了、「答了怎么用」没有：`apply_choice` / `derive_copper_ports`
// 全仓只有测试在调，生产路径只打印题目。等于一份体检报告，看完不给你药。
//
// 这里做最小闭环，只落**能可靠落**的三种：
//   1. 场景 → 上下文（规则要用它）；
//   2. 人数 → 每台 AP 带机量（必须除以已知的 AP 台数，绝不把人数直接当带机量）；
//   3. 要不要网线供电 → 给交换层加一条「必须支持 PoE」。
// 落不了的（例如"要 WiFi"但没说几台）**宁可报错停下**，也不替客户编台数。

use serde_json::Value as J;

/// 读答案文件并写进需求，返回落档日志。答案格式：
/// `{"q_place": "hotel", "q_people": "400", "q_poe": "camera"}`
/// 选项值必须与 `config/ask-flow.json` 里的 `value` 一致（不接受中文标签，避免歧义）。
pub fn apply_answers(demand: &mut crate::plan::Demand, path: &str) -> Result<Vec<String>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("读不到 {path}: {e}"))?;
    let v: J = serde_json::from_str(&text).map_err(|e| format!("不是合法 JSON: {e}"))?;
    let obj = v.as_object().ok_or("答案必须是一个对象")?;
    let flow = AskFlow::builtin();
    let mut log = Vec::new();

    for (qid, val) in obj {
        let raw = match val {
            J::String(s) => s.clone(),
            J::Number(n) => n.to_string(),
            other => other.to_string(),
        };
        let Some(q) = flow.questions.iter().find(|q| &q.id == qid) else {
            log.push(format!("{qid}：没有这道题，跳过"));
            continue;
        };
        match qid.as_str() {
            "q_place" => {
                let picked = flow.apply_choice(qid, &raw);
                let Some(sv) = picked.iter().find(|s| s.slot == "scene") else {
                    log.push(format!("{qid}={raw}：不是可选项（可选 {}）", option_values(q)));
                    continue;
                };
                demand.ctx.insert("scene".into(), sv.value.clone());
                log.push(format!("场景 = {}（客户答的）", sv.value));
            }
            "q_people" => {
                let Ok(people) = raw.parse::<f64>() else {
                    log.push(format!("{qid}={raw}：不是数字，跳过"));
                    continue;
                };
                let aps: u32 = demand
                    .lines
                    .iter()
                    .filter(|l| l.class.as_deref() == Some("ap"))
                    .map(|l| l.qty)
                    .sum();
                if aps == 0 {
                    log.push(format!("{qid}={raw}：没有无线层，这条答了也用不上"));
                    continue;
                }
                let per = (people / aps as f64).ceil();
                for l in demand.lines.iter_mut().filter(|l| l.class.as_deref() == Some("ap")) {
                    l.hard.push(ictwb_match::Requirement {
                        slot: "ap_capacity".into(),
                        kind: ictwb_match::Kind::AtLeast(per),
                    });
                }
                log.push(format!(
                    "{people:.0} 人 / {aps} 台 AP → 每台按 {per:.0} 个终端（人不是带机量，折算过）"
                ));
            }
            "q_poe" => {
                if matches!(raw.as_str(), "no" | "none" | "0") {
                    log.push("不走网线供电（客户确认），不做 PoE 校验".into());
                    demand.poe_load_w = None;
                    continue;
                }
                let mut any = false;
                for l in demand.lines.iter_mut() {
                    if matches!(l.class.as_deref(), Some("switch") | Some("chassis")) {
                        if !l.hard.iter().any(|r| r.slot == "poe") {
                            l.hard.push(ictwb_match::Requirement {
                                slot: "poe".into(),
                                kind: ictwb_match::Kind::Present,
                            });
                        }
                        any = true;
                    }
                }
                // 顺便把「供的是什么设备」记进上下文：决定单口功率与整机预算怎么估，
                // 也是规则匹配要用的条件（此前 load_type 在册却没有任何产出路径）。
                let low = raw.to_lowercase();
                let mut kinds: Vec<&str> = Vec::new();
                if raw.contains("摄像") || low.contains("camera") {
                    kinds.push("camera");
                }
                if raw.contains("电话") || low.contains("phone") {
                    kinds.push("phone");
                }
                if raw.contains("门禁") || low.contains("access") {
                    kinds.push("access");
                }
                // round 454（review 452 P3）：这里也在判「是不是 AP」，同样不许把 CAPWAP/MAP 里那两个字母当成 AP。
                if ap_word(&raw) || raw.contains("无线") {
                    kinds.push("ap");
                }
                if !kinds.is_empty() {
                    demand.ctx.insert("load_type".into(), kinds.join("/"));
                    log.push(format!("要供电的设备：{}（客户答的）", kinds.join("、")));
                }
                if any {
                    log.push("交换层要求支持网线供电".into());
                } else {
                    log.push(format!("{qid}={raw}：还没有交换层，先定层再加约束"));
                }

                // N-174-3（T12 实测）：题面问的是「各几台」，但原来只记了「供什么设备」，
                // 台数被扔掉 → poe_load_w 永远是 None → 整单必然 POWER_UNKNOWN 不可交付。
                // 现在按台数 × 各类典型瓦数折算，并**明确标注这是估的、可以改**（D-422）。
                let mut total_w = 0.0_f64;
                let mut parts: Vec<String> = Vec::new();
                for (label, w) in [
                    ("摄像头", 8.0_f64),
                    ("无线 AP", 15.0),
                    ("IP 电话", 7.0),
                    ("门禁", 10.0),
                ] {
                    let keys: &[&str] = match label {
                        "摄像头" => &["摄像头", "camera", "摄像"],
                        "无线 AP" => &["无线 AP", "AP", "ap", "无线"],
                        "IP 电话" => &["IP 电话", "电话", "phone"],
                        _ => &["门禁", "access"],
                    };
                    if let Some(n) = count_near(&raw, keys) {
                        total_w += n * w;
                        parts.push(format!("{label} {n:.0} 台 × {w:.0} W"));
                    }
                }
                if total_w > 0.0 {
                    demand.poe_load_w = Some(total_w);
                    demand.ctx.insert("poe_load_basis".into(), "assumed_watt".into());
                    log.push(format!(
                        "PoE 负载按 {} 估算 = {:.0} W（客户只报了台数；不对就改这一项）",
                        parts.join(" + "),
                        total_w
                    ));
                }
            }
            "q_wifi" => {
                let is_no = matches!(raw.as_str(), "no");
                let has_ap = demand.lines.iter().any(|l| l.class.as_deref() == Some("ap"));
                if is_no {
                    if has_ap {
                        log.push("客户说不要 WiFi，但需求里已有无线层——请先确认要哪一份".into());
                    } else {
                        log.push("不要 WiFi，不配无线".into());
                    }
                } else if !has_ap {
                    return Err(
                        "客户说要 WiFi，但没说几台/多少个房间。台数不能替客户编，请先问清。".into(),
                    );
                } else {
                    log.push("要 WiFi（需求里已有无线层）".into());
                }
            }
            // 「要不要统一管理」：客户答了就要记住，但引擎现在没有 AC 选型能力
            // （库里 137 个 license 全是安全特征库授权，没有 AC 这类设备），
            // 所以只落到上下文、不写判定约束——不假装会配。
            "q_mgmt" => {
                let ac = matches!(raw.as_str(), "ac" | "yes" | "true");
                demand.ctx.insert("need_ac".into(), if ac { "true".into() } else { "false".into() });
                if ac {
                    log.push(
                        "记下要统一管理；但当前不会自动配 AC/无线控制器（库里没有这类设备），需人工加"
                            .into(),
                    );
                } else {
                    log.push("不需要统一管理，各台独立配置".into());
                }
            }
            // 规模题：只认「房间数 / 工位数 / 点位数」这类能直接换算的答案。
            // 面积不换算——多少平米对应几个网口取决于工位密度，那是猜（D-415）。
            "q_size" => {
                let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
                let looks_area = raw.contains('平') || raw.contains('㎡') || raw.to_lowercase().contains("m2");
                if looks_area {
                    log.push(format!(
                        "{qid}={raw}：面积不能直接当网口数（多少平米配几个口取决于工位密度），这条不落，请直接给房间数/工位数"
                    ));
                    continue;
                }
                let Some(n) = digits.parse::<u32>().ok().filter(|n| *n > 0) else {
                    log.push(format!("{qid}={raw}：没读出数量，跳过"));
                    continue;
                };
                match demand.lines.iter_mut().find(|l| {
                    matches!(l.class.as_deref(), Some("switch") | Some("chassis") | Some("gateway"))
                }) {
                    Some(l) => {
                        l.hard.push(ictwb_match::Requirement {
                            slot: "copper_ports".into(),
                            kind: ictwb_match::Kind::AtLeast(n as f64),
                        });
                        log.push(format!(
                            "{n} 个房间/工位 → 至少 {n} 个网口（按每个位置 1 个口推的，现场有富余再改）"
                        ));
                    }
                    None => log.push(format!("{qid}={raw}：还没有有线层，这条先记下不落")),
                }
            }
            // 多办公点互通：记下来，但不自动配 SD-WAN 设备（库里有网关，没有专线/组网设备类）
            "q_sites" => {
                let yes = matches!(raw.as_str(), "yes" | "true" | "有");
                demand.ctx.insert("need_sdwan".into(), if yes { "true".into() } else { "false".into() });
                if yes {
                    log.push(
                        "记下要多点互通；当前不会自动配 SD-WAN/专线设备，按普通出口网关出，跨点组网需人工确认"
                            .into(),
                    );
                } else {
                    log.push("单一办公点，不做跨点组网".into());
                }
            }
            other => log.push(format!("{other}={raw}：暂时没有落值规则，跳过（不假装落了）")),
        }
    }
    Ok(log)
}

fn option_values(q: &Question) -> String {
    q.options
        .iter()
        .map(|o| o.value.clone())
        .collect::<Vec<_>>()
        .join(" / ")
}

/// 从一句话里找某个词附近的台数。中文按字符窗口找，认 `20 台` / `摄像头10` / `ap: 20`。
/// 找不到返回 None —— **不编台数**。
fn count_near(raw: &str, keys: &[&str]) -> Option<f64> {
    let chars: Vec<char> = raw.chars().collect();
    for key in keys {
        let kc: Vec<char> = key.chars().collect();
        if kc.is_empty() || kc.len() > chars.len() {
            continue;
        }
        let mut i = 0;
        while i + kc.len() <= chars.len() {
            if chars[i..i + kc.len()] == kc[..] {
                // 词后 6 字符内优先（「摄像头 10 台」），再看词前 6 字符（「10 台摄像头」）
                if let Some(n) = digits_in(&chars[i + kc.len()..(i + kc.len() + 6).min(chars.len())]) {
                    return Some(n);
                }
                if let Some(n) = digits_in(&chars[i.saturating_sub(6)..i]) {
                    return Some(n);
                }
            }
            i += 1;
        }
    }
    None
}

/// 取窗口里第一段连续数字。窗口里有多个数字时取第一个（「10 台，20 个口」不混）。
fn digits_in(win: &[char]) -> Option<f64> {
    let mut cur = String::new();
    for c in win {
        if c.is_ascii_digit() || (*c == '.' && !cur.is_empty()) {
            cur.push(*c);
        } else if !cur.is_empty() {
            break;
        }
    }
    cur.parse::<f64>().ok().filter(|v| *v > 0.0)
}

/// `AP` 两侧不能是 ASCII 字母——`CAPWAP` / `MAP` 里的 AP 不是无线接入点。
/// （round 454：`nlq.rs` 有 `looks_like_ap`，这里是问句回答那条入口，判据必须同一条。）
fn ap_word(s: &str) -> bool {
    let b: Vec<char> = s.chars().collect();
    for i in 0..b.len() {
        if b[i] == 'A' && i + 1 < b.len() && b[i + 1] == 'P' {
            let left_ok = i == 0 || !b[i - 1].is_ascii_alphabetic();
            let right_ok = i + 2 >= b.len() || !b[i + 2].is_ascii_alphabetic();
            if left_ok && right_ok {
                return true;
            }
        }
    }
    false
}
