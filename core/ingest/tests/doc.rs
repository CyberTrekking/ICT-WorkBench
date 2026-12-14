//! 无头参数表反推（M3-3a，plans/022，D-629）。
//!
//! 用户 2026-12-14 当场纠正的口径：**无头参数表必须能解析**（A 档自动归槽 / B 档转人工），
//! 只有「整表没有任何归槽依据」才是 C 档拒答并返回 `E_NO_HEAD_TABLE`。
//! 这些用例钉住三件事：① 三列无头表能归槽；② 认不出参数名时是转人工、不是拒答；
//! ③ 不许按列位置猜列义。

use ictwb_ingest::doc::{infer_headerless, maybe_bool, Grade, NO_HEAD_TABLE};

fn rows(v: &[&[&str]]) -> Vec<Vec<String>> {
    v.iter().map(|r| r.iter().map(|s| s.to_string()).collect()).collect()
}

#[test]
fn headerless_three_column_table_is_parsed() {
    // 没有表头：型号 | 参数 | 值 —— 这是客户最常丢过来的一种参数表。
    let t = rows(&[
        &["S5735-L24T4S", "电口", "24"],
        &["S5735-L24T4S", "光口", "4"],
        &["S5735-L24T4S", "带机量", "200台"],
        &["S5735-L24T4S", "交换容量", "68.2Tbps"],
    ]);
    let out = infer_headerless(&t);
    assert_eq!(out.len(), 4, "四行都要有结论：{out:?}");
    let cu = out.iter().find(|x| x.slot == Some("copper_ports")).expect("电口要归槽");
    assert_eq!(cu.grade, Grade::Auto);
    assert_eq!(cu.value, "24");
    assert_eq!(cu.model_hint.as_deref(), Some("S5735-L24T4S"), "型号线索要带出去");
    let fi = out.iter().find(|x| x.slot == Some("fiber_ports")).expect("光口要归槽");
    assert_eq!(fi.value, "4");
    let cap = out.iter().find(|x| x.slot == Some("switch_capacity_gbps")).expect("交换容量要归槽");
    assert_eq!(cap.value, "68200", "68.2Tbps 要换成 68200 Gbps");
    assert!(
        out.iter().all(|x| x.grade != Grade::Refuse),
        "能解析的表不许整体拒答：{out:?}"
    );
}

#[test]
fn two_column_param_value_table_is_parsed() {
    let t = rows(&[&["PoE端口数", "8"], &["PoE供电功率", "120W"], &["包转发率", "51200Mpps"]]);
    let out = infer_headerless(&t);
    assert_eq!(out.len(), 3, "{out:?}");
    assert_eq!(out[0].slot, Some("poe_in_ports"));
    assert_eq!(out[0].value, "8");
    assert_eq!(out[1].slot, Some("poe_budget_w"));
    assert_eq!(out[1].value, "120");
    assert_eq!(out[2].slot, Some("forwarding_mpps"));
    assert_eq!(out[2].value, "51200");
}

#[test]
fn unknown_param_name_goes_to_manual_not_refuse() {
    // B 档：有数值但参数名认不出 —— 转人工，不阻断、不猜。
    let t = rows(&[&["管理方式", "Web"], &["安装方式", "机架式 1U"], &["工作温度", "-10~50℃"]]);
    let out = infer_headerless(&t);
    assert!(!out.is_empty());
    assert!(
        out.iter().all(|x| x.grade == Grade::Manual),
        "认不出参数名只能是 B 档：{out:?}"
    );
    assert!(
        out.iter().all(|x| x.slot.is_none()),
        "B 档不许硬塞一个槽位：{out:?}"
    );
    assert!(
        out.iter().all(|x| x.grade != Grade::Refuse),
        "有数字的表不是「完全无依据」，不许返 E_NO_HEAD_TABLE：{out:?}"
    );
}

#[test]
fn no_structure_at_all_is_refused_with_code() {
    // C 档：整表没有「参数名 + 值」结构。
    let t = rows(&[&["某某项目网络改造说明"], &["本页为示意图，详见附件"]], );
    let out = infer_headerless(&t);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].grade, Grade::Refuse);
    assert!(
        out[0].why.contains(NO_HEAD_TABLE),
        "拒答要带错误码：{out:?}"
    );
    assert_eq!(out[0].slot, None);
}

#[test]
fn ambiguous_alias_is_manual_not_guessed() {
    // 「千兆电口」同时命中 copper_gige_ports 与 copper_ports（后者是子串），不许猜。
    let t = rows(&[&["千兆电口", "24"]]);
    let out = infer_headerless(&t);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].grade, Grade::Manual, "多候选必须转人工：{out:?}");
    assert!(out[0].why.contains("多个槽位"), "{out:?}");
}

#[test]
fn bool_words_are_conservative() {
    assert_eq!(maybe_bool("是否PoE", "支持"), Some(true));
    assert_eq!(maybe_bool("是否PoE", "不支持"), Some(false));
    assert_eq!(maybe_bool("是否PoE", "视型号"), None, "说不清的写法不许猜");
    assert_eq!(maybe_bool("端口数", "8"), None, "非布尔参数名不折布尔");
}
