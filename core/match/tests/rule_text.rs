//! 规则解析护栏：「读懂 → 验证 → 查冲突」三步各自可证伪（D-417 / M2）。

use ictwb_match::prefer::{decode_attr, encode_attr, AttrCond, Preference};
use ictwb_match::rule_text::{conflict, parse, Known, ParseError};

fn known<'a>(slots: &'a [String], models: &'a [String]) -> Known<'a> {
    Known { slots, models }
}

fn setup() -> (Vec<String>, Vec<String>) {
    (
        vec!["scene".into(), "scene_area_band".into(), "copper_ports".into()],
        vec!["MODEL-A-100".into(), "MODEL-B-200".into()],
    )
}

#[test]
fn parses_scene_rule() {
    let (s, m) = setup();
    let p = parse("别墅场景使用 MODEL-B-200", &known(&s, &m)).unwrap();
    assert_eq!(p.prefer, "MODEL-B-200");
    assert_eq!(p.when, vec![("scene".to_string(), vec!["residential".to_string()])]);
}

#[test]
fn parses_another_word_order() {
    let (s, m) = setup();
    // 「在 X 场景下，优先用 Y」是同一句的倒装，必须也认
    let p = parse("在办公场景下，优先用 MODEL-A-100", &known(&s, &m)).unwrap();
    assert_eq!(p.prefer, "MODEL-A-100");
    assert_eq!(p.when[0].1, vec!["office".to_string()]);
}

#[test]
fn unknown_scene_word_is_rejected_with_the_word() {
    let (s, m) = setup();
    let err = parse("在机房场景使用 MODEL-A-100", &known(&s, &m)).unwrap_err();
    match err {
        ParseError::UnknownSceneValue { word } => assert_eq!(word, "机房"),
        other => panic!("应报未知场景值，实得 {other:?}"),
    }
}

#[test]
fn model_not_in_catalog_is_rejected() {
    // 停产 / 写错的型号不能悄悄变成规则
    let (s, m) = setup();
    let err = parse("别墅场景使用 MODEL-X-999", &known(&s, &m)).unwrap_err();
    assert_eq!(err, ParseError::UnknownModel { model: "MODEL-X-999".into() });
}

#[test]
fn two_models_in_one_sentence_is_ambiguous() {
    let (s, m) = setup();
    let err = parse("别墅场景用 MODEL-A-100 或 MODEL-B-200", &known(&s, &m)).unwrap_err();
    assert!(matches!(err, ParseError::AmbiguousModel { .. }));
}

#[test]
fn nonsense_is_refused_not_guessed() {
    let (s, m) = setup();
    let err = parse("客户比较喜欢好看一点的", &known(&s, &m)).unwrap_err();
    assert!(matches!(err, ParseError::NoPattern | ParseError::UnknownModel { .. }));
    assert!(err.message().contains("没读懂") || err.message().contains("不在产品库"));
}

#[test]
fn unregistered_condition_slot_is_refused() {
    // 只给了 scene 在册，设备带机量这种没登记的条件不许悄悄收下
    let slots = vec!["scene".to_string()];
    let models = vec!["MODEL-A-100".to_string()];
    let err = parse("酒店场景使用 MODEL-A-100", &known(&slots, &models));
    // 酒店是合法场景、scene 在册 → 应当通过；换成没有 scene 在册的表则必须拒绝
    assert!(err.is_ok());
    let empty: Vec<String> = vec![];
    let err2 = parse("酒店场景使用 MODEL-A-100", &known(&empty, &models)).unwrap_err();
    assert_eq!(err2, ParseError::UnknownSlot { slot: "scene".into() });
}

#[test]
fn same_condition_same_model_is_not_a_conflict() {
    let (s, m) = setup();
    let a = parse("别墅场景使用 MODEL-B-200", &known(&s, &m)).unwrap();
    let mut b = parse("别墅场景优先用 MODEL-B-200", &known(&s, &m)).unwrap();
    b.rule_id = "R-002".into();
    assert!(conflict(&a, &[b]).is_none(), "结论一致不算冲突");
}

#[test]
fn same_condition_different_model_conflicts() {
    let (s, m) = setup();
    let mut a = parse("别墅场景使用 MODEL-B-200", &known(&s, &m)).unwrap();
    a.rule_id = "R-001".into();
    let mut b = parse("别墅场景优先用 MODEL-A-100", &known(&s, &m)).unwrap();
    b.rule_id = "R-002".into();
    let c = conflict(&b, &[a]).expect("同条件不同偏好必须报冲突");
    assert_eq!(c, ("R-001".to_string(), "MODEL-B-200".to_string()));
}

