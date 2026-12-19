//! 完善需求（A/B 双壳补足基本信息）在 core 的落点。
//!
//! 壳层只负责收集，不在 UI 里做业务推导（R-01）；场景、规模、覆盖面积、外网宽带网络需求
//! 等全部交给这里翻译成引擎能识别的上下文、硬约束与自动补层，并在结果提示里写明推算口径。
//!
//! 口径来源：
//! - D-356：信息点 = 1 人 1 点、有线点位留 10% 余量；AP 按 100㎡/AP 覆盖、300 人/AP 容量；
//! - D-249：监控 / 安防单允许小易 PoE，8 口带 8 路算够；
//! - D-358：AP 不足 100 台不单独配 AC（用户明确要统一管理时按需补）。
//!
//! 这里不引入任何品牌 / 型号字面（R-03），只按品类和通用参数推导。

use std::collections::BTreeMap;

use ictwb_match::{Kind, Requirement};

use crate::ask::AskFlow;
use crate::plan::{Demand, LineSpec};

/// 壳层传来的完善需求（JSON 对象；缺字段按空串处理，向后兼容旧壳）。
#[derive(Debug, Clone, Default)]
pub struct Refinement {
    pub scene: String,
    pub terminals: String,
    pub area: String,
    pub wireless_tier: String,
    pub brand: String,
    pub note: String,
    pub scopes: Vec<String>,
    pub wired_points: String,
    pub camera_count: String,
    pub panel_rooms: String,
    pub indoor_people: String,
    pub indoor_area: String,
    pub outdoor_people: String,
    pub outdoor_area: String,
    pub answers: BTreeMap<String, String>,
    /// 用户在结果页主动删掉的自动补层（按层原始 label 记）。只允许删 `auto_added=true` 的层；
    /// 由 core 重新生成方案与导出，UI 不自行改合计（R-01）。
    pub excluded_layers: Vec<String>,
}

fn get_str(v: &serde_json::Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| {
            if let Some(s) = x.as_str() {
                Some(s.to_string())
            } else if x.is_number() {
                Some(x.to_string())
            } else {
                None
            }
        })
        .unwrap_or_default()
        .trim()
        .to_string()
}

