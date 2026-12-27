//! 清单写明光模块要按数量成行；配不出的缺口层允许人工选型补行、也允许导出。
//! 依赖仓库 `.local/ictwb.db`：没有库的开发/CI 环境跳过，不伪造数据。

use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn has_db(root: &Path) -> bool {
    if root.join(".local/ictwb.db").exists() {
        return true;
    }
    eprintln!("跳过：仓库没有 .local/ictwb.db");
    false
}

fn demo_demand() -> String {
    serde_json::json!({
        "title": "清单测试",
        "lines": [{
            "label": "核心交换机",
            "class": "switch",
            "qty": 2,
            "hard": [
                {"slot": "copper_ports", "at_least": 24},
                {"slot": "fiber_10g_ports", "at_least": 8}
            ],
            "expect": []
        }],
        "context": {"module_gigabit_sm_qty": "218", "module_10g_sm_qty": "22"}
    })
    .to_string()
}

#[test]
fn listed_optical_modules_become_rows_in_all_tiers() {
    let root = repo_root();
    if !has_db(&root) {
        return;
    }
    let refi = serde_json::json!({"demand_json": demo_demand()}).to_string();
    let out = ictwb_ingest::plan_preview::plan_preview_with_refinement("", &[], &[], &refi, Some(&root))
        .expect("方案预览应可运行");
    assert_eq!(out.tiers.len(), 3, "三档都要出");
    for t in &out.tiers {
        let giga = t.rows.iter().find(|r| r.layer == "千兆光模块（清单指定）").unwrap_or_else(|| panic!("{} 档缺千兆光模块行", t.tier));
        let ten = t.rows.iter().find(|r| r.layer == "万兆光模块（清单指定）").unwrap_or_else(|| panic!("{} 档缺万兆光模块行", t.tier));
        assert_eq!(giga.sku, "SFP-SM1310");
        assert_eq!(giga.qty, 218);
        assert_eq!(ten.sku, "SFP+SM1310");
        assert_eq!(ten.qty, 22);
        assert!(t.rows.iter().any(|r| r.layer.contains("核心交换机")), "整机层仍要在：{:?}", t.rows.iter().map(|r| &r.layer).collect::<Vec<_>>());
    }
}

#[test]
fn gap_layer_accepts_manual_pick_and_keeps_unmet_items_visible() {
    let root = repo_root();
    if !has_db(&root) {
        return;
    }
    let demand = serde_json::json!({
        "title": "缺口测试",
        "lines": [{
            "label": "超大核心交换机",
            "class": "switch",
            "qty": 2,
            "hard": [{"slot": "copper_ports", "at_least": 1000}],
            "expect": []
        }]
    })
    .to_string();
    let refi = serde_json::json!({"demand_json": demand}).to_string();
    let before = ictwb_ingest::plan_preview::plan_preview_with_refinement("", &[], &[], &refi, Some(&root)).expect("预览可运行");
    let b = before.tiers.iter().find(|t| t.tier == "balanced").unwrap();
    assert!(!b.deliverable && b.missing.contains(&"超大核心交换机".to_string()), "先要存在缺口：{b:?}");
    assert_eq!(b.missing_lines.len(), 1);
    assert_eq!(b.missing_lines[0].qty, 2);

    let refi2 = serde_json::json!({
        "demand_json": demand,
        "row_overrides": [{"tier": "balanced", "layer": "超大核心交换机", "sku": "MODEL-0524"}]
    })
    .to_string();
    let after = ictwb_ingest::plan_preview::plan_preview_with_refinement("", &[], &[], &refi2, Some(&root)).expect("补型后可运行");
    let a = after.tiers.iter().find(|t| t.tier == "balanced").unwrap();
    assert!(a.missing.is_empty(), "补型后缺口应消掉：{:?}", a.missing);
    let row = a.rows.iter().find(|r| r.layer == "超大核心交换机").expect("补型行应进方案");
    assert_eq!(row.sku, "MODEL-0524");
    assert_eq!(row.qty, 2);
    assert!(row.note.contains("人工指定型号") && row.note.contains("未满足"), "未满足项要写在行里：{}", row.note);
}

