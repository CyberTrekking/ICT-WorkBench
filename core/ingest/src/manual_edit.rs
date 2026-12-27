//! 结果页人工改动（确认 / 改型号 / 改框式子件）的 core 落点。
//!
//! 壳层只提交「哪一档哪一层改成了什么」，所有校验与合计重算在这里完成（R-01）。

use std::collections::BTreeMap;

use ictwb_schema::Grade;

use crate::plan::{Cand, PlanRow, PlanSet, Rig};
use crate::refine::{PartOverride, Refinement, RowOverride};

fn key(tier: &str, layer: &str) -> String {
    format!("{tier}|{layer}")
}

/// 找出该行对应的需求层（用于硬约束复核）。
fn line_hard<'a>(
    demand: &'a crate::plan::Demand,
    row: &PlanRow,
) -> Option<&'a [ictwb_match::Requirement]> {
    let label = row.layer.clone().unwrap_or_else(|| row.label.clone());
    demand
        .lines
        .iter()
        .find(|l| l.label == row.label || l.label == label || label.starts_with(&l.label))
        .map(|l| l.hard.as_slice())
}

/// 应用人工改型 + 改子件；返回给用户看的成功 / 拒绝说明。拒绝时保持原行不变。
pub fn apply_manual_edits(
    sets: &mut [PlanSet],
    demand: &crate::plan::Demand,
    cands: &[Cand],
    rig: &Rig,
    refinement: &Refinement,
) -> Vec<String> {
    let mut notices = Vec::new();
    if refinement.row_overrides.is_empty() && refinement.part_overrides.is_empty() {
        return notices;
    }
    let cand_by: BTreeMap<String, &Cand> = cands
        .iter()
        .map(|c| (c.sku.to_ascii_uppercase(), c))
        .collect();
    // 机箱在库里是 finished（如 MODEL-0533 / MODEL-0540），不在 rig.parts（只收子件角色）里；
    // 人工改子件时要能从整机候选里拿到机箱本身的价格与成本。
    let chassis_by: BTreeMap<String, &Cand> = cands
        .iter()
        .filter(|c| c.cls.as_deref() == Some("chassis"))
        .map(|c| (c.sku.clone(), c))
        .collect();
    for set in sets.iter_mut() {
        let tier = set.tier.key().to_string();
        for ov in refinement
            .row_overrides
            .iter()
            .filter(|o| o.tier == tier)
        {
            apply_row_override(set, demand, &cand_by, ov, &mut notices);
        }
        for ov in refinement
            .part_overrides
            .iter()
            .filter(|o| o.tier == tier)
        {
            apply_part_override(set, rig, &chassis_by, ov, &mut notices);
        }
    }
    notices
}

/// 交换机层和机框层视为同一大类：允许人工把整机行改成机框（再配子件），也允许机框改成整机。
fn classes_compatible(a: &str, b: &str) -> bool {
    a == b || (matches!(a, "switch" | "chassis") && matches!(b, "switch" | "chassis"))
}

/// 人工选到机框本身时，先给一条只含机箱的装配说明：结果页据此显示「改子件」按钮，
/// 子件保存后由 apply_part_override 换成真实装配清单并重算成本。
fn manual_chassis_marker(sku: &str) -> String {
    format!("组合型整机：{sku}×1")
}

