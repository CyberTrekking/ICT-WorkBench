//! 交付层护栏：合计口径、偏离六要素、导出保序与「不自洽不许导出」（D-019 / R-07 / M4）。

use ictwb_delivery::*;
use ictwb_schema::Grade;

fn line(sku: &str, qty: u32, price: f64, cost: f64) -> Line {
    Line::new(sku, qty, price, cost, Grade::E1)
}

fn good_dev() -> Deviation {
    Deviation {
        item: "上联速率".into(),
        direction: Direction::Below,
        magnitude: "需求 10G，实配 1G".into(),
        basis: "产品库内无满足的成品".into(),
        impact: "跨楼栋链路带宽受限".into(),
        needs_human: true,
    }
}

#[test]
fn totals_use_price_and_cost_separately() {
    let lines = vec![line("SKU-A", 2, 1000.0, 700.0), line("SKU-B", 1, 500.0, 400.0)];
    let t = totals(&lines);
    assert_eq!(t.price, 2500.0, "单价口径 = 用户参考价");
    assert_eq!(t.cost, 1800.0, "成本价口径 = 工程商 / 普通渠道参考价");
    assert_eq!(t.qty, 3);
}

#[test]
fn empty_plan_has_zero_totals() {
    let t = totals(&[]);
    assert_eq!((t.price, t.cost, t.qty), (0.0, 0.0, 0));
}

#[test]
fn deviation_needs_all_six_elements() {
    assert!(missing_elements(&good_dev()).is_empty(), "六要素齐全即合格");

    let mut d = good_dev();
    d.basis = "  ".into();
    let miss = missing_elements(&d);
    assert_eq!(miss, vec!["依据"], "空白不算填写");
}

#[test]
fn incomplete_deviation_blocks_export() {
    let mut d = good_dev();
    d.impact = String::new();
    let err = export_rows(&[line("SKU-A", 1, 100.0, 80.0)], &[d], true).unwrap_err();
    match err {
        ExportError::IncompleteDeviation { item, missing } => {
            assert_eq!(item, "上联速率");
            assert_eq!(missing, vec!["影响"]);
        }
        other => panic!("应是偏离不完整，实得 {other:?}"),
    }
}

#[test]
fn cannot_export_when_not_self_consistent() {
    // R-07：自洽没过就不许导出，UI 也不能绕
    let err = export_rows(&[line("SKU-A", 1, 100.0, 80.0)], &[], false).unwrap_err();
    assert_eq!(err, ExportError::NotSelfConsistent);
}

#[test]
fn empty_plan_is_an_error_not_an_empty_sheet() {
    assert_eq!(export_rows(&[], &[], true).unwrap_err(), ExportError::Empty);
}

#[test]
fn export_preserves_order_and_carries_provenance() {
    let mut a = line("SKU-Z", 2, 1000.0, 700.0);
    a.layer = Some("接入".into());
    a.source = Some("https://example.invalid/p".into());
    let b = line("SKU-A", 1, 10.0, 8.0);
    let rows = export_rows(&[a, b], &[good_dev()], true).unwrap();

    assert_eq!(rows[0].len(), 9, "九列一个不少");
    assert_eq!(rows[1][1], "SKU-Z", "不得重排：先给的先出");
    assert_eq!(rows[2][1], "SKU-A");
    assert_eq!(rows[1][7], "https://example.invalid/p", "来源必须带上");
    assert_eq!(rows[1][8], "E1", "置信度必须带上");
    assert_eq!(rows[2][7], "未标注", "没来源也不能空着");
}

#[test]
fn money_has_two_decimals() {
    let rows = export_rows(&[line("SKU-A", 3, 0.1, 0.03)], &[], true).unwrap();
    assert_eq!(rows[1][5], "0.30", "浮点尾巴不能漏到报价单上");
}

#[test]
fn deviation_direction_is_readable() {
    assert_eq!(Direction::Above.as_str(), "高于需求");
    assert_eq!(Direction::Below.as_str(), "低于需求");
}

#[test]
fn unknown_cost_is_not_written_as_zero() {
    // round 187 P1：成本缺失原来打成 0.00，等于把「未知」当「免费」。
    let rows = export_rows(&[line("SKU-A", 2, 100.0, 0.0)], &[], true).unwrap();
    let row = &rows[1];
    assert_eq!(row[4], "未知（报价单无成本价）", "单台成本列不能是 0.00");
    assert_eq!(row[6], "未知（报价单无成本价）", "小计成本列不能是 0.00");
    assert_eq!(row[3], "100.00", "单价照旧");
}

