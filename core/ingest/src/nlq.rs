//! 说人话的需求 → 结构化需求（原型「需求接入统一输入框」/ D-447）。
//!
//! 这个模块只做一件事：从一段中文里**摘出确定说过的**事，并留下原文片段作证据。
//! 它不做的事更要说清楚：
//! - 不猜设备型号（型号由引擎在合规集合里选，不是文本解析的活）
//! - 不把"没提到"当"不需要"（没说无线 ≠ 不要无线，进 `unsure` 让人补）
//! - 不填它没把握的数字（宁可少一层，也不要配出一个客户没要的方案）
//!
//! 所以输出里每条抽取都带 `evidence`（原文片段）和 `how`（原文直说 / 按常识推的）。
//! 用户核对时看的是这个，不是看一个漂亮的 JSON。

use serde_json::{json, Value};

/// 一条抽取结果。`how` 只有两个值：`stated`（原文直说）/ `derived`（按常识推）。
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub slot: String,
    pub value: String,
    pub evidence: String,
    pub how: &'static str,
}

/// 解析出的需求画像。字段全为 `Option` 是刻意的：没提到就是没提到。
#[derive(Clone, Debug, Default)]
pub struct Nlq {
    pub scene: Option<String>,
    pub rooms: Option<u32>,
    pub aps: Option<u32>,
    pub ports: Option<u32>,
    pub people: Option<u32>,
    pub wifi: bool,
    pub poe: bool,
    pub outdoor: bool,
    pub auth: bool,
    pub hits: Vec<Hit>,
    pub unsure: Vec<String>,
}

fn grab_num(text: &str, tails: &[&str]) -> Option<(u32, String)> {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let num: String = chars[start..i].iter().collect();
            let rest: String = chars[i..].iter().take(4).collect();
            for t in tails {
                if rest.starts_with(t) {
                    let ev: String = chars[start..(i + t.chars().count()).min(chars.len())]
                        .iter()
                        .collect();
                    return num.parse().ok().map(|n| (n, ev));
                }
            }
        } else {
            i += 1;
        }
    }
    None
}

fn first_word(text: &str, words: &[(&str, &str)]) -> Option<(String, String)> {
    for (w, v) in words {
        if let Some(pos) = text.find(w) {
            let ev: String = text[pos..(pos + w.len()).min(text.len())].to_string();
            return Some((v.to_string(), ev));
        }
    }
    None
}

/// 场景词表。与 `config/ask-flow.json` 的 `q_place` 选项保持同一套取值。
const SCENES: &[(&str, &str)] = &[
    ("写字楼", "office"),
    ("办公室", "office"),
    ("办公区", "office"),
    ("教学楼", "school"),
    ("教室", "school"),
    ("学校", "school"),
    ("校园", "school"),
    ("客房", "hotel"),
    ("酒店", "hotel"),
    ("宾馆", "hotel"),
    ("公寓", "hotel"),
    ("门店", "mall"),
    ("商铺", "mall"),
    ("超市", "mall"),
    ("车间", "factory"),
    ("工厂", "factory"),
    ("仓库", "factory"),
    ("多栋", "campus"),
    ("园区", "campus"),
    ("别墅", "residential"),
    ("住宅", "residential"),
    ("家里", "residential"),
];

