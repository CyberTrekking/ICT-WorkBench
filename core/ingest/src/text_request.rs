//! 一段中文需求 → 引擎能吃的需求 JSON（D-447 / D-767）的共享实现。
//!
//! CLI `parse_demand_text` 与 `ictwb-ffi` 的需求解析预览都调用这里——规则先跑、
//! 只在规则拒答/歧义时用内置最小模型归一化再回读同一套规则；不让调用方各写一份。

use ictwb_model_minimal::{BuiltinMinimalModel, InferenceProvider, MODEL_SHA256, MODEL_VERSION};
use serde_json::Value;

use crate::nlq;
use crate::external_cli::{self, ExternalCliConfig, ExternalOutcome};
use crate::local_llm::{self, LocalLlmConfig};
use crate::semantic::{self, LocalModelPaths};

fn attach_ap_stated(obj: &mut serde_json::Value, text: &str) {
    let Some((qty, per)) = nlq::stated_ap_load(text) else {
        return;
    };
    if !obj.get("context").is_some_and(|c| c.is_object()) {
        obj["context"] = serde_json::json!({});
    }
    if let Some(m) = obj["context"].as_object_mut() {
        m.insert("ap_stated_qty".to_string(), serde_json::json!(qty.to_string()));
        m.insert("ap_stated_per_w".to_string(), serde_json::json!(per.to_string()));
    }
}


/// D-900：把自然语言里点名的选定官网参数（如「支持 IPTV」「最大用户数量 500」）落到需求行。
/// 只处理单行需求，避免多设备句里把参数挂错层；值必须在原句可核对，模型不参与。
fn attach_selected_params(obj: &mut serde_json::Value, text: &str) {
    let Some(lines) = obj.get_mut("lines").and_then(|v| v.as_array_mut()) else { return; };
    if lines.len() != 1 {
        return;
    }
    let norm: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).flat_map(|c| c.to_lowercase()).collect();
    let norm_s: String = norm.iter().collect();
    // 先收集所有参数的命中区间（字符下标）：短别名落在长别名里面时让位给长别名，
    // 例如「最大VLAN数量4094」不能同时命中 VLAN 和 最大VLAN数量。
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for e in crate::selected_constraints::ENTRIES {
        for a in e.aliases {
            let mut at = 0usize;
            while let Some(rel) = norm_s[at..].find(a) {
                let bs = at + rel;
                let sc = norm_s[..bs].chars().count();
                spans.push((sc, sc + a.chars().count()));
                at = bs + a.len().max(1);
            }
        }
    }
    for e in crate::selected_constraints::ENTRIES {
        let mut chosen: Option<f64> = None;
        for alias in e.aliases {
            let mut from = 0usize;
            while let Some(rel) = norm_s[from..].find(alias) {
                let start = from + rel;
                let start_c = norm_s[..start].chars().count();
                let end_c = start_c + alias.chars().count();
                let next_boundary = start + norm_s[start..].chars().next().map_or(1, |c| c.len_utf8());
                if spans.iter().any(|&(s, e)| s <= start_c && end_c <= e && (s < start_c || e > end_c)) {
                    from = next_boundary;
                    continue;
                }
                // 纯英文短别名（4G / VLAN）要求词边界，避免在型号或长单词里误命中。
                let ascii_alias = alias.chars().all(|c| c.is_ascii_alphanumeric());
                if ascii_alias {
                    let prev_ascii = start_c > 0 && norm[start_c - 1].is_ascii_alphanumeric();
                    let next_ascii = end_c < norm.len() && norm[end_c].is_ascii_alphanumeric();
                    if prev_ascii || next_ascii { from = next_boundary; continue; }
                }
                let pre: String = norm[start_c.saturating_sub(10)..start_c].iter().collect();
                let alias_positive = ["支持", "需要", "必须"].iter().any(|w| alias.starts_with(w));
                let neg = ["不支持", "不需要", "无需", "没有", "禁止", "不带", "无法"].iter().any(|w| pre.ends_with(w) || pre.contains(w))
                    || (alias_positive && (pre.ends_with('不') || pre.ends_with('未') || pre.ends_with('非')));
                if neg { from = next_boundary; continue; }
                let post: String = norm[end_c..(end_c + 12).min(norm.len())].iter().collect();
                // 计数型：参数名后紧跟数字（允许 ≥ / 为 / 达到 等少量连接字）。
                let mut val = None;
                if !matches!(e.kind, crate::selected_constraints::ValueKind::Bool) {
                    let mut k = 0usize;
                    let chars: Vec<char> = post.chars().collect();
                    while k < chars.len() && k < 5 && matches!(chars[k], '≥' | '>' | ':' | '：' | '为' | '达' | '到' | '约' | '至') { k += 1; }
                    let tail: String = chars[k..].iter().collect();
                    if tail.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                        let num: String = tail.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
                        // 只认紧跟参数名的数：中间隔了逗号/顿号就不是这个参数的取值。
                        if k == 0 || chars[..k].iter().all(|c| !matches!(c, '，' | ',' | '。' | '；' | ';')) {
                            if let Ok(n) = num.parse::<f64>() { val = Some(n); }
                        }
                    }
                }
                // 布尔/支持型：前面写「支持/需要/必须/带/含/要」或后面紧跟「支持」才算。
                if val.is_none() {
                    let positive = alias_positive
                        || ["支持", "需要", "必须", "具备", "带有", "带", "包含", "含", "要求"].iter().any(|w| pre.ends_with(w))
                        || post.starts_with("支持") || post.starts_with("=支持") || post.starts_with("：支持");
                    if positive { val = Some(1.0); }
                }
                if let Some(n) = val {
                    if n > 0.0 {
                        chosen = Some(chosen.map_or(n, |old: f64| old.max(n)));
                    }
                    break;
                }
                from = next_boundary;
            }
            if chosen.is_some() { break; }
        }
        let Some(n) = chosen else { continue; };
        let line = &mut lines[0];
        let (arr_key, field) = if crate::selected_constraints::is_hard(e.slot) { ("hard", "at_least") } else { ("expect", "demand") };
        let arr = line.get_mut(arr_key).and_then(|v| v.as_array_mut());
        if let Some(arr) = arr {
            let exists = arr.iter().any(|x| x.get("slot").and_then(|v| v.as_str()) == Some(e.slot));
            if !exists {
                arr.push(serde_json::json!({"slot": e.slot, field: n}));
            }
        }
    }
}

