//! D-900：用户选定的官网参数在自然语言入口也要落约束（硬 / 软按配置）。
use ictwb_ingest::nlq::PortCapacity;
use ictwb_ingest::text_request::{parse_rule, ParsedKind};

#[test]
fn natural_language_selected_params_follow_policy() {
    let p = parse_rule("出口网关1台，支持IPTV，最大用户数量500", &PortCapacity::default());
    assert!(matches!(p.kind, ParsedKind::Success), "应能解析");
    let v = p.obj.expect("有需求 JSON");
    let hard = v["lines"][0]["hard"].as_array().cloned().unwrap_or_default();
    let expect = v["lines"][0]["expect"].as_array().cloned().unwrap_or_default();
    assert!(hard.iter().any(|x| x["slot"] == "cap_p0977"), "IPTV 硬约束：{v}");
    assert!(expect.iter().any(|x| x["slot"] == "cap_p1324" && x["demand"] == 500.0), "最大用户数量软约束：{v}");
}

#[test]
fn negative_mention_is_not_a_constraint() {
    let p = parse_rule("出口网关1台，不支持IPTV", &PortCapacity::default());
    assert!(matches!(p.kind, ParsedKind::Success));
    let v = p.obj.expect("有需求 JSON");
    let hard = v["lines"][0]["hard"].as_array().cloned().unwrap_or_default();
    assert!(hard.iter().all(|x| x["slot"] != "cap_p0977"), "否定写法不能当要求：{v}");
}

#[test]
fn positive_alias_starting_with_support_word_triggers() {
    for text in [
        "接入交换机1台，支持25G接口，24个千兆电口",
        "接入交换机1台，需要支持25G接口，24个千兆电口",
    ] {
        let p = parse_rule(text, &PortCapacity::default());
        let v = p.obj.unwrap_or_else(|| panic!("{text} 应解析"));
        let hard = v["lines"][0]["hard"].as_array().cloned().unwrap_or_default();
        assert!(hard.iter().any(|x| x["slot"] == "cap_p3677"), "{text} 要触发 cap_p3677：{v}");
    }
    let p = parse_rule("接入交换机1台，不支持25G接口，24个千兆电口", &PortCapacity::default());
    let v = p.obj.expect("有需求 JSON");
    let hard = v["lines"][0]["hard"].as_array().cloned().unwrap_or_default();
    assert!(hard.iter().all(|x| x["slot"] != "cap_p3677"), "「不支持25G接口」不能触发：{v}");
}

#[test]
fn rust_and_python_parser_vectors_agree() {
    let raw = std::fs::read_to_string("../../fixtures/selected-param-parser-vectors.json").expect("读向量");
    let vecs: Vec<serde_json::Value> = serde_json::from_str(&raw).expect("解析向量");
    for v in vecs {
        let slot = v["slot"].as_str().unwrap();
        let input = v["raw"].as_str().unwrap();
        let expected = v["expected"].as_str().map(str::to_string);
        assert_eq!(
            ictwb_ingest::selected_constraints::parse_value(slot, input),
            expected,
            "向量 {slot} {input:?}"
        );
    }
}

#[test]
fn vlan_is_soft_after_user_decision() {
    let p = parse_rule("交换机1台，支持VLAN，24个千兆电口", &PortCapacity::default());
    let v = p.obj.expect("有需求 JSON");
    let hard = v["lines"][0]["hard"].as_array().cloned().unwrap_or_default();
    let expect = v["lines"][0]["expect"].as_array().cloned().unwrap_or_default();
    assert!(hard.iter().all(|x| x["slot"] != "cap_p3740"), "VLAN 已按用户拍板改软约束：{v}");
    assert!(expect.iter().any(|x| x["slot"] == "cap_p3740"), "VLAN 应在软约束里：{v}");
}
