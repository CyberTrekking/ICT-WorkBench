//! M5 双壳只读「方案预览」共享实现（D-776）。
//!
//! 与 CLI `plan_network` 共用同一套 core 流程入口：文本解析 → 候选召回 → 自动补层
//! （AC / 网关 / 终端容量 / PoE / 补参问题）→ `plan_all_tiers_full` 出三档。
//! 本模块**不实现**任何业务规则，只把 core 已算好的结果整理成结构体给 FFI 壳展示；
//! 与 CLI 的差异是只输出只读预览所需字段（三档行 / 合计 / 缺口 / 提示），不写文件、不审计。
//! 解析能力表与 CLI 一致（`text_request::load_capacity`），读不到时仍按既有降级口径并带出 warning。

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use ictwb_scoring::Config;
use ictwb_tier::Tier;

use crate::plan::{self, Cand, Demand, PlanSet, Rig};
use crate::text_request::{self, TextParseOutcome};

/// 一档方案里的行。
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewRow {
    pub tier: String,
    pub layer: String,
    pub sku: String,
    pub qty: u32,
    pub unit_price: f64,
    pub unit_cost: f64,
    pub grade: String,
    pub score: f64,
    pub note: String,
    pub assembly: String,
    pub subtotal_price: f64,
    pub subtotal_cost: f64,
    /// 引擎自动补的层（网关 / 无线控制器 / 完善需求推导），结果页可给删除入口。
    pub auto_added: bool,
    /// 去掉「（按xx补的，不需要可删）」后缀后的层名，用于结果页标签显示。
    pub layer_title: String,
    /// 从自动补层层名里拆出的说明文字，结果页放在第二行醒目展示。
    pub auto_note: String,
    /// 删层回传 core 用的原始 key（与 `layer` 同值）。
    pub layer_key: String,
}

/// 一档方案。
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewTier {
    pub tier: String,
    pub label: String,
    pub deliverable: bool,
    pub rows: Vec<PreviewRow>,
    pub missing: Vec<String>,
    pub orphans: Vec<String>,
    pub blockers: Vec<String>,
    pub total_price: f64,
    pub total_cost: f64,
    pub total_qty: u32,
}

/// 补参问题（只给客户答得上的生意问题，最多 `max_questions` 条）。
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewQuestion {
    pub id: String,
    pub text: String,
    pub options: Vec<String>,
    pub fills: Vec<String>,
}

/// 方案预览完整结果。
#[derive(Debug, Clone, PartialEq)]
pub struct PlanPreviewOutcome {
    pub status: String,
    pub human: String,
    pub normalization_line: Option<String>,
    pub error: Option<String>,
    pub parse_notes: Vec<String>,
    pub out_of_scope: Vec<String>,
    pub beyond_capacity: Vec<String>,
    pub config_source: String,
    pub candidates_count: u32,
    pub notices: Vec<String>,
    pub questions: Vec<PreviewQuestion>,
    pub tiers: Vec<PreviewTier>,
}

/// 读取设备品类表（与 CLI 同格式：每行 `型号<TAB>品类`）。
fn load_class_map(path: &str) -> BTreeMap<String, String> {
    plan::load_class(path)
}

/// 把解析结果（需求 JSON）转成引擎 `Demand`。
fn demand_from_value(v: &serde_json::Value) -> Result<Demand, String> {
    // `parse_demand` 读的是“需求 JSON 文本”；这里保留同一条解析路径，不另写映射。
    plan::parse_demand(&serde_json::to_string(v).map_err(|e| e.to_string())?)
}

/// 与 CLI 相同的“需求还缺哪些问题”筛选（D-422）：只输出问题与选项，不自动作答。
fn preview_questions(demand: &Demand) -> Vec<PreviewQuestion> {
    let flow = crate::ask::AskFlow::builtin();
    let mut covered: BTreeSet<String> = BTreeSet::new();
    for l in &demand.lines {
        for r in &l.hard {
            covered.insert(r.slot.clone());
        }
        for e in &l.expect {
            covered.insert(e.slot.clone());
        }
        if l.class.as_deref() == Some("ap") {
            covered.insert("need_wireless".into());
        }
    }
    for k in demand.ctx.keys() {
        covered.insert(k.clone());
    }
    let wanted: Vec<&str> = flow
        .questions
        .iter()
        .flat_map(|q| if q.gates.is_empty() { q.fills.iter() } else { q.gates.iter() })
        .filter(|f| !covered.contains(*f))
        .map(|f| f.as_str())
        .collect();
    let mut qs = flow.plan(&wanted);
    qs.sort_by_key(|q| q.priority);
    qs.into_iter()
        .map(|q| PreviewQuestion {
            id: q.id.clone(),
            text: q.text.clone(),
            options: q.options.iter().map(|o| o.label.clone()).collect(),
            fills: q.fills.clone(),
        })
        .collect()
}