fn apply_row_override(
    set: &mut PlanSet,
    demand: &crate::plan::Demand,
    cand_by: &BTreeMap<String, &Cand>,
    ov: &RowOverride,
    notices: &mut Vec<String>,
) {
    let Some(idx) = set
        .rows
        .iter()
        .position(|r| r.label == ov.layer || r.layer.as_deref() == Some(ov.layer.as_str()))
    else {
        // 这一层原来配不出（在 missing 里）——允许人工从库里指定一台成品补进去。
        if set.missing.iter().any(|m| m == &ov.layer) {
            add_missing_row(set, demand, cand_by, ov, notices);
        } else {
            notices.push(format!("· 改型未生效：{} 档找不到层「{}」", ov.tier, ov.layer));
        }
        return;
    };
    let old = set.rows[idx].cand.sku.clone();
    if old.eq_ignore_ascii_case(&ov.sku) {
        return;
    }
    let Some(target) = cand_by.get(&ov.sku.to_ascii_uppercase()) else {
        notices.push(format!(
            "· 改型未完成：{} 不在可选成品型号里（库里没有或未通过本单准入），{} 保持 {}",
            ov.sku, ov.layer, old
        ));
        return;
    };
    // 同品类校验：不允许把接入交换机改成防火墙之类跨品类顶替。
    if let (Some(a), Some(b)) = (set.rows[idx].cand.cls.as_deref(), target.cls.as_deref()) {
        if !classes_compatible(a, b) {
            notices.push(format!(
                "· 改型未完成：{} 与原行不是同一类设备，{} 保持 {}",
                ov.sku, ov.layer, old
            ));
            return;
        }
    }
    // 人工改型允许选不完全满足硬约束的型号（比如库里没有 8 个万兆光口的盒式机，
    // 用户明确要换成 4 万兆的盒式机）；但必须把不满足的项写进方案行，让人看得见。
    let mut problems: Vec<String> = Vec::new();
    if let Some(hard) = line_hard(demand, &set.rows[idx]) {
        if !hard.is_empty() {
            let j = ictwb_match::judge_all(hard, &target.facts);
            for (slot, _) in &j.blocked {
                problems.push(crate::plan::slot_label(slot).to_string());
            }
            for (slot, _) in &j.needs_review {
                let name = crate::plan::slot_label(slot).to_string();
                if !problems.contains(&name) {
                    problems.push(format!("{name}（待核对）"));
                }
            }
        }
    }
    let new_sku = target.sku.clone();
    let mut picked = (*target).clone();
    if picked.cls.as_deref() == Some("chassis") {
        picked.assembly = Some(manual_chassis_marker(&picked.sku));
    }
    set.rows[idx].cand = picked;
    set.rows[idx].score = 0.0;
    set.rows[idx].sub_to = None;
    set.rows[idx].note = Some(if problems.is_empty() {
        format!("人工改型：{old} → {new_sku}（已通过本层硬约束复核）")
    } else {
        format!(
            "人工指定型号：{new_sku}（未满足或待核对：{}；按人工决定采用，原自动方案 {old}）",
            problems.join("、")
        )
    });
    notices.push(format!(
        "· 已改型：{} 档「{}」{old} → {new_sku}，合计已按新成本重算",
        ov.tier, ov.layer
    ));
}

/// 原来没有候选的缺口层：人工指定一台成品，补成正式方案行。
/// 人工指定不要求硬约束全满足（否则缺口层永远选不进去），但必须把不满足项写清楚。
fn add_missing_row(
    set: &mut PlanSet,
    demand: &crate::plan::Demand,
    cand_by: &BTreeMap<String, &Cand>,
    ov: &RowOverride,
    notices: &mut Vec<String>,
) {
    let Some(line) = demand.lines.iter().find(|l| l.label == ov.layer) else {
        notices.push(format!(
            "· 人工选型未完成：{} 档找不到「{}」对应的需求行",
            ov.tier, ov.layer
        ));
        return;
    };
    let Some(target) = cand_by.get(&ov.sku.to_ascii_uppercase()) else {
        notices.push(format!(
            "· 人工选型未完成：{} 不在可选成品型号里，请从型号列表里选一台成品设备",
            ov.sku
        ));
        return;
    };
    let mut problems: Vec<String> = Vec::new();
    if !line.hard.is_empty() {
        let j = ictwb_match::judge_all(&line.hard, &target.facts);
        for (slot, _) in &j.blocked {
            problems.push(crate::plan::slot_label(slot).to_string());
        }
        for (slot, _) in &j.needs_review {
            let name = crate::plan::slot_label(slot).to_string();
            if !problems.contains(&name) {
                problems.push(format!("{name}（待核对）"));
            }
        }
    }
    let note = if problems.is_empty() {
        format!("人工指定型号：{}（已通过本层硬约束复核）", target.sku)
    } else {
        format!(
            "人工指定型号：{}（未满足或待核对：{}；按人工决定采用）",
            target.sku,
            problems.join("、")
        )
    };
    let qty = line.qty.max(1);
    let mut picked = (*target).clone();
    if picked.cls.as_deref() == Some("chassis") {
        picked.assembly = Some(manual_chassis_marker(&picked.sku));
    }
    set.rows.push(PlanRow {
        label: line.label.clone(),
        layer: Some(ov.layer.clone()),
        qty,
        cand: picked,
        score: 0.0,
        headroom: None,
        note: Some(note),
        sub_to: None,
        auto_added: false,
    });
    set.missing.retain(|m| m != &ov.layer);
    notices.push(format!(
        "· 已人工补型：{} 档「{}」{} ×{qty}，合计已按新成本重算",
        ov.tier, ov.layer, target.sku
    ));
}