#[test]
fn different_conditions_do_not_conflict() {
    let (s, m) = setup();
    let mut a = parse("别墅场景使用 MODEL-B-200", &known(&s, &m)).unwrap();
    a.rule_id = "R-001".into();
    let b = parse("办公场景使用 MODEL-A-100", &known(&s, &m)).unwrap();
    assert!(conflict(&b, &[a]).is_none(), "各管一段场景，不冲突");
}

#[test]
fn empty_rule_is_rejected() {
    let (s, m) = setup();
    assert_eq!(parse("   ", &known(&s, &m)).unwrap_err(), ParseError::Empty);
}

#[test]
fn parsed_rule_can_chain_into_preference_logic() {
    let (s, m) = setup();
    let p = parse("别墅场景使用 MODEL-B-200", &known(&s, &m)).unwrap();
    let ctx = [("scene".to_string(), "residential".to_string())].into_iter().collect();
    assert!(p.hits(&ctx), "解析出的条件要能被 prefer 层的 hits 直接消费");
    let other = [("scene".to_string(), "office".to_string())].into_iter().collect();
    assert!(!p.hits(&other));
    let _ = Preference::new("x", "y");
}


#[test]
fn parses_parameter_preference_with_or_and_new_scene() {
    let slots = vec![
        "scene".into(),
        "copper_2_5g_ports".into(),
        "wifi_standard".into(),
    ];
    let models = vec!["MODEL-A-100".into()];
    let p = parse(
        "电竞场景或需求优先推荐 2.5G 或 Wi-Fi 7 相关产品",
        &known(&slots, &models),
    )
    .expect("参数偏好应能识别");
    assert_eq!(p.when, vec![("scene".to_string(), vec!["other".to_string()])]);
    let spec = decode_attr(&p.prefer).expect("应编码成参数偏好");
    assert_eq!(spec.label, "2.5G 或 Wi-Fi 7");
    assert!(spec.any_of.iter().any(|c| c.slot == "copper_2_5g_ports" && c.min == 1.0));
    assert!(spec.any_of.iter().any(|c| c.slot == "wifi_standard" && c.min == 7.0));
}

#[test]
fn parses_explicit_slot_comparator_rule() {
    let slots = vec!["scene".into(), "copper_ports".into()];
    let models = vec!["MODEL-A-100".into()];
    let p = parse("酒店场景优先用 copper_ports>=24", &known(&slots, &models)).unwrap();
    let spec = decode_attr(&p.prefer).unwrap();
    assert_eq!(spec.any_of, vec![AttrCond { slot: "copper_ports".into(), min: 24.0 }]);
}

#[test]
fn attr_rule_conflicts_with_different_attr_same_scene() {
    let slots = vec!["scene".into(), "copper_2_5g_ports".into(), "wifi_standard".into()];
    let models: Vec<String> = vec![];
    let mut a = parse("办公场景优先推荐 2.5G 相关产品", &known(&slots, &models)).unwrap();
    a.rule_id = "R-A".into();
    let mut b = parse("办公场景优先推荐 Wi-Fi 7 相关产品", &known(&slots, &models)).unwrap();
    b.rule_id = "R-B".into();
    assert!(conflict(&b, &[a]).is_some(), "同条件不同参数偏好必须报冲突");
}

#[test]
fn attr_preference_ranks_only_inside_candidates() {
    use ictwb_match::prefer::{rank_with_facts, Why};
    let slots = vec!["scene".into(), "copper_2_5g_ports".into(), "wifi_standard".into()];
    let models: Vec<String> = vec![];
    let mut p = parse("电竞场景优先推荐 2.5G 或 Wi-Fi 7 相关产品", &known(&slots, &models)).unwrap();
    p.rule_id = "R-ATTR".into();
    let ordered = vec!["SKU-A".to_string(), "SKU-B".to_string(), "SKU-C".to_string()];
    let ctx = [("scene".to_string(), "other".to_string())].into_iter().collect();
    let matches = |sku: &str, spec: &ictwb_match::prefer::AttrSpec| {
        spec.any_of.iter().any(|c| {
            (sku == "SKU-C" && c.slot == "wifi_standard" && c.min <= 7.0)
                || (sku == "SKU-B" && c.slot == "copper_2_5g_ports")
        })
    };
    let (out, log) = rank_with_facts(&ordered, &[p.clone()], &ctx, |_| false, matches);
    assert_eq!(out, vec!["SKU-B".to_string(), "SKU-A".to_string(), "SKU-C".to_string()]);
    assert_eq!(log[0].why, Why::Hit);

    let none = |_: &str, _: &ictwb_match::prefer::AttrSpec| false;
    let (out2, log2) = rank_with_facts(&ordered, &[p], &ctx, |_| false, none);
    assert_eq!(out2, ordered, "没有命中项时列表不许变");
    assert_eq!(log2[0].why, Why::NotInCandidates);
}