#[test]
fn external_view_has_no_cost_columns_or_values() {
    // D-318 / R-32：对外件严禁出现成本；不能靠调用方「记得别打印」。
    let mut a = line("SKU-Z", 2, 1000.0, 700.0);
    a.layer = Some("接入".into());
    a.source = Some("报价单".into());
    let b = line("SKU-A", 1, 10.0, 8.0);
    let rows = export_rows_for(&[a, b], &[good_dev()], true, ExportView::External).unwrap();

    assert_eq!(
        rows[0],
        vec!["层", "型号", "数量", "单价", "金额", "满足情况", "偏离说明", "缺口处置"]
    );
    assert_eq!(rows[1], vec!["接入", "SKU-Z", "2", "1000.00", "2000.00", "满足", "", ""]);
    assert_eq!(rows[2], vec!["", "SKU-A", "1", "10.00", "10.00", "满足", "", ""]);
    let flat = rows.iter().flatten().cloned().collect::<Vec<_>>().join("\n");
    for bad in ["成本", "来源", "置信度", "报价单", "E1", "https://"] {
        assert!(!flat.contains(bad), "对外表不能出现 {bad}：{flat}");
    }
    for row in &rows {
        for cell in row {
            assert_ne!(cell, "700.00", "单台成本不能出现在对外表");
            assert_ne!(cell, "1400.00", "小计成本不能出现在对外表");
            assert_ne!(cell, "8.00", "单台成本不能出现在对外表");
        }
    }
}

#[test]
fn workbook_view_includes_cost_price_and_keeps_other_columns() {
    // D-830：导出 Excel 在 D-828 八列基础上加「成本价」，仍不带来源/置信度/已删列。
    let mut a = line("SKU-Z", 2, 1000.0, 700.0);
    a.layer = Some("接入".into());
    a.source = Some("报价单".into());
    let b = line("SKU-A", 1, 10.0, 0.0);
    let rows = export_rows_for(&[a, b], &[good_dev()], true, ExportView::Workbook).unwrap();
    assert_eq!(rows[0], WORKBOOK_HEADER.to_vec());
    assert_eq!(rows[1], vec!["接入", "SKU-Z", "2", "1000.00", "700.00", "2000.00", "满足", "", ""]);
    assert_eq!(&rows[2][4], "未知（报价单无成本价）", "成本缺失如实写未知，不写 0");
    assert_eq!(rows[2][5], "10.00", "金额列不动");
    let flat = rows.iter().flatten().cloned().collect::<Vec<_>>().join("\n");
    for bad in ["来源", "置信度", "E1", "https://"] {
        assert!(!flat.contains(bad), "导出 Excel 不能出现 {bad}：{flat}");
    }
    let mut bad = rows.clone();
    bad[1][7] = "可降：放宽两率可省 3000".into();
    assert!(validate_workbook_rows(&bad).is_err(), "导出 Excel 仍拦可降可省");
}

#[test]
fn external_view_still_blocks_unknown_cost_marker_and_bad_plans() {
    let rows = export_rows_for(&[line("SKU-A", 2, 100.0, 0.0)], &[], true, ExportView::External).unwrap();
    for row in &rows {
        for cell in row {
            assert!(!cell.contains("成本"), "成本缺失占位也不能进对外表：{cell}");
            assert!(!cell.contains("未知"), "未知成本占位只属于内部核价表：{cell}");
        }
    }
    assert_eq!(
        export_rows_for(&[line("SKU-A", 1, 1.0, 1.0)], &[], false, ExportView::External).unwrap_err(),
        ExportError::NotSelfConsistent,
        "对外视图不得绕过自洽守卫"
    );
    assert_eq!(export_rows_for(&[], &[], true, ExportView::External).unwrap_err(), ExportError::Empty);
    let mut d = good_dev();
    d.basis = " ".into();
    match export_rows_for(&[line("SKU-A", 1, 1.0, 1.0)], &[d], true, ExportView::External).unwrap_err() {
        ExportError::IncompleteDeviation { missing, .. } => assert_eq!(missing, vec!["依据"]),
        other => panic!("对外视图也必须拦不完整偏离，实得 {other:?}"),
    }
}