fn edge_ok(rig: &Rig, parent: &str, child: &str, relations: &[&str]) -> bool {
    rig.edges.iter().any(|e| {
        relations.contains(&e.relation.as_str())
            && ((e.parent == parent && e.child == child)
                || (e.parent == child && e.child == parent))
    })
}

fn apply_part_override(
    set: &mut PlanSet,
    rig: &Rig,
    chassis_by: &BTreeMap<String, &Cand>,
    ov: &PartOverride,
    notices: &mut Vec<String>,
) {
    let Some(row) = set
        .rows
        .iter_mut()
        .find(|r| r.label == ov.layer || r.layer.as_deref() == Some(ov.layer.as_str()))
    else {
        notices.push(format!(
            "· 子件修改未生效：{} 档找不到层「{}」",
            ov.tier, ov.layer
        ));
        return;
    };
    // 只允许改真实装配出来的框式行（普通整机没有子件可改）。
    let is_assembly = row
        .cand
        .assembly
        .as_deref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
        || row.note.as_deref().map(|s| s.contains("机框")).unwrap_or(false);
    if !is_assembly {
        notices.push(format!(
            "· 子件修改被拒：{} 档「{}」不是框式装配行",
            ov.tier, ov.layer
        ));
        return;
    }
    let Some(chassis_cand) = chassis_by
        .get(&ov.chassis)
        .copied()
        .or_else(|| rig.parts.get(&ov.chassis))
    else {
        notices.push(format!("· 子件修改被拒：机箱 {} 不在库内子件池", ov.chassis));
        return;
    };
    if !ov.engine.is_empty() {
        if !rig.parts.contains_key(&ov.engine) {
            notices.push(format!("· 子件修改被拒：引擎 {} 不在库内子件池", ov.engine));
            return;
        }
        if !edge_ok(rig, &ov.chassis, &ov.engine, &["engine_for", "requires"]) {
            notices.push(format!(
                "· 子件修改被拒：{} 不能配引擎 {}（组合边里没有关系）",
                ov.chassis, ov.engine
            ));
            return;
        }
    }
    let mut price = chassis_cand.price;
    let mut cost = chassis_cand.cost;
    let mut desc = vec![format!("机箱 {}", ov.chassis)];
    if !ov.engine.is_empty() {
        let c = &rig.parts[&ov.engine];
        price += c.price;
        cost += c.cost;
        desc.push(format!("引擎 {}", ov.engine));
    }
    if ov.boards.is_empty() {
        notices.push("· 子件修改被拒：框式行至少需要 1 块业务板卡".to_string());
        return;
    }
    for b in &ov.boards {
        let Some(c) = rig.parts.get(&b.sku) else {
            notices.push(format!("· 子件修改被拒：板卡 {} 不在库内子件池", b.sku));
            return;
        };
        if !edge_ok(rig, &ov.chassis, &b.sku, &["fits_chassis"]) {
            notices.push(format!(
                "· 子件修改被拒：{} 不能插进机箱 {}（无 fits_chassis 关系）",
                b.sku, ov.chassis
            ));
            return;
        }
        price += c.price * f64::from(b.qty);
        cost += c.cost * f64::from(b.qty);
        desc.push(format!("板卡 {}×{}", b.sku, b.qty));
    }
    if !ov.psu.is_empty() {
        let Some(c) = rig.parts.get(&ov.psu) else {
            notices.push(format!("· 子件修改被拒：电源 {} 不在库内子件池", ov.psu));
            return;
        };
        if !edge_ok(rig, &ov.chassis, &ov.psu, &["power_for", "requires"]) {
            notices.push(format!(
                "· 子件修改被拒：{} 不能给机箱 {} 供电（无 power_for / requires 关系）",
                ov.psu, ov.chassis
            ));
            return;
        }
        let q = ov.psu_qty.max(1);
        price += c.price * f64::from(q);
        cost += c.cost * f64::from(q);
        desc.push(format!("电源 {}×{}", ov.psu, q));
    }
    row.cand.price = price;
    row.cand.cost = cost;
    row.cand.assembly = Some(format!("组合型整机：{}（人工改子件）", desc.join(" + ")));
    let old_note = row.note.clone().unwrap_or_default();
    let manual = format!("人工改子件：{}，成本按库内子件价重算", desc.join(" + "));
    row.note = Some(if old_note.is_empty() {
        manual
    } else {
        format!("{old_note}；{manual}")
    });
    notices.push(format!(
        "· 已改子件：{} 档「{}」{}，合计已重算",
        ov.tier,
        ov.layer,
        desc.join(" + ")
    ));
}