fn attach_sdwan_context(obj: &mut serde_json::Value, text: &str) {
    if !nlq::wants_sdwan(text) {
        return;
    }
    if !obj.get("context").is_some_and(|c| c.is_object()) {
        obj["context"] = serde_json::json!({});
    }
    if let Some(m) = obj["context"].as_object_mut() {
        m.insert("need_sdwan".to_string(), serde_json::json!("true"));
    }
}

fn profile_from_nlq(n: &nlq::Nlq) -> Value {
    serde_json::json!({
        "scene": n.scene.clone(),
        "rooms": n.rooms,
        "aps": n.aps,
        "ap_is_panel": n.ap_is_panel,
        "wifi": n.wifi,
        "poe": n.poe,
        "outdoor": n.outdoor,
        "cameras": n.cameras,
        "people": n.people,
        "ports": n.ports,
        "units": n.units,
    })
}

pub fn parse_rule(text: &str, cap: &nlq::PortCapacity) -> Parsed {
    let mut human = String::new();
    // D-251：「8+2 口」取第一个数（8 个下联电口），不能把 +2 当成整机 2 口。
    // 只在解析副本上改写，标题与对外提示仍保留用户原文。
    let parse_input = nlq::rewrite_plus_port_spec(text);
    let pt = parse_input.as_str();

    // D-874：多门店组网 + 每店摄像头回传总部上墙，规则优先直接建成三类设备行；
    // 不能走后面的通用清单/场景解析（会把「7 个连锁店」和「每店 7 个摄像头」糊成一条）。
    if let Some(m) = nlq::multi_site_cctv_demand(pt) {
        let mut profile = profile_from_nlq(&nlq::digest(pt));
        profile["cameras"] = serde_json::json!(m.total_cameras);
        profile["stores"] = serde_json::json!(m.stores);
        profile["cameras_per_store"] = serde_json::json!(m.cameras_per_store);
        return Parsed {
            human: m.human,
            kind: ParsedKind::Success,
            obj: Some(m.demand),
            profile,
        };
    }

    // 先看是不是「按层列的清单」。真实案例里这种写法很常见（案例10 就是），
    // 场景解析对它只会抓第一个数字，把几层压成一层。
    // round 529（D-666）：端口归属先按「库里接不接得了」筛。能力表由
    // `scripts/export_port_capacity.py` 从库导出；**没给/读不到就退回旧行为**（不剔人），
    // 不因为少一个文件就把可能接得了的设备排除掉。
    // round 542（T28 P3-529-3）：能力表原来只有显式 `--capacity` 才生效——同一个引擎，
    // 命令行加了表会「按库里接不接得了筛」，产品路径不加就静默退回旧行为，两套口径。
    // 现在默认按 `ICTWB_CAPACITY` 或 `.local/port-capacity.tsv` 找；找不到就在 stderr 明确说一声，
    // **不静默**（读不到的降级与「本来就没必要筛」不是一回事）。
    if let Some((lines, notes)) = nlq::bom_layers_with_capacity(pt, cap) {
        // D-487：把「库外物料」占位层抽出来单列，不参与选型
        let (skip, keep): (Vec<_>, Vec<_>) = lines
            .into_iter()
            .partition(|l| l.get("class").and_then(|v| v.as_str()) == Some("out_of_scope"));
        let mut os: Vec<String> = Vec::new();
        let mut parts: Vec<String> = Vec::new();
        // round 410：超出产品库能力的层（25G/40G/100G…）单列，不和「网线机柜」混在一起。
        let mut beyond: Vec<String> = Vec::new();
        for l in &skip {
            let label = l.get("label").and_then(|v| v.as_str()).unwrap_or("");
            let qty = l.get("qty").and_then(|v| v.as_u64()).unwrap_or(1);
            // round 518：label 里常常已经带着台数（「2 台 100G 交换机」），再拼「× 2」就成了
            // 「2 台 100G 交换机 × 2」——同一个数说了两遍，读者会以为要买 4 台。
            let item = if label.chars().any(|c| c.is_ascii_digit()) && label.contains('台') {
                label.to_string()
            } else {
                format!("{label} × {qty}")
            };
            // 电源模块/板卡/引擎是**随主机配套**的配件，不是要另买的东西（R-06 配件不单独推荐）
            // D-493：光模块**不属于**这一类——它是单独计价、要按光口数量配的（案例 3 光模块
            // 花了 64,000，占整单 38%）。把它塞进「不单独计价」等于白送，漏一笔大钱。
            if nlq::layer_beyond_capacity(label) {
                beyond.push(item);
            } else if label.contains("光模块") || label.contains("SFP") {
                os.push(item);
            } else if ["电源模块", "电源", "板卡", "引擎", "模块", "授权"].iter().any(|k| label.contains(k)) {
                parts.push(item);
            } else {
                os.push(item);
            }
        }
        human.push_str(&format!("【识别为按层清单】{} 层（每层按端口数与介质选型）\n", keep.len()));
        if !parts.is_empty() {
            human.push_str(&format!("  · 随主机配套的配件（不单独计价）：{}\n", parts.join("、")));
        }
        if !beyond.is_empty() {
            human.push_str(&format!(
                "  · 超出产品库能力（需单独立项 / 另行选购，不是「再买一台」就行）：{}\n",
                beyond.join("、")
            ));
        }
        if !os.is_empty() {
            human.push_str(&format!("  · 另需采购（库里没有）：{}\n", os.join("、")));
        }
        for n in &notes {
            human.push_str(&format!("  · {n}\n"));
        }
        // round 402：多台的层把「每台 / 合计」怎么读的当面说清（结果页照抄这句）。
        for l in &keep {
            if let Some(b) = l.get("port_basis").and_then(|v| v.as_str()) {
                human.push_str(&format!("  · 口径：{b}\n"));
            }
        }
        // round 415：主备层单列一行。埋在 JSON 字段里等于没写——人看的是屏幕，
        // 而这句决定「两台都买、但容量只算一台」会不会被当成少配。
        let standby: Vec<&str> = keep
            .iter()
            .filter(|l| l.get("redundancy").and_then(|v| v.as_str()) == Some("active_standby"))
            .filter_map(|l| l.get("label").and_then(|v| v.as_str()))
            .collect();
        if !standby.is_empty() {
            human.push_str(&format!(
                "  · 主备：{} —— 两台都要买，容量只按单台算（不是按台数翻倍）\n",
                standby.join("、")
            ));
        }
        let mut obj = serde_json::json!({"title": text.trim(), "lines": keep});
        // D-493：「满配光模块等全套」写在规格段里，决定模块按每口配还是按链路配
        if ["满配光模块", "配齐光模块", "光模块全套", "满配SFP", "满配光", "配齐光"]
            .iter()
            .any(|k| text.contains(k))
        {
            obj["context"] = serde_json::json!({"modules": "full"});
        }
        // round 579：客户写明「20 台摄像头，每台 8 W」——负载带进 demand，
        // 否则 PoE 预算环节只能说「型号参数里没有受电功率」，等于把他说过的数丢了。
        if let Some(w) = nlq::stated_terminal_load(text) {
            obj["poe_load_w"] = serde_json::json!(w);
            let mut ctx = obj["context"].clone();
            if !ctx.is_object() {
                ctx = serde_json::json!({});
            }
            ctx["poe_load_basis"] = serde_json::json!("stated_per_unit_w");
            obj["context"] = ctx;
        }
        // D-523：解析阶段的提示（框式按机框处理、小口数写框式、板卡规格取自下一段……）
        // 原来只在解析窗口打屏，进不了 plan_network 的结果页——交付时等于没说。
        // 写进 demand JSON 带下去，由结果页原样打印。
        // D-524（round 182 P2）：没有提示也要写空数组。原来无提示就整个字段不写，
        // plan_network 读不到就静默跳过——旧文件/手工 JSON 一跑，「解析提示 0 条」
        // 分不清是「本来没提示」还是「提示在这一步丢了」。
        // round 548（T28 P3-542-1）：`＠未挂：` 开头的提示（纯端口尾巴挂不上任何设备）
        // 结构化带进 `unattached_ports`，方案页的缺口区要列，不能只在解析提示里说一句。
        let (un, rest): (Vec<String>, Vec<String>) =
            notes.into_iter().partition(|n| n.starts_with("＠未挂："));
        obj["parse_notes"] = serde_json::json!(rest);
        if !un.is_empty() {
            obj["unattached_ports"] = serde_json::json!(un
                .into_iter()
                .map(|n| n.trim_start_matches("＠未挂：").to_string())
                .collect::<Vec<_>>());
        }
        let mut oos = os.clone();
        if !parts.is_empty() {
            oos.extend(parts.iter().map(|p| format!("（配件，随主机配）{p}")));
        }
        if !oos.is_empty() {
            obj["out_of_scope"] = serde_json::json!(oos);
        }
        if !beyond.is_empty() {
            obj["beyond_capacity"] = serde_json::json!(beyond);
        }
        attach_ap_stated(&mut obj, text);
        attach_sdwan_context(&mut obj, text);
        attach_selected_params(&mut obj, text);
        let profile_n = nlq::digest(pt);
        return Parsed {
            human,
            kind: ParsedKind::Success,
            obj: Some(obj),
            profile: profile_from_nlq(&profile_n),
        };
    }

    let n = nlq::digest(pt);
    let profile = profile_from_nlq(&n);
    // round 584：先算需求再打印核对清单——两段话不能自相矛盾。
    // 「交换机 6 台」这类只写了台数、没写端口的句子，`hits` 是空的，于是清单第一行说
    // 「没有认出任何可配单的信息」，紧接着【配不出来】又说「你写了 6 台交换机」——
    // 客户会以为引擎前后打架。真读到了设备台数就必须承认读到。
    let res = nlq::to_demand(&n, pt.trim());
    let explain = match &res {
        Err(e) => nlq::explain_after_refusal(&n, e),
        Ok(v) => nlq::explain_for_demand(&n, v),
    };
    human.push_str("【读到了什么】\n");
    human.push_str(&explain);

    match res {
        Ok(mut v) => {
            attach_ap_stated(&mut v, text);
            attach_sdwan_context(&mut v, text);
            attach_selected_params(&mut v, text);
            v["title"] = serde_json::json!(text.trim());
            Parsed { human, kind: ParsedKind::Success, obj: Some(v), profile }
        }
        Err(e) => {
            human.push_str(&format!("\n【配不出来】{e}\n"));
            human.push_str("请补一句：要配无线还是要配有线、大概多少个点。\n");
            Parsed {
                human,
                kind: ParsedKind::Refused(e.to_string()),
                obj: None,
                profile: serde_json::json!({}),
            }
        }
    }
}