pub fn digest(text: &str) -> Nlq {
    let mut n = Nlq::default();
    let t = text.trim();
    if t.is_empty() {
        n.unsure.push("需求是空的".into());
        return n;
    }

    if let Some((v, ev)) = first_word(t, SCENES) {
        n.hits.push(Hit {
            slot: "scene".into(),
            value: v.clone(),
            evidence: ev,
            how: "stated",
        });
        n.scene = Some(v);
    }

    if let Some((v, ev)) = grab_num(t, &["个房间", "间客房", "间", "套"]) {
        n.hits.push(Hit {
            slot: "rooms".into(),
            value: v.to_string(),
            evidence: ev,
            how: "stated",
        });
        n.rooms = Some(v);
    }
    if let Some((v, ev)) = grab_num(t, &["台AP", "个AP", "台无线", "个无线", "个接入点"]) {
        n.hits.push(Hit {
            slot: "aps".into(),
            value: v.to_string(),
            evidence: ev,
            how: "stated",
        });
        n.aps = Some(v);
    }
    if let Some((v, ev)) = grab_num(t, &["个网口", "个端口", "个口", "口", "点位", "个信息点"]) {
        n.hits.push(Hit {
            slot: "ports".into(),
            value: v.to_string(),
            evidence: ev,
            how: "stated",
        });
        n.ports = Some(v);
    }
    if let Some((v, ev)) = grab_num(t, &["个员工", "个人", "位员工", "名学生", "人"]) {
        n.hits.push(Hit {
            slot: "people".into(),
            value: v.to_string(),
            evidence: ev,
            how: "stated",
        });
        n.people = Some(v);
    }

    for kw in ["无线", "wifi", "WiFi", "WIFI", "Wi-Fi", "wi-fi"] {
        if t.contains(kw) {
            n.wifi = true;
            break;
        }
    }
    for kw in ["poe", "PoE", "POE", "网线供电", "摄像头", "监控"] {
        if t.contains(kw) {
            n.poe = true;
            break;
        }
    }
    for kw in ["室外", "户外", "停车场", "园区外", "露天"] {
        if t.contains(kw) {
            n.outdoor = true;
            break;
        }
    }
    for kw in ["认证", "portal", "Portal", "扫码登录", "实名"] {
        if t.contains(kw) {
            n.auth = true;
            break;
        }
    }
    if n.wifi {
        n.hits.push(Hit {
            slot: "need_wireless".into(),
            value: "true".into(),
            evidence: "无线".into(),
            how: "stated",
        });
    }
    if n.poe {
        n.hits.push(Hit {
            slot: "poe".into(),
            value: "true".into(),
            evidence: "供电/摄像头".into(),
            how: "stated",
        });
    }

    // 房间数 → 每间一台 AP：这是行业常规做法，属推论，必须标出来。
    if n.aps.is_none() && n.wifi {
        if let Some(r) = n.rooms {
            n.aps = Some(r);
            n.hits.push(Hit {
                slot: "aps".into(),
                value: r.to_string(),
                evidence: format!("{r} 间 × 每间 1 台"),
                how: "derived",
            });
        }
    }

    if n.wifi && n.ports.is_some() && n.aps.is_some() {
        n.hits.push(Hit {
            slot: "switch_ports".into(),
            value: format!("{}", n.ports.unwrap() + n.aps.unwrap()),
            evidence: format!("说的 {} 口 + {} 台 AP 各占 1 口", n.ports.unwrap(), n.aps.unwrap()),
            how: "derived",
        });
    }
    // 「要快」这件事一直没被接进判定：`wifi_rate_mbps` 有 48 个型号有值，
    // 但需求侧从来没有一条约束会用到它，于是 AP 层只能比价格，三档自然同单。
    // 这里把客户明确说的「要快」记成一条软期望（expect，加分不淘汰），
    // 并且只在原话里说了才算——没说不替他猜。
    const FAST_WORDS: [&str; 8] = [
        "要快", "高速", "千兆无线", "大带宽", "视频会议", "高清视频", "wifi6", "wifi 6",
    ];
    if n.wifi {
        if let Some(w) = FAST_WORDS.iter().find(|w| t.to_lowercase().contains(*w)) {
            n.hits.push(Hit {
                slot: "wifi_rate_mbps".into(),
                value: "1200".into(),
                evidence: (*w).to_string(),
                how: "stated",
            });
        }
    }

    if n.scene.is_none() {
        n.unsure.push("没说是什么场所——同一套端口数，酒店和车间要的机型不一样".into());
    }
    if !n.wifi && !n.poe && n.ports.is_none() {
        n.unsure.push("没说无线还是有线，也没说几个点——这样定不出要配什么".into());
    }
    if n.wifi && n.rooms.is_none() && n.aps.is_none() {
        n.unsure.push("要无线，但没说多少个房间或多少台 AP——台数定不下来".into());
    }
    n
}

