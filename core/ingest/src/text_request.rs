//! 一段中文需求 → 引擎能吃的需求 JSON（D-447 / D-767）的共享实现。
//!
//! CLI `parse_demand_text` 与 `ictwb-ffi` 的需求解析预览都调用这里——规则先跑、
//! 只在规则拒答/歧义时用内置最小模型归一化再回读同一套规则；不让调用方各写一份。

use ictwb_model_minimal::{BuiltinMinimalModel, InferenceProvider, MODEL_SHA256, MODEL_VERSION};
use serde_json::Value;

use crate::nlq;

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

pub fn parse_rule(text: &str, cap: &nlq::PortCapacity) -> Parsed {
    let mut human = String::new();
    // D-251：「8+2 口」取第一个数（8 个下联电口），不能把 +2 当成整机 2 口。
    // 只在解析副本上改写，标题与对外提示仍保留用户原文。
    let parse_input = nlq::rewrite_plus_port_spec(text);
    let pt = parse_input.as_str();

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
        return Parsed { human, kind: ParsedKind::Success, obj: Some(obj) };
    }

    let n = nlq::digest(pt);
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
            v["title"] = serde_json::json!(text.trim());
            Parsed { human, kind: ParsedKind::Success, obj: Some(v) }
        }
        Err(e) => {
            human.push_str(&format!("\n【配不出来】{e}\n"));
            human.push_str("请补一句：要配无线还是要配有线、大概多少个点。\n");
            Parsed { human, kind: ParsedKind::Refused(e.to_string()), obj: None }
        }
    }
}

pub struct Parsed {
    pub human: String,
    pub kind: ParsedKind,
    pub obj: Option<Value>,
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
    },
    Refused {
        human: String,
        normalization_line: Option<String>,
        error: String,
    },
}

/// 完整入口：规则先跑；只有规则拒答时才调用内置归一化层，候选句仍交同一套规则二次解析。
/// 与 CLI 的 stdout / exit code 口径一一对应，返回结构化结果供 FFI/UI 只读展示。
pub fn parse_text(text: &str, cap: &nlq::PortCapacity) -> TextParseOutcome {
    let first = parse_rule(text, cap);
    if matches!(first.kind, ParsedKind::Success) {
        let demand = first.obj.expect("success parsed must carry obj");
        return TextParseOutcome::Parsed { human: first.human, demand, normalization_line: None };
    }

    let model = BuiltinMinimalModel::new();
    let normalized = match model.normalize(text) {
        Ok(n) => n,
        Err(e) => {
            let line = format!(
                "【模型归一化】结果=回退 rule_result=skipped fallback_reason={e} model={MODEL_VERSION} sha256={MODEL_SHA256} 原文={text} 候选改写=-"
            );
            return TextParseOutcome::Refused {
                human: first.human,
                normalization_line: Some(line),
                error: e.to_string(),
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
                return TextParseOutcome::Refused {
                    human: first.human,
                    normalization_line: Some(line),
                    error: reason.to_string(),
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
            TextParseOutcome::Parsed {
                human: second.human,
                demand: obj,
                normalization_line: Some(line),
            }
        }
        ParsedKind::Refused(reason) => {
            let line = format!(
                "【模型归一化】结果=回退 rule_result=reparse_failed fallback_reason={reason} model={} sha256={} 原文={} 候选改写={}",
                normalized.model_version, normalized.model_sha256, text, normalized.normalized
            );
            TextParseOutcome::Refused {
                human: first.human,
                normalization_line: Some(line),
                error: reason,
            }
        }
    }
}