pub struct Parsed {
    pub human: String,
    pub kind: ParsedKind,
    pub obj: Option<Value>,
    /// 自然语言解析出的结构化画像（只含规则明确读到的字段），供 UI 预填「完善需求」。
    pub profile: Value,
}

pub enum ParsedKind {
    Success,
    Refused(String),
}

/// 读取端口能力表：显式路径优先，否则 `ICTWB_CAPACITY` / `.local/port-capacity.tsv`。
/// 返回（能力表, 提示文案）；读不到/读失败时提示文案非空，行为与 CLI 旧路径一致（不静默）。
pub fn load_capacity(explicit: Option<&str>) -> (nlq::PortCapacity, Option<String>) {
    let default_cap = std::env::var("ICTWB_CAPACITY")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| crate::paths::resolve_repo_relative(".local/port-capacity.tsv"));
    let cap_path = explicit.map(std::path::PathBuf::from).or_else(|| {
        if default_cap.is_file() {
            Some(default_cap.clone())
        } else {
            None
        }
    });
    match cap_path.as_ref().map(|p| p.to_str().unwrap_or("")) {
        Some(p) => match nlq::PortCapacity::load(std::path::Path::new(p)) {
            Ok(c) => (c, None),
            Err(e) => (
                nlq::PortCapacity::default(),
                Some(format!("能力表读不了（{e}）——本轮按不剔人处理")),
            ),
        },
        None => (
            nlq::PortCapacity::default(),
            Some(format!(
                "能力表没配（{} 不在，也没给 --capacity）——本轮不按「库里接不接得了」筛端口归属",
                default_cap.display()
            )),
        ),
    }
}