#[test]
fn internal_view_unchanged_and_views_share_order_and_provenance() {
    let mut a = line("SKU-Z", 2, 1000.0, 700.0);
    a.layer = Some("接入".into());
    a.source = Some("https://example.invalid/p".into());
    let b = line("SKU-A", 1, 10.0, 8.0);
    let internal = export_rows(&[a.clone(), b.clone()], &[good_dev()], true).unwrap();
    let via_view = export_rows_for(&[a.clone(), b.clone()], &[good_dev()], true, ExportView::Internal).unwrap();
    let external = export_rows_for(&[a, b], &[good_dev()], true, ExportView::External).unwrap();
    assert_eq!(internal, via_view, "原入口行为不变，等价内部视图");
    assert_eq!(internal[0].len(), 9);
    assert_eq!(external[0].len(), 8);
    assert_eq!(internal[1][1], external[1][1], "两个视图都保序");
    assert_eq!(internal[2][1], external[2][1]);
    assert_eq!(internal[1][3], external[1][3], "对外单价=用户参考价，口径不变");
    assert_eq!(internal[1][5], external[1][4], "对外金额=小计单价");
    assert!(!external.iter().flatten().any(|c| c == "https://example.invalid/p" || c == "E1" || c == "报价单"), "对外不带来源/置信度");
}

