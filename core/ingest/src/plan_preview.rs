//! M5 B 版单壳只读「方案预览」共享实现（D-776）。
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

/// 缺口层明细（层名 + 需求台数）：结果页人工选型与导出缺口行用。
#[derive(Debug, Clone, PartialEq)]
pub struct MissingLine {
    pub layer: String,
    pub qty: u32,
}

/// 一档方案。
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewTier {
    pub tier: String,
    pub label: String,
    pub deliverable: bool,
    pub rows: Vec<PreviewRow>,
    pub missing: Vec<String>,
    /// 与 `missing` 一一对应的缺口明细（带台数）。
    pub missing_lines: Vec<MissingLine>,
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

/// 层名末尾的括号说明（如「PoE 接入交换机（按 26 台 AP 自动定端口）」
/// 「扩展硬盘（随网关配）」「出口网关（按整网常规补的，不需要可删）」）。
/// 拆出来让壳层把说明放到下一行展示，层名标签只显示是什么设备；
/// 原始层名仍保留在 `layer` / `layer_key` 供删层与回传使用，不改变 core 语义。
fn split_auto_layer(label: &str, _auto_added: bool) -> (String, String) {
    if let Some(start) = label.rfind('（') {
        if label.ends_with('）') && start > 0 {
            let end = label.len() - '）'.len_utf8();
            if start + '（'.len_utf8() <= end {
                let note = label[start + '（'.len_utf8()..end].trim();
                if !note.is_empty() {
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
        let missing_lines = set
            .missing
            .iter()
            .map(|m| MissingLine {
                layer: m.clone(),
                qty: demand
                    .lines
                    .iter()
                    .find(|l| l.label == *m)
                    .map(|l| l.qty.max(1))
                    .unwrap_or(1),
            })
            .collect();
        out.push(PreviewTier {
            tier: set.tier.key().to_string(),
            label: set.tier.label().to_string(),
            deliverable,
            rows,
            missing: set.missing.clone(),
            missing_lines,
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
    let file_demand: Option<serde_json::Value> = if let Some(raw) = &refinement.demand_json {
        let v: serde_json::Value = serde_json::from_str(raw)
            .map_err(|e| format!("附件需求 JSON 格式不对：{e}"))?;
        Some(v)
    } else {
        None
    };
    let file_has_lines = file_demand
        .as_ref()
        .and_then(|v| v.get("lines"))
        .and_then(|x| x.as_array())
        .map(|a| !a.is_empty())
        .unwrap_or(false);
    // 纯附件需求（输入框为空、已解析出附件设备行、没有补充说明）：直接用附件需求，
    // 不再把空字符串送进规则 → 内置改写 → 本地语义兜底（省掉一次无意义的本地模型启动与权重哈希）。
    let skip_text_parse = text.trim().is_empty() && file_has_lines && refinement.note.trim().is_empty();
    let mut note_warning: Option<String> = None;
    let parsed = if skip_text_parse {
        None
    } else if !refinement.note.trim().is_empty() {
        // 补充说明不参与外部 CLI 缓存 key：原句已主动外部解析过时，复用同一口径，
        // 避免拼接 note 后缓存未命中而退回规则解析（硬约束变样）。
        if let Some(cached) = text_request::cached_forced_external_outcome(text) {
            note_warning = Some(format!(
                "· 完善需求：补充说明「{}」已保留，本次按原句的外部 CLI 解析结果生成",
                refinement.note.trim()
            ));
            Some(cached)
        } else {
            let combined = format!("{}\n{}", text.trim_end(), refinement.note.trim());
            Some(match text_request::parse_text(&combined, &cap) {
                out @ TextParseOutcome::Parsed { .. } => out,
                _ => {
                    note_warning = Some(format!(
                        "· 完善需求：补充说明「{}」未能并入结构化需求，按原需求文本解析",
                        refinement.note.trim()
                    ));
                    text_request::parse_text(text, &cap)
                }
            })
        }
    } else {
        Some(text_request::parse_text(text, &cap))
    };
    let (mut status, mut human, normalization_line, demand_value) = if parsed.is_none() {
        (
            "parsed".to_string(),
            refinement
                .demand_human
                .clone()
                .unwrap_or_else(|| "按附件解析出的需求生成".to_string()),
            Some("· 需求来自附件解析（parse_demand_file）".to_string()),
            file_demand.clone().unwrap_or(serde_json::Value::Null),
        )
    } else {
      match parsed.expect("checked some") {
        TextParseOutcome::Parsed {
            human,
            demand,
            normalization_line,
            profile: _,
        } if !text.trim().is_empty() => {
            // 输入框改了文字就以新文字为准；附件仍在时并入同一份需求，别让旧附件 JSON 把新文字盖掉。
            if file_has_lines {
                let raw = refinement.demand_json.clone().unwrap_or_default();
                let merged = crate::file_request::merge_demand_jsons(&[demand.to_string(), raw])?;
                let merged_value: serde_json::Value = serde_json::from_str(&merged.demand_json)
                    .map_err(|e| format!("合并后的需求 JSON 格式不对：{e}"))?;
                let file_human = refinement
                    .demand_human
                    .clone()
                    .unwrap_or_else(|| merged.human.clone());
                let note = match normalization_line.as_ref() {
                    Some(line) => format!("{line}；已并入附件解析需求（parse_demand_file）"),
                    None => "· 需求已合并输入框文字与附件解析（parse_demand_file）".to_string(),
                };
                let merged_status = if normalization_line.is_some() {
                    "normalized"
                } else {
                    "parsed"
                };
                (
                    merged_status.to_string(),
                    format!("{human}\n\n【附件】{file_human}"),
                    Some(note),
                    merged_value,
                )
            } else {
                let status = if normalization_line.is_some() {
                    "normalized"
                } else {
                    "parsed"
                };
                (status.to_string(), human, normalization_line, demand)
            }
        }
        TextParseOutcome::Parsed {
            human,
            demand,
            normalization_line,
            profile: _,
        } if file_has_lines => (
            "parsed".to_string(),
            refinement
                .demand_human
                .clone()
                .unwrap_or_else(|| human.clone()),
            Some("· 需求来自附件解析（parse_demand_file）".to_string()),
            file_demand.clone().unwrap_or(demand),
        ),
        TextParseOutcome::Parsed {
            human,
            normalization_line,
            demand: _,
            profile: _,
        } => {
            let status = if normalization_line.is_some() {
                "normalized"
            } else {
                "parsed"
            };
            (status.to_string(), human, normalization_line, serde_json::Value::Null)
        }
        TextParseOutcome::Refused {
            human,
            normalization_line,
            error,
        } => {
            if file_has_lines {
                let file_human = refinement
                    .demand_human
                    .clone()
                    .unwrap_or_else(|| "按附件解析出的需求生成".to_string());
                (
                    "parsed".to_string(),
                    file_human,
                    Some("· 需求来自附件解析（parse_demand_file）".to_string()),
                    file_demand.clone().unwrap_or(serde_json::Value::Null),
                )
            } else if file_demand.is_some() && !text.trim().is_empty() {
                return Ok(PlanPreviewOutcome {
                    status: "refused".into(),
                    human: refinement
                        .demand_human
                        .clone()
                        .unwrap_or_else(|| "附件没有解析出可配单的设备行".to_string()),
                    normalization_line: None,
                    error: Some("附件需求没有可配单的设备行".to_string()),
                    parse_notes: caps_vec(cap_warning),
                    out_of_scope: Vec::new(),
                    beyond_capacity: Vec::new(),
                    config_source: String::new(),
                    candidates_count: 0,
                    notices: Vec::new(),
                    questions: Vec::new(),
                    tiers: Vec::new(),
                });
            } else if !refinement.is_empty() {
                // 需求画像为空但有补充内容：先交下方 refine::apply_refinement 生成设备行。
                ("refused".to_string(), human, normalization_line, serde_json::Value::Null)
            } else {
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
        }
      }
    };
    // 需求画像为空（无输入文本 / 文本没解析出需求）时，若补充内容非空则从空需求起步，
    // 由下方 refine::apply_refinement 按补充项（有线点位 / 摄像头 / 无线覆盖 / 外网宽带）生成设备行。
    let (demand_value, supplemental_only) = if demand_value.is_null() && !refinement.is_empty() {
        (
            serde_json::json!({
                "lines": [],
                "parse_notes": [],
                "out_of_scope": [],
                "beyond_capacity": [],
                "context": {}
            }),
            true,
        )
    } else {
        (demand_value, false)
    };
    if demand_value.is_null() {
        return Ok(PlanPreviewOutcome {
            status: "refused".into(),
            human: "没有解析出可配单的需求".to_string(),
            normalization_line,
            error: Some("需求为空".to_string()),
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
    let mut demand = if supplemental_only {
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
    } else {
        demand_from_value(&demand_value)?
    };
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
    if supplemental_only {
        status = "parsed".into();
        human = "已按完善需求补充的内容生成需求".to_string();
        refinement_notices.insert(0, "· 需求来自完善需求补充内容（输入框未解析出设备行）".into());
    }
    // 用户在结果页删掉的自动补层（只删 auto_added 行，客户原文行不删）。
    let _ = crate::refine::apply_exclusions(&mut demand, &refinement);
    if !refinement.excludes("无线 PoE 接入交换机（按无线覆盖常规补的，不需要可删）") {
        if let Some(msg) = plan::ensure_wireless_access_switch(&mut demand) {
            refinement_notices.push(msg);
        }
    }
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
    if let Some(msg) = plan::apply_terminal_capacity(&mut demand, Some(&cands)) {
        notices.push(msg);
    }
    // D-823 / D-873：外网宽带按逐条速率分档、按条数累加出口网关端口硬门槛（2×1000M 要 2 个千兆口，单条 2000M 要 1 个 2.5G 口）。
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
    if demand.lines.is_empty() {
        return Ok(PlanPreviewOutcome {
            status: "refused".into(),
            human: "完善需求里还没有可配单的设备，请填写有线点位、摄像头个数或无线覆盖区域等需要覆盖的网络。"
                .to_string(),
            normalization_line,
            error: Some("完善需求未产生可配单设备行".to_string()),
            parse_notes,
            out_of_scope,
            beyond_capacity,
            config_source: String::new(),
            candidates_count: 0,
            notices,
            questions: Vec::new(),
            tiers: Vec::new(),
        });
    }
    let questions = preview_questions(&demand);
    let subs = plan::load_substitutions(&db);
    let cases = plan::load_cases_excluding(&db, "golden案例集");
    let (_triages, mut sets, plan_notices) =
        plan::plan_all_tiers_full(&demand, &cands, &cfg, &known, Some(&subs), &cases, &rig);
    notices.extend(plan_notices);
    if let Some(w) = cap_warning {
        notices.push(w);
    }
    // 结果页人工确认 / 改型 / 改框式子件：校验与合计重算都在 core 完成（R-01）。
    notices.extend(crate::manual_edit::apply_manual_edits(
        &mut sets,
        &demand,
        &cands,
        &rig,
        &refinement,
    ));
    // D-870：「标配硬盘」→ 网关硬盘槽位 + 1 个官网兼容硬盘配件行。
    if !refinement.excludes("扩展硬盘（随网关配）") {
        notices.extend(plan::append_expandable_storage_drive(&mut sets, &demand, &db));
    }
    // 清单明确写了光模块（或写了满配光模块）：按数量补成方案行，界面和导出共用这份结果。
    notices.extend(plan::append_explicit_optical_modules(&mut sets, &demand, &db));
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