fn candidate_requires_port(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let mut j = i;
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1;
            }
            let look: String = chars[j..].iter().take(16).collect();
            if look.contains('口') || look.contains("接口") {
                return true;
            }
            i = j;
        } else {
            i += 1;
        }
    }
    false
}

fn candidate_requires_poe(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let negated = ["不支持poe", "不要poe", "不含poe", "无poe", "禁用poe", "非poe"];
    if negated.iter().any(|n| lower.contains(n)) {
        return false;
    }
    lower.contains("poe") || text.contains("供电")
}

fn output_has_port(obj: &Value) -> bool {
    let mut found = false;
    if let Some(lines) = obj.get("lines").and_then(|v| v.as_array()) {
        for line in lines {
            for key in ["hard", "expect"] {
                if let Some(arr) = line.get(key).and_then(|v| v.as_array()) {
                    for item in arr {
                        if let Some(slot) = item.get("slot").and_then(|v| v.as_str()) {
                            let s = slot.to_ascii_lowercase();
                            if s.contains("port") || s.contains("fiber") || s.contains("copper") || s.contains("sfp") || s.contains("optical") {
                                found = true;
                            }
                        }
                    }
                }
            }
        }
    }
    found
}

fn output_has_poe(obj: &Value) -> bool {
    let mut found = false;
    if let Some(lines) = obj.get("lines").and_then(|v| v.as_array()) {
        for line in lines {
            for key in ["hard", "expect"] {
                if let Some(arr) = line.get(key).and_then(|v| v.as_array()) {
                    for item in arr {
                        if let Some(slot) = item.get("slot").and_then(|v| v.as_str()) {
                            if slot.to_ascii_lowercase().contains("poe") {
                                found = true;
                            }
                        }
                    }
                }
            }
        }
    }
    found
}

pub(crate) fn uncovered_constraint(candidate: &str, obj: &Value) -> Option<&'static str> {
    if candidate_requires_port(candidate) && !output_has_port(obj) {
        return Some("uncovered_port_constraint");
    }
    if candidate_requires_poe(candidate) && !output_has_poe(obj) {
        return Some("uncovered_poe_constraint");
    }
    None
}


/// 解析结果：成功（含是否经模型归一化的可观测摘要行）或拒答/回退。
pub enum TextParseOutcome {
    Parsed {
        human: String,
        demand: Value,
        normalization_line: Option<String>,
        profile: Value,
    },
    Refused {
        human: String,
        normalization_line: Option<String>,
        error: String,
    },
}

#[derive(Clone)]
enum CachedOutcome {
    Parsed {
        human: String,
        demand: Value,
        normalization_line: Option<String>,
        profile: Value,
    },
    Refused {
        human: String,
        normalization_line: Option<String>,
        error: String,
    },
}

impl CachedOutcome {
    fn into_outcome(self) -> TextParseOutcome {
        match self {
            CachedOutcome::Parsed { human, demand, normalization_line, profile } => {
                TextParseOutcome::Parsed { human, demand, normalization_line, profile }
            }
            CachedOutcome::Refused { human, normalization_line, error } => {
                TextParseOutcome::Refused { human, normalization_line, error }
            }
        }
    }
}

/// 用户点「用外部 CLI 重新解析」成功后，本进程内缓存该句的外部结果：
/// 后续生成方案 / 导出重复调用 `parse_text` 时直接复用，保证同一句需求口径一致。
static FORCED_EXTERNAL_CACHE: std::sync::OnceLock<std::sync::Mutex<Option<(String, CachedOutcome)>>> = // legacy-ok: OnceLock 进程内同步缓存，持锁期间无 await
    std::sync::OnceLock::new();