fn ceil_div(a: u32, b: u32) -> u32 {
    if b == 0 {
        return a;
    }
    a.div_ceil(b)
}

/// 转成引擎吃的需求 JSON。
///
/// 只在有依据时才生成层：说了端口才出交换层，说了无线才出 AP 层。
/// 一层都出不来就返回 `Err`，让调用方去问人，而不是配一个空方案。
pub fn to_demand(n: &Nlq, title: &str) -> Result<Value, String> {
    let mut lines: Vec<Value> = Vec::new();

    if let Some(ports) = n.ports {
        // 客户说的「60 个网口」通常是给电脑/摄像头的点位，**AP 上联还要另外占口**。
        // 不加上这部分，130 台 AP 配 3 台 24 口交换机会被端口账直接拦掉，
        // 而客户看着会莫名其妙——他明明说了 60 个口。所以这里并入并标注是推的。
        let ap_ports = if n.wifi { n.aps.unwrap_or(0) } else { 0 };
        let total = ports + ap_ports;
        // 每台按 24 口算台数；单台至少要能容纳 min(需求, 24) 口，
        // 否则 96 个点会被推成「4 台 8 口交换机」这种能通过校验但现场没法用的方案。
        let per = 24u32;
        let qty = ceil_div(total, per);
        let mut hard = vec![json!({"slot": "copper_ports", "at_least": total.min(per)})];
        if n.poe {
            hard.push(json!({"slot": "poe", "present": true}));
        }
        lines.push(json!({
            "label": "有线接入",
            "class": "switch",
            "qty": qty,
            "hard": hard,
            "expect": [{"slot": "copper_ports", "demand": total}]
        }));
    }

    if n.wifi {
        if let Some(aps) = n.aps {
            let mut hard = Vec::new();
            // 有人数才谈带机量：人数 / 台数 = 每台要带多少
            if let Some(p) = n.people {
                let per_ap = (p as f64 / aps as f64).ceil() as u32;
                hard.push(json!({"slot": "ap_capacity", "at_least": per_ap}));
            }
            let mut expect = if n.outdoor {
                vec![json!({"slot": "form", "demand": "outdoor"})]
            } else {
                Vec::new()
            };
            // 客户明确说了要快，就让它参与打分（软期望）：速率高的加权，但不淘汰。
            if n.hits.iter().any(|h| h.slot == "wifi_rate_mbps") {
                expect.push(json!({"slot": "wifi_rate_mbps", "demand": 1200}));
            }
            lines.push(json!({
                "label": if n.outdoor { "室外无线覆盖" } else { "无线覆盖" },
                "class": "ap",
                "qty": aps,
                "hard": hard,
                "expect": expect
            }));
        }
    }

    if lines.is_empty() {
        return Err("没能从这段话里定出要配什么（既没说端口，也没说无线）".into());
    }

    let mut out = json!({
        "title": title,
        "lines": lines,
    });
    if let Some(s) = &n.scene {
        out["context"] = json!({"scene": s});
    }
    if n.poe {
        // 摄像头按常见 8W 估：这是假设，不标出来就会被当成客户说的
        let cams = n.ports.unwrap_or(0) as f64;
        if cams > 0.0 {
            out["poe_load_w"] = json!(cams * 8.0);
        }
    }
    Ok(out)
}

/// 给人看的核对清单。用户看这个决定「是不是我要的」，比看 JSON 快。
pub fn explain(n: &Nlq) -> String {
    let mut s = String::new();
    if n.hits.is_empty() {
        s.push_str("· 这段需求里没有认出任何可配单的信息\n");
    }
    for h in &n.hits {
        s.push_str(&format!(
            "· {} = {}（{}：{}）\n",
            h.slot,
            h.value,
            if h.how == "stated" { "原话" } else { "按常识推的" },
            h.evidence
        ));
    }
    if !n.unsure.is_empty() {
        s.push_str("\n还需要问客户：\n");
        for u in &n.unsure {
            s.push_str(&format!("· {u}\n"));
        }
    }
    s
}