#[test]
fn manual_pick_on_existing_row_replaces_auto_chassis_and_exports_as_deviated() {
    let root = repo_root();
    if !has_db(&root) {
        return;
    }
    let refi = serde_json::json!({
        "demand_json": demo_demand(),
        "row_overrides": [{"tier": "balanced", "layer": "核心交换机", "sku": "MODEL-0524"}]
    })
    .to_string();
    let out = ictwb_ingest::plan_preview::plan_preview_with_refinement("", &[], &[], &refi, Some(&root)).expect("预览可运行");
    let t = out.tiers.iter().find(|t| t.tier == "balanced").unwrap();
    let row = t.rows.iter().find(|r| r.layer.contains("核心交换机")).expect("核心层要在");
    assert_eq!(row.sku, "MODEL-0524");
    assert!(row.note.contains("未满足") || row.note.contains("待核对"), "人工选型要写明未满足项：{}", row.note);
}

#[test]
fn manual_chassis_pick_is_marked_as_assembly_and_subparts_override_recalculates_cost() {
    let root = repo_root();
    if !has_db(&root) {
        return;
    }
    let demand = serde_json::json!({
        "title": "机框人工测试",
        "lines": [{
            "label": "核心交换机",
            "class": "switch",
            "qty": 2,
            "hard": [
                {"slot": "copper_ports", "at_least": 24},
                {"slot": "fiber_10g_ports", "at_least": 8}
            ],
            "expect": []
        }]
    })
    .to_string();
    // 人工选成机框本身：结果页要能识别为框式行（带装配说明），才显示「改子件」按钮。
    let refi = serde_json::json!({
        "demand_json": demand,
        "row_overrides": [{"tier": "balanced", "layer": "核心交换机", "sku": "MODEL-0533"}]
    })
    .to_string();
    let out = ictwb_ingest::plan_preview::plan_preview_with_refinement("", &[], &[], &refi, Some(&root)).expect("预览可运行");
    let t = out.tiers.iter().find(|x| x.tier == "balanced").unwrap();
    let row = t.rows.iter().find(|r| r.layer.contains("核心交换机")).unwrap();
    assert_eq!(row.sku, "MODEL-0533");
    assert!(row.assembly.starts_with("组合型整机："), "人工选机框要有装配说明：{:?}", row.assembly);
    assert!(row.assembly.contains("MODEL-0533"), "{:?}", row.assembly);

    // 保存子件：机箱 + 2 块板卡 + 1 个电源，成本要按库内子件价重算。
    let refi2 = serde_json::json!({
        "demand_json": demand,
        "row_overrides": [{"tier": "balanced", "layer": "核心交换机", "sku": "MODEL-0533"}],
        "part_overrides": [{
            "tier": "balanced", "layer": "核心交换机", "chassis": "MODEL-0533", "engine": "",
            "boards": [{"sku": "MODEL-0119", "qty": 2}], "psu": "MODEL-0566", "psu_qty": 1
        }]
    })
    .to_string();
    let out2 = ictwb_ingest::plan_preview::plan_preview_with_refinement("", &[], &[], &refi2, Some(&root)).expect("带子件预览可运行");
    let t2 = out2.tiers.iter().find(|x| x.tier == "balanced").unwrap();
    let row2 = t2.rows.iter().find(|r| r.layer.contains("核心交换机")).unwrap();
    assert!(row2.assembly.contains("MODEL-0119×2"), "装配说明要写进板卡：{:?}", row2.assembly);
    assert!((row2.unit_cost - 6705.0).abs() < 0.01, "成本应为机箱1895+板卡2×2080+电源650=6705，实得 {}", row2.unit_cost);
    assert!(!out2.notices.iter().any(|n| n.contains("子件修改被拒")), "子件不应被拒：{:?}", out2.notices);
}