fn cache_forced_external(text: &str, outcome: &TextParseOutcome) {
    let entry = match outcome {
        TextParseOutcome::Parsed { human, demand, normalization_line, profile } => CachedOutcome::Parsed {
            human: human.clone(),
            demand: demand.clone(),
            normalization_line: normalization_line.clone(),
            profile: profile.clone(),
        },
        TextParseOutcome::Refused { human, normalization_line, error } => CachedOutcome::Refused {
            human: human.clone(),
            normalization_line: normalization_line.clone(),
            error: error.clone(),
        },
    };
    let cache = FORCED_EXTERNAL_CACHE.get_or_init(|| std::sync::Mutex::new(None)); // legacy-ok: OnceLock 进程内同步缓存，持锁期间无 await
    if let Ok(mut slot) = cache.lock() {
        *slot = Some((text.trim().to_string(), entry));
    }
}

fn cached_forced_external(text: &str) -> Option<TextParseOutcome> {
    if !ExternalCliConfig::load_default().active() && !LocalLlmConfig::load_default().active() {
        return None;
    }
    let cache = FORCED_EXTERNAL_CACHE.get_or_init(|| std::sync::Mutex::new(None)); // legacy-ok: OnceLock 进程内同步缓存，持锁期间无 await
    let guard = cache.lock().ok()?;
    match guard.as_ref() {
        Some((cached_text, entry)) if cached_text == text.trim() => Some(entry.clone().into_outcome()),
        _ => None,
    }
}

/// 供 plan_preview 在带「补充说明」时复用当前原句已缓存的外部解析口径（不把补充说明拼进缓存 key）。
pub fn cached_forced_external_outcome(text: &str) -> Option<TextParseOutcome> {
    cached_forced_external(text)
}

fn join_external_line(external: Option<String>, stage: Option<String>) -> Option<String> {
    match (external, stage) {
        (Some(a), Some(b)) => Some(format!("{a}\n{b}")),
        (Some(a), None) => Some(a),
        (None, b) => b,
    }
}