impl Refinement {
    /// 解析壳层 JSON；空串视为「未填写完善需求」，不报错。
    pub fn parse(json: &str) -> Result<Self, String> {
        let t = json.trim();
        if t.is_empty() {
            return Ok(Self::default());
        }
        let v: serde_json::Value =
            serde_json::from_str(t).map_err(|e| format!("完善需求不是合法 JSON：{e}"))?;
        let obj = v.as_object().ok_or("完善需求必须是 JSON 对象")?;
        let scopes = obj
            .get("scopes")
            .and_then(|x| x.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let excluded_layers = obj
            .get("excluded_layers")
            .and_then(|x| x.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let mut answers = BTreeMap::new();
        if let Some(map) = obj.get("answers").and_then(|x| x.as_object()) {
            for (k, val) in map {
                let raw = match val {
                    serde_json::Value::String(s) => s.trim().to_string(),
                    serde_json::Value::Number(n) => n.to_string(),
                    _ => continue,
                };
                if !raw.is_empty() {
                    answers.insert(k.clone(), raw);
                }
            }
        }
        Ok(Self {
            scene: get_str(&v, "scene"),
            terminals: get_str(&v, "terminals"),
            area: get_str(&v, "area"),
            wireless_tier: get_str(&v, "wireless_tier"),
            brand: get_str(&v, "brand"),
            note: get_str(&v, "note"),
            scopes,
            wired_points: get_str(&v, "wired_points"),
            camera_count: get_str(&v, "camera_count"),
            panel_rooms: get_str(&v, "panel_rooms"),
            indoor_people: get_str(&v, "indoor_people"),
            indoor_area: get_str(&v, "indoor_area"),
            outdoor_people: get_str(&v, "outdoor_people"),
            outdoor_area: get_str(&v, "outdoor_area"),
            answers,
            excluded_layers,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.scene.is_empty()
            && self.terminals.is_empty()
            && self.area.is_empty()
            && self.wireless_tier.is_empty()
            && self.brand.is_empty()
            && self.note.is_empty()
            && self.scopes.is_empty()
            && self.wired_points.is_empty()
            && self.camera_count.is_empty()
            && self.panel_rooms.is_empty()
            && self.indoor_people.is_empty()
            && self.indoor_area.is_empty()
            && self.outdoor_people.is_empty()
            && self.outdoor_area.is_empty()
            && self.answers.is_empty()
            && self.excluded_layers.is_empty()
    }

    /// 这层是否被用户从结果页删除。
    pub fn excludes(&self, label: &str) -> bool {
        self.excluded_layers.iter().any(|x| x == label)
    }
}

/// 把用户删掉的自动补层从需求里移除；客户自己写的行（`auto_added=false`）一律不删。
/// 返回实际移除的层名，供落档 / 测试断言。
pub fn apply_exclusions(demand: &mut Demand, r: &Refinement) -> Vec<String> {
    if r.excluded_layers.is_empty() {
        return Vec::new();
    }
    let mut removed = Vec::new();
    demand.lines.retain(|l| {
        if l.auto_added && r.excluded_layers.iter().any(|x| x == &l.label) {
            removed.push(l.label.clone());
            false
        } else {
            true
        }
    });
    removed
}

fn positive_num(raw: &str) -> Option<f64> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    t.parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0)
}

fn positive_count(raw: &str) -> Option<u32> {
    positive_num(raw).map(|v| v.round() as u32).filter(|n| *n > 0)
}

/// 选项既接受中文标签（壳层展示什么就传什么），也接受内部 value。
fn choice_sets(flow: &AskFlow, qid: &str, raw: &str) -> Option<BTreeMap<String, String>> {
    let q = flow.questions.iter().find(|q| q.id == qid)?;
    q.options
        .iter()
        .find(|o| o.label == raw || o.value == raw)
        .map(|o| o.sets.clone())
}

fn line(label: &str, class: &str, qty: u32, hard: Vec<Requirement>, layer: Option<&str>) -> LineSpec {
    LineSpec {
        label: label.to_string(),
        class: Some(class.to_string()),
        qty,
        hard,
        expect: Vec::new(),
        models: Vec::new(),
        need_poe_budget: false,
        layer: layer.map(str::to_string),
        auto_added: true,
    }
}

fn exact_form(code: f64) -> Vec<Requirement> {
    // form 槽在候选供给里按形态编码：面板 AP=1、吸顶 AP=2、室外 AP=4。
    // 用「下界 + 上界」两条硬约束锁定形态，避免拿别的形态顶替。
    vec![
        Requirement { slot: "form".into(), kind: Kind::AtLeast(code) },
        Requirement { slot: "form".into(), kind: Kind::AtMost(code) },
    ]
}

fn band_of_area(area: f64) -> &'static str {
    if area < 100.0 {
        "lt_100"
    } else if area < 300.0 {
        "b100_300"
    } else if area < 800.0 {
        "b300_800"
    } else if area < 2000.0 {
        "b800_2000"
    } else {
        "ge_2000"
    }
}

fn derive_ap_count(people: Option<f64>, area: Option<f64>) -> u32 {
    // D-356：AP 按 100㎡/AP 覆盖、300 人/AP 容量；两者都给取更大值，保证面积和人数都盖得住。
    let by_area = area.map(|a| (a / 100.0).ceil() as u32).unwrap_or(0);
    let by_people = people.map(|p| (p / 300.0).ceil() as u32).unwrap_or(0);
    by_area.max(by_people)
}

/// 把完善需求落到 `Demand`：能推导的写成硬约束/自动补层，推不出的明确出声，不静默吞。
pub fn apply_refinement(demand: &mut Demand, r: &Refinement) -> Vec<String> {
    let mut notices: Vec<String> = Vec::new();
    if r.is_empty() {
        return notices;
    }
    let flow = AskFlow::builtin();

    // 1) 场景（q_place 或直接给 scene）：写进上下文，规则匹配与家用路由隔离都读它。
    let scene_raw = {
        let a = r.answers.get("q_place").map(String::as_str).unwrap_or("");
        if a.is_empty() { r.scene.as_str() } else { a }
    };
    if !scene_raw.is_empty() {
        if let Some(sets) = choice_sets(&flow, "q_place", scene_raw) {
            if let Some(v) = sets.get("scene") {
                demand.ctx.insert("scene".into(), v.clone());
                notices.push(format!("· 完善需求：场景 = {}（已写入需求上下文，参与场景相关规则匹配）", v));
            }
        } else if !r.scene.is_empty() && r.scene != scene_raw {
            // 壳层直接传内部值（如 office）时原样接受。
            demand.ctx.insert("scene".into(), r.scene.clone());
            notices.push(format!("· 完善需求：场景 = {}", r.scene));
        } else if !scene_raw.is_empty() && !choice_sets(&flow, "q_place", scene_raw).is_some() {
            notices.push(format!("· 完善需求：场景「{scene_raw}」不是可选项，未写入场景上下文"));
        }
    }

    // 2) 补问 q_wifi / q_mgmt / q_sites / q_link：能落上下文的落上下文，落不了的明确说。
    for qid in ["q_wifi", "q_mgmt", "q_sites", "q_link"] {
        let Some(raw) = r.answers.get(qid) else { continue };
        if raw.is_empty() {
            continue;
        }
        if let Some(sets) = choice_sets(&flow, qid, raw) {
            for (slot, val) in sets {
                demand.ctx.insert(slot.clone(), val.clone());
            }
            match qid {
                "q_wifi" => {
                    let need = demand.ctx.get("need_wireless").map(String::as_str) == Some("true");
                    if need {
                        notices.push("· 完善需求：要 WiFi（无线覆盖按你填的 AP 需求或原需求里的无线层配）".into());
                    } else {
                        notices.push("· 完善需求：不需要 WiFi（不自动补无线层）".into());
                    }
                }
                "q_mgmt" => {
                    let ac = demand.ctx.get("need_ac").map(String::as_str) == Some("true");
                    if ac {
                        notices.push("· 完善需求：要统一管理 → 无线层不足 100 台也按需补无线控制器（见下方提示）".into());
                    } else {
                        notices.push("· 完善需求：不用统一管理 → 不自动配本地无线控制器".into());
                    }
                }
                "q_sites" => {
                    let yes = demand.ctx.get("need_sdwan").map(String::as_str) == Some("true");
                    if yes {
                        notices.push("· 完善需求：有多办公点互通需求；库内没有 SD-WAN/专线设备，按普通出口网关配，跨点组网需人工确认".into());
                    } else {
                        notices.push("· 完善需求：单一办公点，不做跨点组网".into());
                    }
                }
                "q_link" => {
                    if demand.ctx.get("form").map(String::as_str) == Some("modular") {
                        notices.push("· 完善需求：楼栋/楼层之间要连（已记下；机框形态按原需求解析，跨层光纤由链路校验处理）".into());
                    }
                }
                _ => {}
            }
        } else {
            notices.push(format!("· 完善需求：{qid} 的答案「{raw}」不是可选项，未落值"));
        }
    }

    // 3) 补问 q_size（房间/工位/点位数）→ 最少网口数；优先落到现有交换/网关行，没有就补一层接入。
    if let Some(raw) = r.answers.get("q_size") {
        if let Some(n) = positive_count(raw) {
            if let Some(line) = demand.lines.iter_mut().find(|l| {
                matches!(l.class.as_deref(), Some("switch") | Some("chassis") | Some("gateway"))
                    && l.auto_added == false
            }) {
                line.hard.push(Requirement { slot: "copper_ports".into(), kind: Kind::AtLeast(n as f64) });
                notices.push(format!("· 完善需求：规模答案 {n} → 「{}」这层至少 {n} 个电口（按每个位置 1 个口推的）", line.label));
            } else {
                let qty = n.div_ceil(24).max(1);
                let per = n.div_ceil(qty);
                demand.lines.push(line(
                    "有线接入交换机（按完善需求规模补的）",
                    "switch",
                    qty,
                    vec![Requirement { slot: "copper_ports".into(), kind: Kind::AtLeast(per as f64) }],
                    None,
                ));
                notices.push(format!("· 完善需求：规模答案 {n} → 补 {qty} 台接入交换机、每台至少 {per} 个电口"));
            }
        } else {
            notices.push(format!("· 完善需求：「大概多大」填的「{raw}」没读出正整数，未落端口要求"));
        }
    }

    // 4) 补问 q_poe（数字）：0 表示不走 PoE；正数表示至少这么多设备要网线供电。
    if let Some(raw) = r.answers.get("q_poe") {
        let t = raw.trim();
        if t == "0" {
            demand.ctx.insert("poe".into(), "false".into());
            notices.push("· 完善需求：不走网线供电（不做 PoE 校验）".into());
        } else if let Some(n) = positive_count(t) {
            let mut hit = 0usize;
            for i in crate::plan::poe_layer_rows(demand) {
                let l = &mut demand.lines[i];
                if !l.hard.iter().any(|r| r.slot == "poe") {
                    l.hard.push(Requirement { slot: "poe".into(), kind: Kind::Present });
                    hit += 1;
                }
            }
            if hit > 0 {
                notices.push(format!("· 完善需求：有要网线供电设备（填了 {n} 台）→ 已给接入交换层加「必须支持 PoE」"));
            } else {
                notices.push(format!("· 完善需求：填了 {n} 台设备要网线供电，但当前没有可约束的接入交换层，未补 PoE 约束"));
            }
        }
    }

    // 5) 补问 q_people：人数不直接当带机量，按 AP 台数折成每台带机要求。
    //    这个要在下面补完无线 AP 层之后再算，先记着原始人数。
    let mut people_for_capacity: Option<f64> = r.answers.get("q_people").and_then(|s| positive_num(s));

    // 6) 终端规模 → ctx.terminals（出口网关带机量硬门槛由 apply_terminal_capacity 统一落）。
    if let Some(n) = positive_num(&r.terminals) {
        demand.ctx.insert("terminals".into(), format!("{}", n.round() as u64));
        notices.push(format!("· 完善需求：终端规模 {} 个（出口网关按推荐带机量做硬门槛）", n.round() as u64));
    }

    // 7) 覆盖面积 → scene_area_band（规则匹配用）；没有细分无线数据时也用来推吸顶 AP 数。
    let overall_area = positive_num(&r.area);
    if let Some(a) = overall_area {
        let band = band_of_area(a);
        demand.ctx.insert("scene_area_band".into(), band.into());
        notices.push(format!("· 完善需求：覆盖面积 {} ㎡ → 面积分档 {}（参与规则匹配）", a.round() as u64, band));
    }

    // 8) 场景网络需求 — 有线网 / 监控网 / 无线覆盖。
    let has = |name: &str| r.scopes.iter().any(|s| s == name);
    let mut derived_ap_total: u32 = 0;

    // 8.1 有线网：点位数 × 1.1（D-356 留 10% 余量）→ 24 口/台折算。
    if has("有线网") {
        if let Some(points) = positive_count(&r.wired_points) {
            let total = ((points as f64) * 1.1).ceil() as u32;
            let qty = total.div_ceil(24).max(1);
            let per = total.div_ceil(qty);
            demand.lines.push(line(
                "有线接入交换机（按完善需求补的）",
                "switch",
                qty,
                vec![Requirement { slot: "copper_ports".into(), kind: Kind::AtLeast(per as f64) }],
                None,
            ));
            notices.push(format!(
                "· 完善需求：有线网 {points} 个点位 → 留 10% 余量共 {total} 个信息点 → 补 {qty} 台接入交换机、每台至少 {per} 个电口"
            ));
        } else {
            notices.push("· 完善需求：选了有线网，但没填有线点位数（需正整数），未补交换机".into());
        }
    }

    // 8.2 监控网：摄像头个数 → 小易 PoE 接入交换机（8 口带 8 路，D-249），并置监控单上下文。
    if has("监控网") {
        if let Some(cams) = positive_count(&r.camera_count) {
            demand.ctx.insert("monitoring".into(), "true".into());
            let qty = cams.div_ceil(8).max(1);
            let per = cams.div_ceil(qty);
            demand.lines.push(line(
                "监控 PoE 接入交换机（按完善需求补的）",
                "switch",
                qty,
                vec![
                    Requirement { slot: "copper_ports".into(), kind: Kind::AtLeast(per as f64) },
                    Requirement { slot: "poe".into(), kind: Kind::AtLeast(per as f64) },
                ],
                None,
            ));
            // 监控单的设备负载口径：8 W/摄像头（与解析层一致）。
            let add = cams as f64 * 8.0;
            demand.poe_load_w = Some(demand.poe_load_w.unwrap_or(0.0) + add);
            demand.ctx.insert("poe_load_basis".into(), "assumed_8w_per_camera".into());
            notices.push(format!(
                "· 完善需求：监控网 {cams} 个摄像头 → 按 8 口 PoE 交换机带 8 路补 {qty} 台、每台至少 {per} 个 PoE 口（监控单按 D-249 可配小易）"
            ));
        } else {
            notices.push("· 完善需求：选了监控网，但没填摄像头个数（需正整数），未补监控交换机".into());
        }
    }

    // 8.3 无线覆盖：
    //   - 单间数 → 每间 1 台面板 AP；
    //   - 室内开放区域（人数/面积）→ 吸顶 AP，台数 = max(ceil(面积/100), ceil(人数/300))；
    //   - 室外开放区域（人数/面积）→ 室外 AP，同一 D-356 口径；
    //   - 都没填细项但填了「覆盖面积」时，用覆盖面积（以及终端规模）推吸顶 AP，避免大场地只填面积没落地。
    if has("无线覆盖") {
        let mut detailed = false;
        if let Some(rooms) = positive_count(&r.panel_rooms) {
            demand.lines.push(line(
                "面板 AP（按完善需求单间数补的）",
                "ap",
                rooms,
                exact_form(1.0),
                None,
            ));
            derived_ap_total += rooms;
            detailed = true;
            notices.push(format!("· 完善需求：单间数 {rooms} 间 → 补 {rooms} 台面板 AP（每间 1 台）"));
        }
        let mut add_zone = |title: &str, people_s: &str, area_s: &str, code: f64, total: &mut u32| {
            let p = positive_num(people_s);
            let a = positive_num(area_s);
            if p.is_none() && a.is_none() {
                return false;
            }
            let qty = derive_ap_count(p, a);
            if qty == 0 {
                return false;
            }
            let mut hard = exact_form(code);
            if let Some(p) = p {
                let per = (p / qty as f64).ceil().max(1.0);
                hard.push(Requirement { slot: "ap_capacity".into(), kind: Kind::AtLeast(per) });
            }
            let kind_name = match code as u32 {
                2 => "吸顶 AP",
                4 => "室外 AP",
                _ => "AP",
            };
            demand.lines.push(line(
                &format!("{title} AP（按完善需求补的）"),
                "ap",
                qty,
                hard,
                None,
            ));
            *total += qty;
            let basis = match (p, a) {
                (Some(p), Some(a)) => format!("人数 {}、面积 {} ㎡ → 取覆盖/带机较大值 {qty} 台", p.round(), a.round()),
                (Some(p), None) => format!("人数 {} → 按 300 人/AP 推 {qty} 台", p.round()),
                (None, Some(a)) => format!("面积 {} ㎡ → 按 100㎡/AP 推 {qty} 台", a.round()),
                (None, None) => unreachable!(),
            };
            notices.push(format!("· 完善需求：{title} → 补 {qty} 台{kind_name}（{basis}）"));
            true
        };
        if add_zone("室内开放区域", &r.indoor_people, &r.indoor_area, 2.0, &mut derived_ap_total) {
            detailed = true;
        }
        if add_zone("室外开放区域", &r.outdoor_people, &r.outdoor_area, 4.0, &mut derived_ap_total) {
            detailed = true;
        }
        if !detailed {
            if let Some(a) = overall_area {
                let t = positive_num(&r.terminals);
                let qty = derive_ap_count(t, Some(a));
                if qty > 0 {
                    let mut hard = exact_form(2.0);
                    if let Some(t) = t {
                        let per = (t / qty as f64).ceil().max(1.0);
                        hard.push(Requirement { slot: "ap_capacity".into(), kind: Kind::AtLeast(per) });
                    }
                    demand.lines.push(line(
                        "室内开放区域 AP（按完善需求覆盖面积补的）",
                        "ap",
                        qty,
                        hard,
                        None,
                    ));
                    derived_ap_total += qty;
                    notices.push(format!(
                        "· 完善需求：无线覆盖未填细分项，按覆盖面积 {} ㎡（100㎡/AP）推 {qty} 台吸顶 AP",
                        a.round()
                    ));
                }
            } else {
                notices.push("· 完善需求：选了无线覆盖，但没填单间数或室内外人数/面积，未补 AP".into());
            }
        }
    }

    // 8.4 有推导出来的 AP 就补一层 PoE 接入交换机，保证 AP 上联有口、供电有账。
    if derived_ap_total > 0 {
        let qty = derived_ap_total.div_ceil(24).max(1);
        let per = derived_ap_total.div_ceil(qty);
        demand.lines.push(line(
            "无线 PoE 接入交换机（按完善需求补的）",
            "switch",
            qty,
            vec![
                Requirement { slot: "copper_ports".into(), kind: Kind::AtLeast(per as f64) },
                Requirement { slot: "poe".into(), kind: Kind::AtLeast(per as f64) },
            ],
            None,
        ));
        notices.push(format!(
            "· 完善需求：无线覆盖共 {derived_ap_total} 台 AP → 补 {qty} 台无线 PoE 接入交换机、每台至少 {per} 个 PoE 口"
        ));
    }

    // 8.5 无线层级「多层（含汇聚）」：在接入层之上补一层汇聚交换机（D-378 台数口径）。
    if r.wireless_tier.contains("多层") {
        let has_agg = demand
            .lines
            .iter()
            .any(|l| matches!(l.layer.as_deref(), Some("aggregation") | Some("core")));
        if !has_agg {
            let access_switches: u32 = demand
                .lines
                .iter()
                .filter(|l| {
                    matches!(l.class.as_deref(), Some("switch") | Some("chassis"))
                        && l.layer.as_deref() != Some("aggregation")
                        && l.layer.as_deref() != Some("core")
                })
                .map(|l| l.qty)
                .sum();
            let qty = (access_switches.max(1)).div_ceil(24).max(1);
            let ports = access_switches.max(1).min(24);
            demand.lines.push(line(
                "汇聚交换机（按完善需求无线层级补的）",
                "switch",
                qty,
                vec![Requirement { slot: "copper_ports".into(), kind: Kind::AtLeast(ports as f64) }],
                None,
            ));
            notices.push(format!(
                "· 完善需求：无线层级 = 多层（含汇聚）→ 补 {qty} 台汇聚交换机（至少接 {ports} 台下联；按核心/汇聚准入选三层机型）"
            ));
        }
    }

    // 9) q_people：如果已有 AP 层，按台数折算每台 AP 带机量（不把人数直接当带机量）。
    //    如果人数由室内/室外字段给出，优先用细分项的人数。
    if people_for_capacity.is_none() {
        // 用细化字段里给出的人数总和作为同时上网人数
        let p = positive_num(&r.indoor_people).unwrap_or(0.0) + positive_num(&r.outdoor_people).unwrap_or(0.0);
        if p > 0.0 {
            people_for_capacity = Some(p);
        }
    }
    if let Some(people) = people_for_capacity {
        let aps: u32 = demand
            .lines
            .iter()
            .filter(|l| l.class.as_deref() == Some("ap"))
            .map(|l| l.qty)
            .sum();
        if aps > 0 {
            let per = (people / aps as f64).ceil().max(1.0);
            let mut touched = 0usize;
            for l in demand.lines.iter_mut().filter(|l| l.class.as_deref() == Some("ap")) {
                // 已经有更细的 ap_capacity 要求时，取两者更大的那个，不静默压低。
                if let Some(req) = l.hard.iter_mut().find(|req| req.slot == "ap_capacity") {
                    if let Kind::AtLeast(old) = req.kind {
                        if per > old {
                            req.kind = Kind::AtLeast(per);
                            touched += 1;
                        }
                    }
                } else {
                    l.hard.push(Requirement { slot: "ap_capacity".into(), kind: Kind::AtLeast(per) });
                    touched += 1;
                }
            }
            if touched > 0 {
                notices.push(format!(
                    "· 完善需求：同时上网 {} 人 ÷ {aps} 台 AP → 每台至少带 {} 个终端（按人数折算，不当整机带机量）",
                    people.round(),
                    per.round()
                ));
            }
        }
    }

    // 10) 品牌偏好：本系统品牌中性，选项只做记录与说明，不按品牌堆料。
    if !r.brand.is_empty() {
        demand.ctx.insert("brand_preference".into(), r.brand.clone());
        notices.push(format!("· 完善需求：品牌偏好「{}」→ 引擎按品牌中性口径选型，不按品牌堆料", r.brand));
    }

    notices
}