#[test]
fn stale_exports_are_cleared_and_atomic_write_leaves_no_tmp() {
    use std::fs;
    let dir = std::env::temp_dir().join(format!(
        "ictwb-delivery-stale-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    let prefix = dir.join("out");
    let prefix_s = prefix.to_str().unwrap().to_string();
    let keys = ["economy", "balanced"];
    let (internal, external) = export_paths(&prefix_s, "economy");
    let (_, balanced_ext) = export_paths(&prefix_s, "balanced");
    // 上一次残留：内部、对外、临时文件；另有同前缀但非本模块的文件必须保留
    fs::write(&internal, "旧内部").unwrap();
    fs::write(&external, "旧对外").unwrap();
    fs::write(format!("{external}.tmp"), "旧临时").unwrap();
    fs::write(&balanced_ext, "旧均衡对外").unwrap();
    let unrelated = dir.join("out-keep.txt");
    fs::write(&unrelated, "别删").unwrap();

    let removed = clear_stale_exports(&prefix_s, &keys).unwrap();
    assert_eq!(removed, 4, "应删掉 3 个经济档残留 + 1 个均衡档对外残留");
    assert!(!std::path::Path::new(&internal).exists());
    assert!(!std::path::Path::new(&external).exists());
    assert!(!std::path::Path::new(&balanced_ext).exists());
    assert!(!std::path::Path::new(&format!("{external}.tmp")).exists());
    assert_eq!(fs::read_to_string(&unrelated).unwrap(), "别删", "不碰同前缀无关文件");

    // 原子写：写入新内容；旧内容被替换；不留 .tmp
    fs::write(&external, "更旧的结果").unwrap();
    write_export_file(&external, "本次结果").unwrap();
    assert_eq!(fs::read_to_string(&external).unwrap(), "本次结果");
    assert!(!std::path::Path::new(&format!("{external}.tmp")).exists());

    // 写失败：返回 Err，且不留 .tmp / 不产生文件
    let bad = dir.join("no-such-dir").join("x.csv");
    assert!(write_export_file(bad.to_str().unwrap(), "x").is_err());
    assert!(!std::path::Path::new(&format!("{}.tmp", bad.to_str().unwrap())).exists());

    // 清理失败（同名路径是目录，删不掉）：必须报 Err，不许静默放过旧结果
    fs::remove_file(&external).unwrap();
    fs::create_dir_all(&external).unwrap();
    assert!(clear_stale_exports(&prefix_s, &keys).is_err(), "删不掉旧结果必须报错让调用方停手");

    fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[test]
fn rollback_export_files_reports_delete_failure_in_readonly_dir() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    // D-773 / r86：只读目录里回滚删文件失败必须返回提示，不许静默吞掉；文件仍在能被看见。
    let dir = std::env::temp_dir().join(format!(
        "ictwb-delivery-rollback-ro-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    let kept = dir.join("out-economy.csv");
    fs::write(&kept, "内部核价").unwrap();
    let kept_s = kept.to_str().unwrap().to_string();
    let missing_s = dir.join("not-there.csv").to_str().unwrap().to_string();

    let old = fs::metadata(&dir).unwrap().permissions();
    let mut ro = old.clone();
    ro.set_mode(0o555);
    fs::set_permissions(&dir, ro).unwrap();
    let warnings = rollback_export_files(&[&kept_s, &missing_s]);
    let still_there = Path::new(&kept_s).exists();
    fs::set_permissions(&dir, old).unwrap();

    assert_eq!(warnings.len(), 1, "只读目录删除失败应返回 1 条提示（不存在不算失败）：{warnings:?}");
    assert!(warnings[0].contains("撤回导出文件") && warnings[0].contains("失败"), "{warnings:?}");
    assert!(still_there, "删不掉的文件仍在，不能被误报为已清除");

    // 目录恢复可写后再回滚：成功删除且无提示；不存在的文件也不提示
    let ok_warnings = rollback_export_files(&[&kept_s, &missing_s]);
    assert!(ok_warnings.is_empty(), "{ok_warnings:?}");
    assert!(!Path::new(&kept_s).exists());

    fs::remove_dir_all(&dir).unwrap();
}


#[test]
fn customer_columns_and_estimate_totals_follow_d770() {
    let mut exact = line("SKU-A", 2, 1000.0, 700.0);
    exact.layer = Some("接入".into());
    let mut est = line("SKU-B", 1, 300.0, 200.0);
    est.layer = Some("按图纸".into());
    est.price_nature = PriceNature::Estimate;
    est.conformity = Conformity::Pending;
    let t = totals(&[exact.clone(), est.clone()]);
    assert_eq!((t.price_exact, t.price_estimate), (2000.0, 300.0), "合计拆准价+概算");
    assert_eq!(t.price, 2300.0, "总价口径不变");
    assert_eq!((t.cost_exact, t.cost_estimate), (1400.0, 200.0));

    exact.conformity = Conformity::Deviated;
    exact.deviation_note = deviation_note(&good_dev());
    exact.out_of_scope = String::new();
    exact.gap_disposition = Some(GapDisposition::Pending);
    exact.who_to_ask = "客户确认".into();
    let rows = export_rows_for(&[exact, est], &[good_dev()], true, ExportView::External).unwrap();
    assert_eq!(rows[1][5], "偏离", "满足情况只用三词之一");
    assert!(rows[1][6].contains("上联速率：低于需求"), "偏离细节另列");
    assert_eq!(rows[1][7], "待确认");
    assert_eq!(rows[2][5], "待确认");
}

#[test]
fn external_whitelist_rejects_forbidden_fields_and_bad_enums() {
    for bad in ["成本 700", "https://example.invalid/x", "来源：报价单", "置信度 E1", "客户标识 C-1", "OCR 原文", "file_id 123", "内部说明：别发", "可降合计 3000", "可省 3000"] {
        let mut l = line("SKU-A", 1, 10.0, 8.0);
        l.deviation_note = bad.to_string();
        match export_rows_for(&[l.clone()], &[], true, ExportView::External).unwrap_err() {
            ExportError::ForbiddenExternalField { detail } => assert!(detail.contains("禁用"), "{detail}"),
            other => panic!("应是白名单拦截，实得 {other:?}"),
        }
        assert!(export_rows(&[l], &[], true).is_ok(), "内部核价不受影响");
    }
    // 枚举只认三状态词 / 六类缺口处置
    let l = line("SKU-A", 1, 10.0, 8.0);
    let mut rows = export_rows_for(&[l], &[], true, ExportView::External).unwrap();
    rows[1][5] = "不满足".into();
    assert!(validate_external_rows(&rows).is_err(), "满足情况只能三词");
    let mut rows = export_rows_for(&[line("SKU-A", 1, 10.0, 8.0)], &[], true, ExportView::External).unwrap();
    rows[1][7] = "随便写".into();
    assert!(validate_external_rows(&rows).is_err(), "缺口处置只能六类");
}

#[test]
fn out_of_scope_rows_are_separate_column_and_valid() {
    let l = line("SKU-A", 1, 10.0, 8.0);
    let mut rows = export_rows_for(&[l], &[], true, ExportView::External).unwrap();
    rows.extend(out_of_scope_extra_rows(&["监控摄像机 × 8".into(), "   ".into()]));
    assert_eq!(rows.len(), 3, "空项不追加");
    assert_eq!(rows[2][1], "", "库外行没有型号");
    assert_eq!(rows[2][6], "监控摄像机 × 8", "库外项目名称写进偏离说明");
    assert_eq!(rows[2][7], "库外自购");
    assert!(validate_external_rows(&rows).is_ok());
    // 库外行项目名称为空必须拒（与 Python 白名单机检对齐）
    let mut bad_oos = rows.clone();
    bad_oos[2][6] = String::new();
    let err = validate_external_rows(&bad_oos).unwrap_err();
    assert!(err.contains("库外行") && err.contains("偏离说明"), "{err}");
    // 普通行缺口处置只能是六类
    let mut bad_gap = export_rows_for(&[line("SKU-A", 1, 10.0, 8.0)], &[], true, ExportView::External).unwrap();
    bad_gap[1][7] = "待确认".into();
    assert!(validate_external_rows(&bad_gap).is_ok(), "六类缺口处置应通过");
    bad_gap[1][7] = "随便写".into();
    assert!(validate_external_rows(&bad_gap).is_err(), "缺口处置超纲应拒");
    // 列顺序/表头被改就拒
    rows[0][5] = "状态".into();
    assert!(validate_external_rows(&rows).is_err());
}

#[test]
fn chassis_components_are_included_in_export_model_column() {
    let mut chassis = line("CHASSIS-6002", 1, 13880.0, 9000.0);
    chassis.layer = Some("框式交换机".into());
    chassis.components = vec!["ENG-A×1".into(), "BOARD-24G×2".into(), "PSU-300W×1".into()];
    let ext = export_rows_for(&[chassis.clone()], &[], true, ExportView::External).unwrap();
    assert_eq!(
        ext[1][1],
        "CHASSIS-6002（单台含子件：ENG-A×1、BOARD-24G×2、PSU-300W×1）",
        "对外 Excel/CSV 的型号列要带出框式子件型号"
    );
    assert!(validate_external_rows(&ext).is_ok(), "带子件型号的对外行仍须过白名单");
    let internal = export_rows(&[chassis], &[], true).unwrap();
    assert_eq!(internal[1][1], ext[1][1], "内部核价表型号列同样带子件型号");
}

#[test]
fn sha256_fingerprint_and_append_only_audit() {
    assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    let a = line("SKU-A", 1, 10.0, 8.0);
    let fp1 = plan_fingerprint(&[a.clone()], &[]);
    let fp2 = plan_fingerprint(&[a.clone(), line("SKU-B", 1, 1.0, 1.0)], &[]);
    assert_eq!(fp1.len(), 64);
    assert_ne!(fp1, fp2, "内容变指纹变");
    assert_eq!(fp1, plan_fingerprint(&[a], &[]), "同内容同指纹");
    assert!(utc_now_iso8601().ends_with('Z') && utc_now_iso8601().len() == 20);

    let path = std::env::temp_dir().join(format!("ictwb-audit-test-{}-{}.jsonl", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    let ps = path.to_str().unwrap();
    let r1 = ExportAuditRecord { tier: "economy".into(), view: ExportView::External, fingerprint_kind: FINGERPRINT_KIND_PLAN.into(), fingerprint: fp1.clone(), success: true, reason: "写出成功".into() };
    let r2 = ExportAuditRecord { tier: "economy".into(), view: ExportView::Internal, fingerprint_kind: FINGERPRINT_KIND_PLAN.into(), fingerprint: fp1.clone(), success: false, reason: "阻断：自洽校验未过".into() };
    append_export_audit(ps, &r1).unwrap();
    let first = std::fs::read_to_string(&path).unwrap();
    append_export_audit(ps, &r2).unwrap();
    let both = std::fs::read_to_string(&path).unwrap();
    assert!(both.starts_with(&first), "append-only：旧记录一字不动");
    let lines: Vec<&str> = both.lines().collect();
    assert_eq!(lines.len(), 2);
    for line in &lines {
        for key in ["\"time\"", "\"tier\"", "\"view\"", "\"fingerprint_kind\"", "\"fingerprint\"", "\"success\"", "\"reason\""] {
            assert!(line.contains(key), "审计字段缺失 {key}：{line}");
        }
    }
    assert!(lines[0].contains("\"success\":true") && lines[0].contains("对外报价"));
    assert!(lines[0].contains(FINGERPRINT_KIND_PLAN), "Rust 审计必须标明方案字段指纹口径");
    assert!(lines[1].contains("\"success\":false") && lines[1].contains("阻断"));
    std::fs::remove_file(&path).unwrap();
}