/// 清空进程内「强制外部解析」缓存（测试 / 用户关闭外部 CLI 时使用）。
pub fn clear_forced_external_cache() {
    let cache = FORCED_EXTERNAL_CACHE.get_or_init(|| std::sync::Mutex::new(None)); // legacy-ok: OnceLock 进程内同步缓存，持锁期间无 await
    if let Ok(mut slot) = cache.lock() {
        *slot = None;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExternalRun {
    Disabled,
    Auto,
    Force,
}

fn external_outcome_to_parse(out: ExternalOutcome) -> Option<TextParseOutcome> {
    match out {
        ExternalOutcome::Parsed { human, demand, profile, line } => Some(TextParseOutcome::Parsed {
            human,
            demand,
            normalization_line: Some(line),
            profile,
        }),
        ExternalOutcome::Clarify { human, line, error } => Some(TextParseOutcome::Refused {
            human,
            normalization_line: Some(line),
            error,
        }),
        ExternalOutcome::Fallback { .. } => None,
    }
}

/// 完整入口：规则先跑；规则拒答时才调用内置归一化层（D-767）再回读同一套规则；
/// 仍拒答且随包本地语义模型可用时，走 D-876 固定字段抽取 → 原句核对 → 确定性建单 / 明确追问。
/// 外部大模型 CLI 只在用户主动点「用大模型重新解析」时调用（即使规则能解析也先走外部 CLI），
/// 外部结果必须经原句数字/证据校验后才交给规则引擎。
/// 与 CLI 的 stdout / exit code 口径一一对应，返回结构化结果供 FFI/UI 只读展示。
pub fn parse_text(text: &str, cap: &nlq::PortCapacity) -> TextParseOutcome {
    parse_text_inner(text, cap, None, ExternalRun::Auto)
}

/// 测试 / 本地验证用：显式指定本地模型可执行文件与权重，不依赖环境变量或随包布局。
pub fn parse_text_with_local_model(
    text: &str,
    cap: &nlq::PortCapacity,
    paths: &LocalModelPaths,
) -> TextParseOutcome {
    parse_text_inner(text, cap, Some(paths), ExternalRun::Disabled)
}

/// 用户主动点「用大模型重新解析」：即使规则能直接解析，也先调用已启用的外部 CLI；
/// 未启用外部 CLI 但接入了本机大模型时改走本机大模型；失败再回退原规则/本地兜底。
/// 成功后写入进程内缓存，供后续生案/导出复用同一口径。
pub fn parse_text_forced_external(text: &str, cap: &nlq::PortCapacity) -> TextParseOutcome {
    parse_text_inner(text, cap, None, ExternalRun::Force)
}

fn parse_text_inner(
    text: &str,
    cap: &nlq::PortCapacity,
    semantic_override: Option<&LocalModelPaths>,
    external_run: ExternalRun,
) -> TextParseOutcome {
    if external_run == ExternalRun::Auto {
        if let Some(cached) = cached_forced_external(text) {
            return cached;
        }
        // 改文本即失效：任何与缓存 key 不同的自动解析都清掉旧句缓存，避免 A→B→A 旧结果复活。
        clear_forced_external_cache();
    }
    let mut forced_external_line: Option<String> = None;
    if matches!(external_run, ExternalRun::Force) {
        clear_forced_external_cache();
    }
    if external_run == ExternalRun::Force {
        let cfg = ExternalCliConfig::load_default();
        let out = if cfg.active() {
            external_cli::try_external(text, cap, &cfg, true)
        } else {
            let local_cfg = LocalLlmConfig::load_default();
            if local_cfg.active() {
                local_llm::try_local_llm(text, cap, &local_cfg)
            } else {
                None
            }
        };
        if let Some(out) = out {
            match out {
                ExternalOutcome::Fallback { line } => forced_external_line = Some(line),
                other => {
                    let outcome = external_outcome_to_parse(other).expect("parsed/clarify convert");
                    cache_forced_external(text, &outcome);
                    return outcome;
                }
            }
        }
    }

    let first = parse_rule(text, cap);
    if matches!(first.kind, ParsedKind::Success) {
        let demand = first.obj.expect("success parsed must carry obj");
        return TextParseOutcome::Parsed {
            human: first.human,
            demand,
            normalization_line: forced_external_line,
            profile: first.profile,
        };
    }

    // ---- 阶段 1：内置最小改写器（D-767），保持原有输出逐字节不变 ----
    let builtin = match run_builtin_normalizer(text, cap, &first) {
        BuiltinStage::Parsed { human, demand, normalization_line, profile } => {
            return TextParseOutcome::Parsed {
                human,
                demand,
                normalization_line: join_external_line(forced_external_line, normalization_line),
                profile,
            };
        }
        BuiltinStage::Refused { human, normalization_line, error, reason } => {
            (human, normalization_line, error, reason)
        }
    };
    let (builtin_human, builtin_line, builtin_error, builtin_reason) = builtin;

    // ---- 阶段 2：本地语义兜底（D-876；接入本机大模型时优先走本机大模型）----
    let local_stage = if semantic_override.is_none() {
        match try_local_llm_stage(text, cap) {
            Some(stage) => stage,
            None => try_semantic_fallback(text, semantic_override, &builtin_reason),
        }
    } else {
        try_semantic_fallback(text, semantic_override, &builtin_reason)
    };
    let external_line: Option<String> = forced_external_line;
    let local_not_parsed = match local_stage {
        SemanticStage::Parsed { human, demand, profile, line } => {
            return TextParseOutcome::Parsed {
                human,
                demand,
                normalization_line: join_external_line(external_line.clone(), Some(line)),
                profile,
            };
        }
        SemanticStage::Clarify { human, line, error } => {
            return TextParseOutcome::Refused {
                human,
                normalization_line: join_external_line(external_line.clone(), Some(line)),
                error,
            };
        }
        other => other,
    };
    match local_not_parsed {
        SemanticStage::NotAttempted => TextParseOutcome::Refused {
            human: builtin_human,
            normalization_line: external_line.or(builtin_line),
            error: builtin_error,
        },
        SemanticStage::Fallback { line } => TextParseOutcome::Refused {
            human: builtin_human,
            normalization_line: Some(external_line.unwrap_or(line)),
            error: builtin_error,
        },
        _ => unreachable!("parsed/clarify already returned"),
    }
}

enum BuiltinStage {
    Parsed {
        human: String,
        demand: Value,
        normalization_line: Option<String>,
        profile: Value,
    },
    Refused {
        human: String,
        normalization_line: Option<String>,
        error: String,
        reason: String,
    },
}

fn run_builtin_normalizer(text: &str, cap: &nlq::PortCapacity, first: &Parsed) -> BuiltinStage {
    let model = BuiltinMinimalModel::new();
    let normalized = match model.normalize(text) {
        Ok(n) => n,
        Err(e) => {
            let line = format!(
                "【模型归一化】结果=回退 rule_result=skipped fallback_reason={e} model={MODEL_VERSION} sha256={MODEL_SHA256} 原文={text} 候选改写=-"
            );
            return BuiltinStage::Refused {
                human: first.human.clone(),
                normalization_line: Some(line),
                error: e.to_string(),
                reason: format!("内置归一化：{e}"),
            };
        }
    };

    let second = parse_rule(&normalized.normalized, cap);
    match second.kind {
        ParsedKind::Success => {
            let mut obj = second.obj.expect("success parsed must carry obj");
            if let Some(reason) = uncovered_constraint(&normalized.normalized, &obj) {
                let line = format!(
                    "【模型归一化】结果=回退 rule_result=coverage_failed fallback_reason={reason} model={} sha256={} 原文={} 候选改写={}",
                    normalized.model_version, normalized.model_sha256, text, normalized.normalized
                );
                return BuiltinStage::Refused {
                    human: first.human.clone(),
                    normalization_line: Some(line),
                    error: reason.to_string(),
                    reason: format!("内置归一化：{reason}"),
                };
            }
            obj["title"] = serde_json::json!(text.trim());
            obj["normalization"] = serde_json::json!({
                "original_text": text,
                "normalized_text": normalized.normalized,
                "model_version": normalized.model_version,
                "model_sha256": normalized.model_sha256,
                "rule_result": "reparsed_ok",
                "fallback_reason": Value::Null,
            });
            let line = format!(
                "【模型归一化】结果=已采用 rule_result=reparsed_ok fallback_reason=无 model={} sha256={} 原文={} 改写={}",
                normalized.model_version, normalized.model_sha256, text, normalized.normalized
            );
            BuiltinStage::Parsed {
                human: second.human,
                demand: obj,
                normalization_line: Some(line),
                profile: second.profile,
            }
        }
        ParsedKind::Refused(reason) => {
            let line = format!(
                "【模型归一化】结果=回退 rule_result=reparse_failed fallback_reason={reason} model={} sha256={} 原文={} 候选改写={}",
                normalized.model_version, normalized.model_sha256, text, normalized.normalized
            );
            BuiltinStage::Refused {
                human: first.human.clone(),
                normalization_line: Some(line),
                error: reason.clone(),
                reason: format!("内置归一化：{reason}"),
            }
        }
    }
}

enum SemanticStage {
    /// 随包本地模型不可用：保持 D-767 原回退结果（不增加 Noise）。
    NotAttempted,
    Fallback { line: String },
    Parsed { human: String, demand: Value, profile: Value, line: String },
    Clarify { human: String, line: String, error: String },
}

fn humanize_rejected(rejected: &[String]) -> String {
    rejected
        .iter()
        .map(|s| {
            let item = if let Some(rest) = s.strip_prefix("stores:") {
                format!("门店数量：{rest}")
            } else if let Some(rest) = s.strip_prefix("cameras_per_store:") {
                format!("每店摄像头数量：{rest}")
            } else if let Some(rest) = s.strip_prefix("cameras_total:") {
                format!("摄像头合计：{rest}")
            } else if let Some(rest) = s.strip_prefix("cameras:") {
                format!("摄像头总路数：{rest}")
            } else if let Some(rest) = s.strip_prefix("wan_mbps:") {
                format!("宽带速率：{rest}")
            } else {
                s.clone()
            };
            item.replace("模型", "模型猜的")
        })
        .collect::<Vec<_>>()
        .join("；")
}

fn semantic_fallback_line(result: &str, model_sha: &str, reason: &str, builtin_reason: &str, text: &str) -> String {
    format!(
        "【本地语义兜底】结果={result} fallback_reason={reason} model={} sha256={model_sha} 前级={builtin_reason} 原文={text}",
        semantic::MODEL_VERSION
    )
}

/// D-908：接入本机大模型时，规则 + 内置归一化仍失败就优先用它；不可用/回退时
/// 继续走原随包 0.8B 兜底，保证功能不倒退。
fn try_local_llm_stage(text: &str, cap: &nlq::PortCapacity) -> Option<SemanticStage> {
    let cfg = LocalLlmConfig::load_default();
    if !cfg.active() {
        return None;
    }
    match local_llm::try_local_llm(text, cap, &cfg)? {
        ExternalOutcome::Parsed { human, demand, profile, line } => {
            Some(SemanticStage::Parsed { human, demand, profile, line })
        }
        ExternalOutcome::Clarify { human, line, error } => {
            Some(SemanticStage::Clarify { human, line, error })
        }
        ExternalOutcome::Fallback { .. } => None,
    }
}

fn try_semantic_fallback(
    text: &str,
    semantic_override: Option<&LocalModelPaths>,
    builtin_reason: &str,
) -> SemanticStage {
    let paths = match semantic_override {
        Some(p) => p.clone(),
        None => match semantic::resolve_local_model() {
            Ok(p) => p,
            // 没有随包本地模型：保持原规则/内置改写器的回退表现，不改变既有拒答文案。
            Err(_) => return SemanticStage::NotAttempted,
        },
    };
    let expected = if semantic_override.is_some() { None } else { Some(semantic::MODEL_SHA256) };
    let run = match semantic::run_local_model(text, &paths, expected, semantic::SEMANTIC_TIMEOUT) {
        Ok(r) => r,
        Err(e) => {
            return SemanticStage::Fallback {
                line: semantic_fallback_line("回退", "-", e.reason(), builtin_reason, text),
            };
        }
    };
    let verified = semantic::verify_against_text(text, &run.extraction);
    if semantic::looks_like_multi_site_cctv(text) {
    if let (Some(stores), Some(per)) = (verified.stores, verified.cameras_per_store) {
        // 原句核对通过：只信原句独立读数，行结构由确定性引擎固定生成（模型不写业务行）。
        let Some(m) = nlq::multi_site_cctv_demand_with_counts(text, stores, per) else {
            return SemanticStage::Fallback {
                line: semantic_fallback_line("回退", &run.model_sha256, "counts_invalid", builtin_reason, text),
            };
        };
        let total = m.total_cameras;
        let mut demand = m.demand;
        demand["semantic_extraction"] = serde_json::json!({
            "original_text": text,
            "model_version": semantic::MODEL_VERSION,
            "model_sha256": run.model_sha256,
            "model_intent": run.extraction.intent,
            "stores": stores,
            "cameras_per_store": per,
            "cameras_total": total,
            "model_rejected": verified.rejected,
            "model_total_recomputed": verified.model_total_mismatch,
            "rule_result": "semantic_verified_ok",
            "fallback_reason": Value::Null,
        });
        let mut profile = profile_from_nlq(&nlq::digest(text));
        profile["cameras"] = serde_json::json!(total);
        profile["stores"] = serde_json::json!(stores);
        profile["cameras_per_store"] = serde_json::json!(per);
        let line = format!(
            "【本地语义兜底】结果=已采用 rule_result=verified_ok model={} sha256={} 门店={} 每店摄像头={} 合计={} 原句核对=通过{} model_intent={} 前级={} 原文={}",
            semantic::MODEL_VERSION,
            run.model_sha256,
            stores,
            per,
            total,
            if verified.rejected.is_empty() { String::new() } else { format!("（丢弃模型字段：{}）", verified.rejected.join("；")) },
            run.extraction.intent,
            builtin_reason,
            text
        );
        return SemanticStage::Parsed { human: m.human, demand, profile, line };
    }
    }

    // 单分支 / 跨城异地组网摄像头回传（D-876 扩展）：只认原句核对过的摄像头总路数与宽带速率。
    if let Some(cameras) = verified.cross_site_cameras {
        if semantic::looks_like_cross_site_cctv(text) {
            let m = match nlq::cross_site_cctv_demand_with_counts(
                text,
                cameras,
                verified.wan_mbps,
                verified.cross_site_cameras_fuzzy,
            ) {
                Some(m) => m,
                None => {
                    return SemanticStage::Fallback {
                        line: semantic_fallback_line(
                            "回退",
                            &run.model_sha256,
                            "counts_invalid",
                            builtin_reason,
                            text,
                        ),
                    };
                }
            };
            let total = m.cameras;
            let wan = verified.wan_mbps;
            let fuzzy = verified.cross_site_cameras_fuzzy;
            let model_total_recomputed = run.extraction.cameras_total.is_some_and(|t| t != total);
            let mut demand = m.demand;
            demand["semantic_extraction"] = serde_json::json!({
                "original_text": text,
                "model_version": semantic::MODEL_VERSION,
                "model_sha256": run.model_sha256,
                "model_intent": run.extraction.intent,
                "cameras": total,
                "cameras_fuzzy_lower_bound": fuzzy,
                "wan_mbps": wan,
                "model_rejected": verified.rejected,
                "model_total_recomputed": model_total_recomputed,
                "rule_result": "semantic_verified_ok",
                "fallback_reason": Value::Null,
            });
            let mut profile = profile_from_nlq(&nlq::digest(text));
            profile["cameras"] = serde_json::json!(total);
            profile["cross_site_cctv"] = serde_json::json!(true);
            if fuzzy {
                profile["cameras_fuzzy_lower_bound"] = serde_json::json!(true);
            }
            let fuzzy_note = if fuzzy {
                format!("（原话「{}多个」，按 {} 路下限核对）", total, total)
            } else {
                String::new()
            };
            let wan_note = match wan {
                Some(rate) => format!("{rate} Mbps"),
                None => "未写".to_string(),
            };
            let line = format!(
                "【本地语义兜底】结果=已采用 rule_result=verified_ok model={} sha256={} 摄像头={}{} 宽带={} 原句核对=通过{} model_intent={} 前级={} 原文={}",
                semantic::MODEL_VERSION,
                run.model_sha256,
                total,
                fuzzy_note,
                wan_note,
                if verified.rejected.is_empty() { String::new() } else { format!("（丢弃模型字段：{}）", verified.rejected.join("；")) },
                run.extraction.intent,
                builtin_reason,
                text
            );
            return SemanticStage::Parsed { human: m.human, demand, profile, line };
        }
    }

    // 没凑齐可核对的数字：只有在原句明显是多门店摄像头回传/组网需求时才明确追问，绝不猜数。
    if semantic::looks_like_multi_site_cctv(text) {
        let mut missing = Vec::new();
        if verified.stores.is_none() {
            missing.push("门店数量（一共几家门站 / 分店）");
        }
        if verified.cameras_per_store.is_none() {
            missing.push("每家门店的摄像头数量（每店几路）");
        }
        let rejected_note = if verified.rejected.is_empty() {
            String::new()
        } else {
            format!("\n  · 模型给的数字与原句对不上，已丢弃：{}", humanize_rejected(&verified.rejected))
        };
        let human = format!(
            "【需要补充数量】识别到是多门店摄像头回传/组网需求，但原句里没有核对到：{}。{}\n请补充：{}（例如「7家连锁门店，每店6路摄像头，画面传回总部上墙」）。\n模型只做候选抽取，缺数字不会替你猜，暂不生成清单。\n",
            missing.join("、"),
            rejected_note,
            missing.join("、")
        );
        let reason_key = if verified.stores.is_none() && verified.cameras_per_store.is_none() {
            "missing_stores_and_cameras_per_store"
        } else if verified.stores.is_none() {
            "missing_stores"
        } else {
            "missing_cameras_per_store"
        };
        let line = format!(
            "【本地语义兜底】结果=追问 rule_result=missing_fields missing={reason_key} model={} sha256={} 门店={:?} 每店摄像头={:?} 丢弃模型字段={} 前级={} 原文={}",
            semantic::MODEL_VERSION,
            run.model_sha256,
            verified.stores,
            verified.cameras_per_store,
            if verified.rejected.is_empty() { "无".to_string() } else { verified.rejected.join("；") },
            builtin_reason,
            text
        );
        let ask = format!(
            "识别到多门店摄像头回传/组网需求，但原句里没有核对到：{}；请补充后重新解析（模型不会猜数字）",
            missing.join("、")
        );
        return SemanticStage::Clarify { human, line, error: ask };
    }

    // 单分支异地组网但缺摄像头总路数：明确追问，不猜数。
    if semantic::looks_like_cross_site_cctv(text) {
        let missing = "摄像头总路数（一共多少路）";
        let rejected_note = if verified.rejected.is_empty() {
            String::new()
        } else {
            format!("\n  · 模型给的数字与原句对不上，已丢弃：{}", humanize_rejected(&verified.rejected))
        };
        let human = format!(
            "【需要补充数量】识别到是异地组网摄像头回传需求，但原句里没有核对到：{}。{}\n请补充：{}（例如「异地组网，汕头宽带1000M，30路摄像头传到深圳」）。\n模型只做候选抽取，缺数字不会替你猜，暂不生成清单。\n",
            missing, rejected_note, missing
        );
        let line = format!(
            "【本地语义兜底】结果=追问 rule_result=missing_fields missing=cameras model={} sha256={} 摄像头={:?} 宽带={:?} 丢弃模型字段={} 前级={} 原文={}",
            semantic::MODEL_VERSION,
            run.model_sha256,
            verified.cross_site_cameras,
            verified.wan_mbps,
            if verified.rejected.is_empty() { "无".to_string() } else { verified.rejected.join("；") },
            builtin_reason,
            text
        );
        let ask = format!(
            "识别到异地组网摄像头回传需求，但原句里没有核对到：{}；请补充后重新解析（模型不会猜数字）",
            missing
        );
        return SemanticStage::Clarify { human, line, error: ask };
    }

    SemanticStage::Fallback {
        line: semantic_fallback_line("回退", &run.model_sha256, "not_multi_site_or_missing_fields", builtin_reason, text),
    }
}
