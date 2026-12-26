//! 完善需求（B 版单壳补足基本信息）在 core 的落点。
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
    /// 室内各独立开放区域的人数 / 面积（按区域下标一一对应；也兼容旧版单个字符串）。
    pub indoor_people: Vec<String>,
    pub indoor_area: Vec<String>,
    /// 室内独立开放区域个数（大厅 / 展厅 / 演播室等多个互不相连的开放区域）。
    pub indoor_zones: String,
    pub outdoor_people: Vec<String>,
    pub outdoor_area: Vec<String>,
    /// 室外独立开放区域个数。
    pub outdoor_zones: String,
    pub answers: BTreeMap<String, String>,
    /// 用户在结果页主动删掉的自动补层（按层原始 label 记）。只允许删 `auto_added=true` 的层；
    /// 由 core 重新生成方案与导出，UI 不自行改合计（R-01）。
    pub excluded_layers: Vec<String>,
    /// 附件解析出的需求 JSON（`parse_demand_file` 返回）。有值时方案/导出直接用它，
    /// 不再把文本重新解析一遍；「改动需求文本后退回解析需求」由壳清空该字段控制。
    pub demand_json: Option<String>,
    /// 附件解析的本地摘要（仅用于方案页展示，不参与业务）。
    pub demand_human: Option<String>,
    /// 结果页人工核对：是否启用「未确认项导出标待复核」。默认 false（旧入口/测试不变）。
    pub review_unconfirmed: bool,
    /// 已人工确认的 `tier|layer` 列表（layer 为原始层名，与 PreviewRow.layer 同值）。
    pub confirmed_rows: Vec<String>,
    /// 人工改型号（按 tier + layer 定位，候选池校验在 core 完成）。
    pub row_overrides: Vec<RowOverride>,
    /// 人工改框式子件（按 tier + layer 定位，组合边与价格在 core 校验/重算）。
    pub part_overrides: Vec<PartOverride>,
}

/// 结果行人工改型：tier（economy/balanced/performance）+ layer（原始层名）+ 目标型号。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowOverride {
    pub tier: String,
    pub layer: String,
    pub sku: String,
}

/// 框式子件计数（板卡 / 电源等）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartCount {
    pub sku: String,
    pub qty: u32,
}

/// 结果行人工改子件：机箱 / 引擎 / 业务板卡 / 电源。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartOverride {
    pub tier: String,
    pub layer: String,
    pub chassis: String,
    pub engine: String,
    pub boards: Vec<PartCount>,
    pub psu: String,
    pub psu_qty: u32,
}

/// 从自然语言解析画像生成「完善需求」预填项（只填规则明确读到、且与完善需求字段一一对应的项）。
/// 场景映射到 q_place 选项 label（让 UI 单选高亮与 core choice_sets 都能认）；
/// 无线覆盖 + 房间数 → 单间数；监控摄像头数 → 监控网与摄像头个数。
pub fn prefill_from_profile(profile: &serde_json::Value) -> Refinement {
    let mut r = Refinement::default();
    let scene = profile.get("scene").and_then(serde_json::Value::as_str).unwrap_or("");
    if !scene.is_empty() {
        let flow = AskFlow::builtin();
        if let Some(q) = flow.questions.iter().find(|q| q.id == "q_place") {
            if let Some(opt) = q
                .options
                .iter()
                .find(|o| o.sets.get("scene").map(String::as_str) == Some(scene))
            {
                r.scene = opt.label.clone();
                r.answers.insert("q_place".into(), opt.label.clone());
            }
        }
    }
    let wifi = profile.get("wifi").and_then(serde_json::Value::as_bool).unwrap_or(false);
    let ap_is_panel = profile
        .get("ap_is_panel")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    if wifi {
        r.scopes.push("无线覆盖".into());
        // 只有解析器确实按「房间数 → 每间 1 台面板 AP」推出 AP 时才预填单间数；
        // 客户另外点名了明确 AP 台数时不拿房间数去覆盖/叠加。
        if ap_is_panel {
            if let Some(rooms) = profile.get("rooms").and_then(serde_json::Value::as_u64) {
                if rooms > 0 {
                    r.panel_rooms = rooms.to_string();
                }
            }
        }
    }
    // D-875：多门店组网（每店摄像头已由「门店 PoE 接入交换机」覆盖）不再把摄像头数
    // 预填成独立「监控网」——否则保存完善需求会再补一层监控 PoE 交换机，和门店交换机重复。
    let multi_site = profile.get("stores").and_then(serde_json::Value::as_u64).unwrap_or(0) > 0
        || profile
            .get("cameras_per_store")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
            > 0
        || profile
            .get("cross_site_cctv")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
    if !multi_site {
        if let Some(cams) = profile.get("cameras").and_then(serde_json::Value::as_u64) {
            if cams > 0 {
                r.scopes.push("监控网".into());
                r.camera_count = cams.to_string();
            }
        }
    }
    r
}