/// 导出时按人工核对状态调整行：开启核对后，未在 `confirmed_rows` 里的行改为「待确认」+ 偏离说明。
pub fn apply_review_marks(
    refinement: &Refinement,
    tier: &str,
    rows: &mut [ictwb_delivery::Line],
) {
    if !refinement.review_unconfirmed {
        return;
    }
    let confirmed: Vec<&str> = refinement.confirmed_rows.iter().map(String::as_str).collect();
    for line in rows.iter_mut() {
        let layer = line.layer.clone().unwrap_or_default();
        if !confirmed.contains(&key(tier, &layer).as_str()) {
            line.conformity = ictwb_delivery::Conformity::Pending;
            let extra = "人工核对：该行尚未确认，导出标待确认，请复核后再对外";
            line.deviation_note = if line.deviation_note.trim().is_empty() {
                extra.to_string()
            } else {
                format!("{}；{extra}", line.deviation_note)
            };
        }
    }
}

/// 供单测用：把 Grade 字符串转回枚举（与 FFI 导出同口径）。
pub fn grade_of(s: &str) -> Grade {
    match s {
        "E0" => Grade::E0,
        "E1" => Grade::E1,
        "E1-s" | "E1s" => Grade::E1s,
        "E2" => Grade::E2,
        _ => Grade::E3,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use ictwb_delivery::{Conformity, Line};
    use ictwb_schema::Grade;

    #[test]
    fn review_marks_unconfirmed_rows_pending_and_keeps_confirmed() {
        let r = crate::refine::Refinement::parse(
            r#"{"review_unconfirmed":true,"confirmed_rows":["balanced|接入交换机"]}"#,
        )
        .unwrap();
        let mut rows = vec![
            Line::new("A", 1, 100.0, 80.0, Grade::E1),
            Line::new("B", 1, 200.0, 160.0, Grade::E1),
        ];
        rows[0].layer = Some("接入交换机".into());
        rows[1].layer = Some("核心交换机".into());
        apply_review_marks(&r, "balanced", &mut rows);
        assert_eq!(rows[0].conformity, Conformity::Satisfied);
        assert_eq!(rows[1].conformity, Conformity::Pending);
        assert!(rows[1].deviation_note.contains("尚未确认"));
    }

    #[test]
    fn review_flag_off_leaves_rows_untouched() {
        let r = crate::refine::Refinement::parse(r#"{"review_unconfirmed":false}"#).unwrap();
        let mut rows = vec![Line::new("A", 1, 100.0, 80.0, Grade::E1)];
        rows[0].conformity = Conformity::Satisfied;
        apply_review_marks(&r, "balanced", &mut rows);
        assert_eq!(rows[0].conformity, Conformity::Satisfied);
    }
}

#[cfg(test)]
mod refine_parse_tests {
    use crate::refine::Refinement;

    #[test]
    fn parses_new_refinement_fields() {
        let r = Refinement::parse(
            r#"{
              "demand_json":"{\"lines\":[]}",
              "demand_human":"附件摘要",
              "review_unconfirmed":true,
              "confirmed_rows":["balanced|层A"],
              "row_overrides":[{"tier":"balanced","layer":"层A","sku":"X-1"}],
              "part_overrides":[{"tier":"balanced","layer":"层B","chassis":"C-1","engine":"E-1",
                "boards":[{"sku":"B-1","qty":2}],"psu":"P-1","psu_qty":1}]
            }"#,
        )
        .unwrap();
        assert!(r.demand_json.as_deref().unwrap_or("").contains("lines"));
        assert_eq!(r.demand_human.as_deref(), Some("附件摘要"));
        assert!(r.review_unconfirmed);
        assert_eq!(r.confirmed_rows, vec!["balanced|层A"]);
        assert_eq!(r.row_overrides.len(), 1);
        assert_eq!(r.part_overrides[0].boards[0].qty, 2);
    }
}