/// 自动补层的层名里带着一句给客户看的括号说明（如「（按整网常规补的，不需要可删）」）。
/// 拆出来让壳层把说明放到第二行醒目展示，层名标签保持干净；只在结构化 `auto_added=true` 时拆。
fn split_auto_layer(label: &str, auto_added: bool) -> (String, String) {
    if !auto_added {
        return (label.to_string(), String::new());
    }
    if let Some(start) = label.rfind('（') {
        if label.ends_with('）') && start > 0 {
            let end = label.len() - '）'.len_utf8();
            if start + '（'.len_utf8() <= end {
                let note = &label[start + '（'.len_utf8()..end];
                if note.contains("补的") {
                    return (label[..start].trim().to_string(), note.to_string());
                }
            }
        }
    }
    (label.to_string(), String::new())
}

fn tiers_from_sets(
    sets: &[PlanSet],
    demand: &Demand,
    cands: &[Cand],
) -> Vec<PreviewTier> {
    let mut out = Vec::new();
    for set in sets {
        let blockers = plan::deliverability_blockers(set, demand, cands);
        let deliverable = set.is_structurally_complete() && blockers.is_empty();
        let lines = set.delivery_lines();
        let totals = ictwb_delivery::totals(&lines);
        let rows = set
            .rows
            .iter()
            .map(|r| {
                let sku = r.cand.sku.clone();
                let qty = r.qty;
                let unit_price = r.cand.price;
                let unit_cost = r.cand.cost;
                let layer_key = r.layer.clone().unwrap_or_else(|| r.label.clone());
                let (layer_title, auto_note) = split_auto_layer(&layer_key, r.auto_added);
                PreviewRow {
                    tier: set.tier.key().to_string(),
                    layer: layer_key.clone(),
                    layer_title,
                    auto_note,
                    layer_key,
                    auto_added: r.auto_added,
                    sku,
                    qty,
                    unit_price,
                    unit_cost,
                    grade: r.cand.grade.as_str().to_string(),
                    score: r.score,
                    note: r.note.clone().unwrap_or_default(),
                    assembly: r.cand.assembly.clone().unwrap_or_default(),
                    subtotal_price: unit_price * qty as f64,
                    subtotal_cost: unit_cost * qty as f64,
                }
            })
            .collect();
        out.push(PreviewTier {
            tier: set.tier.key().to_string(),
            label: set.tier.label().to_string(),
            deliverable,
            rows,
            missing: set.missing.clone(),
            orphans: set.orphans.clone(),
            blockers,
            total_price: totals.price,
            total_cost: totals.cost,
            total_qty: totals.qty,
        });
    }
    // 固定按 经济 / 均衡 / 性能 顺序；`plan_all_tiers_full` 本来就是这个顺序，这里兜底。
    out.sort_by_key(|t| match t.tier.as_str() {
        "economy" => 0,
        "balanced" => 1,
        "performance" => 2,
        _ => 9,
    });
    out
}

/// 文本需求 → 三档方案预览。只读库与配置，不写盘、不联网。
///
/// `db_path` / `class_path` / `config_path` 为 `None` 时用 CLI 默认路径
/// （`.local/ictwb.db` / `.local/device-class.tsv` / `config/weights.json`）。
pub fn plan_preview(
    text: &str,
    root: Option<&std::path::Path>,
) -> Result<PlanPreviewOutcome, String> {
    plan_preview_with_wan(text, &[], &[], root)
}