/// 读取字符串或数字数组（兼容旧版单值字符串）。
fn get_str_list(v: &serde_json::Value, key: &str) -> Vec<String> {
    match v.get(key) {
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .map(|x| {
                if let Some(s) = x.as_str() {
                    s.trim().to_string()
                } else if x.is_number() {
                    x.to_string()
                } else {
                    String::new()
                }
            })
            .collect(),
        Some(x) if x.is_string() || x.is_number() => {
            let s = if let Some(s) = x.as_str() { s.trim().to_string() } else { x.to_string() };
            if s.is_empty() { Vec::new() } else { vec![s] }
        }
        _ => Vec::new(),
    }
}

fn list_is_empty(list: &[String]) -> bool {
    list.iter().all(|s| s.trim().is_empty())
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
        let demand_json = obj
            .get("demand_json")
            .and_then(|x| x.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let demand_human = obj
            .get("demand_human")
            .and_then(|x| x.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let review_unconfirmed = obj
            .get("review_unconfirmed")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        let str_list = |key: &str| -> Vec<String> {
            obj.get(key)
                .and_then(|x| x.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default()
        };
        let confirmed_rows = str_list("confirmed_rows");
        let mut row_overrides = Vec::new();
        if let Some(arr) = obj.get("row_overrides").and_then(|x| x.as_array()) {
            for item in arr {
                let tier = get_str(item, "tier");
                let layer = get_str(item, "layer");
                let sku = get_str(item, "sku");
                if !tier.is_empty() && !layer.is_empty() && !sku.is_empty() {
                    row_overrides.push(RowOverride { tier, layer, sku });
                }
            }
        }
        let mut part_overrides = Vec::new();
        if let Some(arr) = obj.get("part_overrides").and_then(|x| x.as_array()) {
            for item in arr {
                let tier = get_str(item, "tier");
                let layer = get_str(item, "layer");
                let chassis = get_str(item, "chassis");
                if tier.is_empty() || layer.is_empty() || chassis.is_empty() {
                    continue;
                }
                let engine = get_str(item, "engine");
                let psu = get_str(item, "psu");
                let psu_qty = get_str(item, "psu_qty").parse::<u32>().unwrap_or(1).max(1);
                let mut boards = Vec::new();
                if let Some(ba) = item.get("boards").and_then(|x| x.as_array()) {
                    for b in ba {
                        let sku = get_str(b, "sku");
                        let qty = get_str(b, "qty").parse::<u32>().unwrap_or(0);
                        if !sku.is_empty() && qty > 0 {
                            boards.push(PartCount { sku, qty });
                        }
                    }
                }
                part_overrides.push(PartOverride {
                    tier,
                    layer,
                    chassis,
                    engine,
                    boards,
                    psu,
                    psu_qty,
                });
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
            indoor_people: get_str_list(&v, "indoor_people"),
            indoor_area: get_str_list(&v, "indoor_area"),
            indoor_zones: get_str(&v, "indoor_zones"),
            outdoor_people: get_str_list(&v, "outdoor_people"),
            outdoor_area: get_str_list(&v, "outdoor_area"),
            outdoor_zones: get_str(&v, "outdoor_zones"),
            answers,
            excluded_layers,
            demand_json,
            demand_human,
            review_unconfirmed,
            confirmed_rows,
            row_overrides,
            part_overrides,
        })
    }

    pub fn is_empty(&self) -> bool {
        let count_empty = |s: &str| {
            let t = s.trim();
            t.is_empty() || t.parse::<f64>().is_ok_and(|n| n == 0.0)
        };
        self.scene.is_empty()
            && self.terminals.is_empty()
            && self.area.is_empty()
            && self.wireless_tier.is_empty()
            && self.brand.is_empty()
            && self.note.is_empty()
            && self.scopes.is_empty()
            && self.wired_points.is_empty()
            && self.camera_count.is_empty()
            && count_empty(&self.panel_rooms)
            && list_is_empty(&self.indoor_people)
            && list_is_empty(&self.indoor_area)
            && count_empty(&self.indoor_zones)
            && list_is_empty(&self.outdoor_people)
            && list_is_empty(&self.outdoor_area)
            && count_empty(&self.outdoor_zones)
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
                        notices.push("· 完善需求：有多办公点互通需求 → 按 SD-WAN 口径配支持 SD-WAN 的网关（未说明总部有公网 IP 时优先 SD-WAN）".into());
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
            // D-875：已有 PoE 接入交换层（例如多门店方案每店一台门店 PoE 交换机）时，
            // 先看这些层现有的 PoE 口需求是否已覆盖摄像头数；覆盖了就不再补重复的监控交换机。
            let existing_poe: u32 = crate::plan::poe_layer_rows(demand)
                .iter()
                .map(|&i| {
                    let l = &demand.lines[i];
                    let per = l
                        .hard
                        .iter()
                        .filter_map(|req| match req.slot.as_str() {
                            "poe" => match req.kind {
                                Kind::AtLeast(v) if v > 0.0 => Some(v.ceil() as u32),
                                Kind::Present => Some(1),
                                _ => None,
                            },
                            _ => None,
                        })
                        .max()
                        .unwrap_or(1);
                    per.saturating_mul(l.qty)
                })
                .sum();
            if existing_poe >= cams {
                notices.push(format!(
                    "· 完善需求：监控网 {cams} 个摄像头已由现有 PoE 接入交换层覆盖（共 {existing_poe} 路），不重复补监控交换机"
                ));
            } else {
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
            }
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
            // 解析阶段已按房间数生成面板 AP 层时，这里只更新数量，避免同一次需求被叠加两次 AP。
            let existing_panel = demand.lines.iter_mut().find(|l| {
                l.class.as_deref() == Some("ap")
                    && l.hard.iter().any(|req| {
                        req.slot == "form"
                            && matches!(req.kind, Kind::AtLeast(v) if (v - 1.0).abs() < 0.01)
                    })
                    && l.hard.iter().any(|req| {
                        req.slot == "form"
                            && matches!(req.kind, Kind::AtMost(v) if (v - 1.0).abs() < 0.01)
                    })
            });
            if let Some(existing) = existing_panel {
                existing.qty = rooms;
                notices.push(format!(
                    "· 完善需求：单间数 {rooms} 间 → 已有面板 AP 层更新为 {rooms} 台（不重复叠加）"
                ));
            } else {
                demand.lines.push(line(
                    "面板 AP（按完善需求单间数补的）",
                    "ap",
                    rooms,
                    exact_form(1.0),
                    None,
                ));
                notices.push(format!(
                    "· 完善需求：单间数 {rooms} 间 → 补 {rooms} 台面板 AP（每间 1 台）"
                ));
            }
            derived_ap_total += rooms;
            detailed = true;
        }
        let mut add_zone = |title: &str,
                            people_s: &[String],
                            area_s: &[String],
                            zones_s: &str,
                            code: f64,
                            total: &mut u32| {
            // 显式写 0（或无效值）表示没有该类开放区域、不推导；旧调用不传该字段（空串）仍按 1 个区域兼容。
            let zones: usize = if zones_s.trim().is_empty() {
                people_s.len().max(area_s.len()).max(1)
            } else {
                positive_count(zones_s).unwrap_or(0) as usize
            };
            if zones == 0 {
                return false;
            }
            let kind_name = match code as u32 {
                2 => "吸顶 AP",
                4 => "室外 AP",
                _ => "AP",
            };
            let mut total_qty: u32 = 0;
            let mut max_per_ap: f64 = 0.0;
            let mut zone_desc: Vec<String> = Vec::new();
            for i in 0..zones {
                let ps = people_s.get(i).map(String::as_str).unwrap_or("");
                let as_ = area_s.get(i).map(String::as_str).unwrap_or("");
                let p = positive_num(ps);
                let a = positive_num(as_);
                if p.is_none() && a.is_none() {
                    continue;
                }
                let qty = derive_ap_count(p, a);
                if qty == 0 {
                    continue;
                }
                if let Some(p) = p {
                    max_per_ap = max_per_ap.max((p / qty as f64).ceil().max(1.0));
                }
                total_qty = total_qty.saturating_add(qty);
                let desc = match (p, a) {
                    (Some(p), Some(a)) => format!("第{}个 {} 人 / {} ㎡ → {qty} 台", i + 1, p.round(), a.round()),
                    (Some(p), None) => format!("第{}个 {} 人 → {qty} 台", i + 1, p.round()),
                    (None, Some(a)) => format!("第{}个 {} ㎡ → {qty} 台", i + 1, a.round()),
                    (None, None) => unreachable!(),
                };
                zone_desc.push(desc);
            }
            if total_qty == 0 {
                return false;
            }
            let mut hard = exact_form(code);
            if max_per_ap > 0.0 {
                hard.push(Requirement { slot: "ap_capacity".into(), kind: Kind::AtLeast(max_per_ap) });
            }
            demand.lines.push(line(
                &format!("{title} AP（按完善需求补的）"),
                "ap",
                total_qty,
                hard,
                None,
            ));
            *total = total.saturating_add(total_qty);
            if zones > 1 {
                notices.push(format!(
                    "· 完善需求：{title} → 补 {total_qty} 台{kind_name}（{zones} 个独立区域分别计算：{}）",
                    zone_desc.join("；")
                ));
            } else {
                let ps = people_s.first().map(String::as_str).unwrap_or("");
                let as_ = area_s.first().map(String::as_str).unwrap_or("");
                let p = positive_num(ps);
                let a = positive_num(as_);
                let basis = match (p, a) {
                    (Some(p), Some(a)) => format!("人数 {}、面积 {} ㎡ → 取覆盖/带机较大值 {total_qty} 台", p.round(), a.round()),
                    (Some(p), None) => format!("人数 {} → 按 300 人/AP 推 {total_qty} 台", p.round()),
                    (None, Some(a)) => format!("面积 {} ㎡ → 按 100㎡/AP 推 {total_qty} 台", a.round()),
                    (None, None) => unreachable!(),
                };
                notices.push(format!("· 完善需求：{title} → 补 {total_qty} 台{kind_name}（{basis}）"));
            }
            true
        };
        if add_zone("室内开放区域", &r.indoor_people, &r.indoor_area, &r.indoor_zones, 2.0, &mut derived_ap_total) {
            detailed = true;
        }
        if add_zone("室外开放区域", &r.outdoor_people, &r.outdoor_area, &r.outdoor_zones, 4.0, &mut derived_ap_total) {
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
        let p = r.indoor_people.iter().filter_map(|s| positive_num(s)).sum::<f64>()
            + r.outdoor_people.iter().filter_map(|s| positive_num(s)).sum::<f64>();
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

#[cfg(test)]
mod zone_tests {
    use super::*;

    fn empty_demand() -> Demand {
        Demand {
            title: String::new(),
            lines: Vec::new(),
            rules: Vec::new(),
            ctx: BTreeMap::new(),
            poe_load_w: None,
            optical_ok: false,
            legacy_ethernet: false,
            uplink_ports_reserved: None,
        }
    }

    #[test]
    fn independent_open_zones_use_each_zone_values() {
        let r = Refinement::parse(
            r#"{
                "scopes": ["无线覆盖"],
                "indoor_zones": "3",
                "indoor_people": ["80", "150", "80"],
                "indoor_area": ["300", "100", "300"],
                "outdoor_zones": "2",
                "outdoor_people": ["60", "30"],
                "outdoor_area": ["300", "100"]
            }"#,
        )
        .unwrap();
        let mut demand = empty_demand();
        let notices = apply_refinement(&mut demand, &r);
        let qty_of = |needle: &str| -> u32 {
            demand
                .lines
                .iter()
                .find(|l| l.label.contains(needle))
                .map(|l| l.qty)
                .unwrap_or(0)
        };
        // 室内：80/300→3 台，150/100→1 台（面积 1、人数 1 取大），80/300→3 台，合计 7 台（不是把 240/900 均分）。
        assert_eq!(qty_of("室内开放区域 AP"), 7);
        // 室外：60/300→3 台，30/100→1 台，合计 4 台。
        assert_eq!(qty_of("室外开放区域 AP"), 4);
        assert!(notices.iter().any(|n| n.contains("3 个独立区域分别计算") && n.contains("补 7 台吸顶 AP")), "{notices:#?}");
        assert!(notices.iter().any(|n| n.contains("2 个独立区域分别计算") && n.contains("补 4 台室外 AP")), "{notices:#?}");
        let indoor = demand.lines.iter().find(|l| l.label.contains("室内开放区域 AP")).unwrap();
        let cap = indoor.hard.iter().find(|h| h.slot == "ap_capacity").expect("每台 AP 带机量硬约束");
        match cap.kind {
            // 第 2 个区域 150 人只有 1 台 AP → 每台至少带 150 人（取各区最大值）。
            Kind::AtLeast(v) => assert!((v - 150.0).abs() < 1e-6, "每台 AP 带机量应取各区最大值 150：{v}"),
            ref other => panic!("unexpected kind: {other:?}"),
        }
    }

    #[test]
    fn explicit_zero_zones_derives_nothing() {
        let r = Refinement::parse(
            r#"{"scopes":["无线覆盖"],"indoor_zones":"0","indoor_people":["80"],"indoor_area":["300"],"outdoor_zones":"0","outdoor_people":["50"],"outdoor_area":["500"]}"#,
        )
        .unwrap();
        let mut demand = empty_demand();
        let _ = apply_refinement(&mut demand, &r);
        assert!(!demand.lines.iter().any(|l| l.label.contains("开放区域 AP")), "{:?}", demand.lines.iter().map(|l| l.label.clone()).collect::<Vec<_>>());
    }

    #[test]
    fn legacy_single_string_still_works() {
        let r = Refinement::parse(r#"{"scopes":["无线覆盖"],"indoor_people":"80","indoor_area":"300"}"#).unwrap();
        let mut demand = empty_demand();
        let notices = apply_refinement(&mut demand, &r);
        let indoor = demand.lines.iter().find(|l| l.label.contains("室内开放区域 AP")).unwrap();
        assert_eq!(indoor.qty, 3);
        assert!(notices.iter().any(|n| n.contains("补 3 台吸顶 AP")), "{notices:#?}");
    }

    #[test]
    fn prefill_profile_maps_scene_rooms_and_cameras() {
        let profile = serde_json::json!({
            "scene": "hotel",
            "rooms": 126,
            "ap_is_panel": true,
            "wifi": true,
            "cameras": 12
        });
        let r = prefill_from_profile(&profile);
        assert_eq!(r.scene, "酒店 / 公寓");
        assert_eq!(r.answers.get("q_place").map(String::as_str), Some("酒店 / 公寓"));
        assert!(r.scopes.contains(&"无线覆盖".to_string()));
        assert!(r.scopes.contains(&"监控网".to_string()));
        assert_eq!(r.panel_rooms, "126");
        assert_eq!(r.camera_count, "12");
        let explicit = prefill_from_profile(&serde_json::json!({
            "scene": "hotel", "rooms": 126, "aps": 10, "ap_is_panel": false, "wifi": true
        }));
        assert!(explicit.panel_rooms.is_empty(), "明确写了台数时不应拿房间数预填单间数");
    }

    #[test]
    fn prefill_profile_multi_site_skips_monitoring_scope() {
        // D-875：多门店需求里每店摄像头已由门店 PoE 层覆盖，不再预填独立「监控网」。
        let r = prefill_from_profile(&serde_json::json!({
            "cameras": 42,
            "stores": 7,
            "cameras_per_store": 6
        }));
        assert!(!r.scopes.contains(&"监控网".to_string()), "多门店不应预填监控网：{r:?}");
        assert!(r.camera_count.is_empty());
    }

    #[test]
    fn monitoring_scope_does_not_duplicate_existing_store_poe_layers() {
        // D-875：已有 7 台门店 PoE 交换机（每台 6 路）时，监控网 42 路不再重复补 6 台。
        let mut demand = empty_demand();
        for i in 0..7 {
            let mut l = line(
                &format!("门店 PoE 接入交换机（第{}店）", i + 1),
                "switch",
                1,
                vec![
                    Requirement { slot: "copper_ports".into(), kind: Kind::AtLeast(7.0) },
                    Requirement { slot: "poe".into(), kind: Kind::AtLeast(6.0) },
                ],
                None,
            );
            l.auto_added = false;
            demand.lines.push(l);
        }
        let r = Refinement {
            scopes: vec!["监控网".into()],
            camera_count: "42".into(),
            ..Refinement::default()
        };
        let notices = apply_refinement(&mut demand, &r);
        assert_eq!(demand.lines.len(), 7, "不应再补监控 PoE 交换机");
        assert!(notices.iter().any(|n| n.contains("不重复补监控交换机")), "{notices:#?}");
    }

    #[test]
    fn existing_panel_ap_line_is_updated_not_duplicated() {
        let mut demand = empty_demand();
        let mut ap = line("无线覆盖", "ap", 126, exact_form(1.0), None);
        ap.hard = exact_form(1.0);
        demand.lines.push(ap);
        let r = Refinement {
            scopes: vec!["无线覆盖".into()],
            panel_rooms: "126".into(),
            ..Refinement::default()
        };
        let notices = apply_refinement(&mut demand, &r);
        let aps: u32 = demand.lines.iter().filter(|l| l.class.as_deref() == Some("ap")).map(|l| l.qty).sum();
        assert_eq!(aps, 126, "已有面板 AP 层应更新数量而不是叠成 252");
        assert!(notices.iter().any(|n| n.contains("不重复叠加")));
    }
}