/// D-823：带外网宽带逐条速率（Mbps 字符串）的只读预览入口。
/// 普通宽带未填按默认 1000Mbps、专线未填跳过；算出的总带宽会落成出口网关速率硬门槛。
pub fn plan_preview_with_wan(
    text: &str,
    broadband_rates: &[String],
    leased_rates: &[String],
    root: Option<&std::path::Path>,
) -> Result<PlanPreviewOutcome, String> {
    plan_preview_with_refinement(text, broadband_rates, leased_rates, "", root)
}

/// D-825：带完善需求 JSON（场景 / 规模 / 覆盖面积 / 场景网络需求等）的只读预览入口。
/// 所有推导与自动补层都在 core `refine` 模块完成，壳层只负责把填写内容原样传进来。
pub fn plan_preview_with_refinement(
    text: &str,
    broadband_rates: &[String],
    leased_rates: &[String],
    refinement_json: &str,
    root: Option<&std::path::Path>,
) -> Result<PlanPreviewOutcome, String> {
    let refinement = crate::refine::Refinement::parse(refinement_json)?;
    // 资源路径统一由 root（仓库/安装目录）解析；未给 root 时从当前目录向上找仓库根。
    let root_buf = root.map(|p| p.to_path_buf()).or_else(find_repo_root);
    let res = |rel: &str| -> Option<String> {
        root_buf
            .as_ref()
            .map(|r| r.join(rel))
            .filter(|p| p.exists())
            .map(|p| p.to_string_lossy().to_string())
    };
    let (cap, cap_warning) = text_request::load_capacity(None);
    // 补充说明进同一条解析入口；若补充说明把整句解析带偏成拒答，则退回原需求文本并出声，不破坏原需求。
    let mut note_warning: Option<String> = None;
    let parsed = if !refinement.note.trim().is_empty() {
        let combined = format!("{}\n{}", text.trim_end(), refinement.note.trim());
        match text_request::parse_text(&combined, &cap) {
            out @ TextParseOutcome::Parsed { .. } => out,
            _ => {
                note_warning = Some(format!(
                    "· 完善需求：补充说明「{}」未能并入结构化需求，按原需求文本解析",
                    refinement.note.trim()
                ));
                text_request::parse_text(text, &cap)
            }
        }
    } else {
        text_request::parse_text(text, &cap)
    };
    let (status, human, normalization_line, demand_value) = match parsed {
        TextParseOutcome::Parsed {
            human,
            demand,
            normalization_line,
        } => {
            let status = if normalization_line.is_some() {
                "normalized"
            } else {
                "parsed"
            };
            (status.to_string(), human, normalization_line, demand)
        }
        TextParseOutcome::Refused {
            human,
            normalization_line,
            error,
        } => {
            return Ok(PlanPreviewOutcome {
                status: "refused".into(),
                human,
                normalization_line,
                error: Some(error),
                parse_notes: caps_vec(cap_warning),
                out_of_scope: Vec::new(),
                beyond_capacity: Vec::new(),
                config_source: String::new(),
                candidates_count: 0,
                notices: Vec::new(),
                questions: Vec::new(),
                tiers: Vec::new(),
            });
        }
    };
    let mut demand = demand_from_value(&demand_value)?;
    let parse_notes = demand_value
        .get("parse_notes")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();
    let out_of_scope = demand_value
        .get("out_of_scope")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();
    let beyond_capacity = demand_value
        .get("beyond_capacity")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();
    let mut refinement_notices = crate::refine::apply_refinement(&mut demand, &refinement);
    // 用户在结果页删掉的自动补层（只删 auto_added 行，客户原文行不删）。
    let _ = crate::refine::apply_exclusions(&mut demand, &refinement);
    if let Some(w) = note_warning {
        refinement_notices.push(w);
    }

    let dbp = res(".local/ictwb.db").unwrap_or_else(|| ".local/ictwb.db".into());
    let regp = res("core/registry/slot-registry.yaml")
        .unwrap_or_else(|| "core/registry/slot-registry.yaml".into());
    let registry = ictwb_registry::Registry::load(PathBuf::from(&regp))
        .map_err(|e| format!("登记表读取失败：{e}"))?;
    let db = ictwb_db::Db::open(&dbp, &registry.to_schema())
        .map_err(|e| format!("开库失败：{e}"))?;
    let (cfg, cfg_src) = match res("config/weights.json") {
        Some(p) => Config::load(Some(&p)),
        None => Config::load(None),
    };
    let class_path = res(".local/device-class.tsv").unwrap_or_else(|| ".local/device-class.tsv".into());
    let classes = load_class_map(&class_path);

    let mut cands = plan::load_candidates(&db, &classes, demand.optical_ok);
    let mut notices: Vec<String> = Vec::new();
    notices.extend(refinement_notices);
    // D-823：外网宽带在补网关之前先落进需求上下文，单层需求也能据此补出口网关。
    notices.extend(plan::set_wan_bandwidth(&mut demand, broadband_rates, leased_rates));
    for m in plan::filter_home_routers(&mut cands, &demand) {
        notices.push(m);
    }
    let rig = Rig::load(&db, &classes);
    let models: Vec<String> = cands.iter().map(|c| c.sku.clone()).collect();
    let slots: Vec<String> = registry.slots.iter().map(|s| s.id.clone()).collect();
    let known = ictwb_match::rule_text::Known { slots: &slots, models: &models };

    plan::mark_poe_budget_required(&mut demand);
    if demand.rules.is_empty() {
        demand.rules = plan::load_rules(&db);
    }
    if let Some(msg) = plan::expand_optical(&mut demand, &cands) {
        notices.push(plan::strip_internal_marks(&msg));
    }
    if !refinement.excludes("无线控制器（按整网常规补的）") {
        if let Some(msg) = plan::ensure_wireless_controller(&mut demand, &cands) {
            notices.push(msg);
        }
    }
    let excluded_gateway = refinement.excludes("出口网关（按整网常规补的，不需要可删）")
        || refinement.excludes("出口网关（按外网宽带补的，不需要可删）");
    if !excluded_gateway {
        if let Some(msg) = plan::ensure_gateway(&mut demand, &cands) {
            notices.push(msg);
        }
        if let Some(msg) = plan::clamp_gateway_ports(&mut demand, &cands) {
            notices.push(msg);
        }
    }
    if let Some(msg) = plan::note_wireless_uplink_unmodelled(&demand) {
        notices.push(msg);
    }
    if let Some(msg) = plan::note_ap_without_wireless_spec(&demand) {
        notices.push(msg);
    }
    if let Some(msg) = plan::apply_terminal_capacity(&mut demand) {
        notices.push(msg);
    }
    // D-823：外网宽带合计 → 出口网关端口速率硬门槛（2000Mbps 要 2.5G 口）。
    if let Some(msg) = plan::apply_wan_bandwidth(&mut demand) {
        notices.push(msg);
    }
    if let Some(msg) = plan::require_ports_for_explicit_gateway(&mut demand, &cands) {
        notices.push(msg);
    }
    if let Some(msg) = plan::ensure_poe_need(&mut demand) {
        notices.push(msg);
    }
    if let Some(msg) = plan::note_wired_layer_without_requirement(&demand) {
        notices.push(msg);
    }
    let questions = preview_questions(&demand);
    let subs = plan::load_substitutions(&db);
    let cases = plan::load_cases_excluding(&db, "golden案例集");
    let (_triages, sets, plan_notices) =
        plan::plan_all_tiers_full(&demand, &cands, &cfg, &known, Some(&subs), &cases, &rig);
    notices.extend(plan_notices);
    if let Some(w) = cap_warning {
        notices.push(w);
    }
    let tiers = tiers_from_sets(&sets, &demand, &cands);
    let _ = Tier::all();
    Ok(PlanPreviewOutcome {
        status,
        human,
        normalization_line,
        error: None,
        parse_notes,
        out_of_scope,
        beyond_capacity,
        config_source: cfg_src,
        candidates_count: cands.len() as u32,
        notices,
        questions,
        tiers,
    })
}

fn caps_vec(w: Option<String>) -> Vec<String> {
    w.into_iter().collect()
}

/// 从当前目录逐级向上找仓库根（有 `.local/ictwb.db` 或 `core/registry/slot-registry.yaml` 的那一级）。
fn find_repo_root() -> Option<std::path::PathBuf> {
    crate::paths::find_repo_root()
}

/// 供 FFI 壳使用的资源根探测（不暴露真实文件系统细节给 UI）。
pub fn detect_repo_root() -> Option<String> {
    find_repo_root().map(|p| p.to_string_lossy().to_string())
}