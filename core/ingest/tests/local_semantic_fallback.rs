//! D-876：规则拒答 → 本地离线语义模型固定字段候选 → 原句核对 → 确定性建单 / 明确追问。
//! 使用假 llama-cli 可执行文件验证接线与回退，不联网、不需要真实权重。

#![cfg(unix)]

use ictwb_ingest::nlq::PortCapacity;
use ictwb_ingest::semantic::LocalModelPaths;
use ictwb_ingest::text_request::{
    parse_rule, parse_text_with_local_model, ParsedKind, TextParseOutcome,
};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

struct Fixture {
    dir: PathBuf,
    model: PathBuf,
    marker: PathBuf,
}

impl Fixture {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "ictwb-sem-fallback-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let model = dir.join("model.gguf");
        std::fs::write(&model, b"fake-model").unwrap();
        let marker = dir.join("called.marker");
        Self { dir, model, marker }
    }

    fn bin(&self, body: &str) -> PathBuf {
        let p = self.dir.join("llama-cli-fake");
        std::fs::write(&p, body).unwrap();
        let mut perm = std::fs::metadata(&p).unwrap().permissions();
        perm.set_mode(0o755);
        std::fs::set_permissions(&p, perm).unwrap();
        p
    }

    fn paths(&self, body: &str) -> LocalModelPaths {
        LocalModelPaths { bin: self.bin(body), model: self.model.clone() }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn script(output_json: &str) -> String {
    format!("#!/bin/sh\necho 'banner'\nprintf '%s\\n' '{output_json}'\n")
}

#[test]
fn rule_success_path_never_calls_local_model() {
    let fx = Fixture::new("rule-first");
    let body = format!(
        "#!/bin/sh\ntouch '{}'\nprintf '%s\\n' '{{\"intent\":\"other\",\"stores\":null,\"cameras_per_store\":null,\"cameras_total\":null,\"cameras\":null,\"wan_mbps\":null,\"hq_display\":false}}'\n",
        fx.marker.display()
    );
    let paths = fx.paths(&body);
    let text = "7个连锁店异地组网，每个地方有6个摄像头需要在总部上墙";
    // 此句规则能直接解析；规则成功路径不得调用模型。
    let rule = parse_rule(text, &PortCapacity::default());
    assert!(matches!(rule.kind, ParsedKind::Success), "前提：该句规则先成功");
    let out = parse_text_with_local_model(text, &PortCapacity::default(), &paths);
    match out {
        TextParseOutcome::Parsed { normalization_line, .. } => {
            assert!(normalization_line.is_none(), "规则成功路径不应写模型归一化行");
        }
        TextParseOutcome::Refused { error, .. } => panic!("规则成功的句子不应拒答：{error}"),
    }
    assert!(!fx.marker.exists(), "规则成功路径必须完全不调用本地语义模型");
}

#[test]
fn user_phrase_is_parsed_by_semantic_fallback_with_three_layers() {
    let fx = Fixture::new("user-phrase");
    let paths = fx.paths(&script(
        r#"{"intent":"multi_site_cctv","stores":7,"cameras_per_store":6,"cameras_total":42,"cameras":null,"wan_mbps":null,"hq_display":true}"#,
    ));
    let text = "7家连锁门店，每店6路摄像头需要传回总部上墙";
    // 前提：现有规则确实解析不了这句（用户截图里的真实失败句）。
    let rule = parse_rule(text, &PortCapacity::default());
    assert!(matches!(rule.kind, ParsedKind::Refused(_)), "前提：该句规则拒答");

    match parse_text_with_local_model(text, &PortCapacity::default(), &paths) {
        TextParseOutcome::Parsed { human, demand, normalization_line, profile } => {
            let line = normalization_line.expect("应有本地语义兜底可观测行");
            assert!(line.starts_with("【本地语义兜底】结果=已采用"), "{line}");
            assert!(line.contains("门店=7") && line.contains("每店摄像头=6") && line.contains("合计=42"), "{line}");
            let lines = demand["lines"].as_array().unwrap();
            assert_eq!(lines.len(), 3, "门店网关 + 门店 PoE 交换机 + 总部网关");
            assert_eq!(lines[0]["qty"], 7);
            assert_eq!(lines[1]["qty"], 7);
            assert_eq!(lines[2]["qty"], 1);
            assert_eq!(demand["context"]["multi_site_stores"], "7");
            assert_eq!(demand["context"]["cameras_per_store"], "6");
            assert_eq!(demand["context"]["cameras_total"], "42");
            assert_eq!(demand["context"]["need_sdwan"], "true");
            assert_eq!(demand["semantic_extraction"]["rule_result"], "semantic_verified_ok");
            assert_eq!(profile["stores"], 7);
            assert!(human.contains("识别为多门店组网"), "{human}");
            // 总部不加汇聚交换机（D-874）；摄像头等库外项单列
            assert!(demand["out_of_scope"].as_array().unwrap().iter().any(|v| v.as_str().unwrap_or("").contains("摄像头 × 42")));
        }
        TextParseOutcome::Refused { human, normalization_line, error } => {
            panic!("应解析成功，实际拒答：{error}\n{human}\n{normalization_line:?}")
        }
    }
}

#[test]
fn model_hallucinated_store_count_is_rejected_and_asks_user() {
    let fx = Fixture::new("hallucinated");
    // 原句没写门店数，模型硬编 5 家；原句核对拿不到依据 -> 丢弃字段并追问，绝不按 5 家出单。
    let paths = fx.paths(&script(
        r#"{"intent":"multi_site_cctv","stores":5,"cameras_per_store":6,"cameras_total":30,"cameras":null,"wan_mbps":null,"hq_display":true}"#,
    ));
    let text = "几家连锁门店，每店6路摄像头需要传回总部上墙";
    match parse_text_with_local_model(text, &PortCapacity::default(), &paths) {
        TextParseOutcome::Refused { human, normalization_line, error } => {
            let line = normalization_line.unwrap_or_default();
            assert!(line.contains("结果=追问"), "{line}");
            assert!(line.contains("missing_stores"), "{line}");
            assert!(line.contains("stores:模型5在原句找不到依据"), "{line}");
            assert!(error.contains("门店数量"), "UI 核心说明必须明确说缺什么：{error}");
            assert!(!error.contains("model"), "不应把内部字段名丢给用户：{error}");
            assert!(human.contains("需要补充数量"), "{human}");
            assert!(human.contains("不会替你猜"), "{human}");
        }
        other => panic!("缺门店数应转追问，实际：{:?}", match other {
            TextParseOutcome::Parsed { human, .. } => format!("Parsed {human}"),
            TextParseOutcome::Refused { .. } => unreachable!(),
        }),
    }
}

#[test]
fn wrong_model_total_is_recomputed_and_mismatch_turns_into_question() {
    let fx = Fixture::new("recompute");
    let paths = fx.paths(&script(
        r#"{"intent":"multi_site_cctv","stores":7,"cameras_per_store":6,"cameras_total":90,"cameras":null,"wan_mbps":null,"hq_display":true}"#,
    ));
    let text = "7家连锁门店，每店6路摄像头需要传回总部上墙";
    match parse_text_with_local_model(text, &PortCapacity::default(), &paths) {
        TextParseOutcome::Parsed { demand, normalization_line, .. } => {
            assert_eq!(demand["context"]["cameras_total"], "42", "合计必须重算，不能信模型算错的 90");
            assert_eq!(demand["semantic_extraction"]["model_total_recomputed"], true);
            assert!(normalization_line.unwrap_or_default().contains("合计=42"));
        }
        TextParseOutcome::Refused { error, .. } => panic!("应重算后解析成功：{error}"),
    }

    // 模型把每店摄像头数说成 8（原句是 6）：核对不一致 -> 该字段丢弃 -> 转追问，不按 8 出单。
    let fx2 = Fixture::new("mismatch");
    let paths2 = fx2.paths(&script(
        r#"{"intent":"multi_site_cctv","stores":7,"cameras_per_store":8,"cameras_total":56,"cameras":null,"wan_mbps":null,"hq_display":true}"#,
    ));
    match parse_text_with_local_model(text, &PortCapacity::default(), &paths2) {
        TextParseOutcome::Refused { error, normalization_line, .. } => {
            assert!(error.contains("每家门店的摄像头数量"), "{error}");
            assert!(normalization_line.unwrap_or_default().contains("missing_cameras_per_store"));
        }
        TextParseOutcome::Parsed { .. } => panic!("模型与原文不一致时不得出单"),
    }
}

#[test]
fn unrelated_request_falls_back_to_original_refusal() {
    let fx = Fixture::new("unrelated");
    let paths = fx.paths(&script(
        r#"{"intent":"multi_site_cctv","stores":5,"cameras_per_store":4,"cameras_total":20,"cameras":null,"wan_mbps":null,"hq_display":true}"#,
    ));
    let text = "办公室有30个人，需要做WiFi覆盖";
    match parse_text_with_local_model(text, &PortCapacity::default(), &paths) {
        TextParseOutcome::Refused { error, normalization_line, .. } => {
            let line = normalization_line.unwrap_or_default();
            assert!(line.starts_with("【本地语义兜底】结果=回退"), "{line}");
            assert!(line.contains("not_multi_site_or_missing_fields"), "{line}");
            assert!(!line.contains("结果=追问"), "非多门店需求不能乱追问：{line}");
            assert!(!error.is_empty());
        }
        TextParseOutcome::Parsed { .. } => panic!("无关需求不得因模型乱标 multi_site 而出单"),
    }
}

#[test]
fn invalid_output_and_nonzero_exit_are_observable_fallbacks() {
    let fx = Fixture::new("invalid");
    let paths = fx.paths("#!/bin/sh\necho 'not json'\n");
    let text = "7家连锁门店，每店6路摄像头需要传回总部上墙";
    match parse_text_with_local_model(text, &PortCapacity::default(), &paths) {
        TextParseOutcome::Refused { normalization_line, .. } => {
            let line = normalization_line.unwrap_or_default();
            assert!(line.contains("结果=回退") && line.contains("fallback_reason=invalid_output"), "{line}");
        }
        TextParseOutcome::Parsed { .. } => panic!("无效输出不得出单"),
    }

    let fx2 = Fixture::new("nonzero");
    let paths2 = fx2.paths("#!/bin/sh\necho 'boom' >&2\nexit 7\n");
    match parse_text_with_local_model(text, &PortCapacity::default(), &paths2) {
        TextParseOutcome::Refused { normalization_line, .. } => {
            let line = normalization_line.unwrap_or_default();
            assert!(line.contains("fallback_reason=model_failed"), "{line}");
        }
        TextParseOutcome::Parsed { .. } => panic!("模型失败不得出单"),
    }
}


#[test]
fn cross_site_cctv_phrase_uses_verified_model_fields_and_three_layers() {
    let fx = Fixture::new("cross-site");
    let paths = fx.paths(&script(
        r#"{"intent":"cross_site_cctv","stores":null,"cameras_per_store":null,"cameras_total":20,"cameras":20,"wan_mbps":1000,"hq_display":false}"#,
    ));
    let text = "客户异地组网，汕头宽带1000M，有20多个400万全彩摄像头，要网传到深圳，哪个型号符合客户要求？";
    let rule = parse_rule(text, &PortCapacity::default());
    assert!(matches!(rule.kind, ParsedKind::Refused(_)), "前提：通用规则拒答这句");

    match parse_text_with_local_model(text, &PortCapacity::default(), &paths) {
        TextParseOutcome::Parsed { human, demand, normalization_line, profile } => {
            let line = normalization_line.expect("应有本地语义兜底可观测行");
            assert!(line.contains("结果=已采用") && line.contains("摄像头=20"), "{line}");
            assert!(line.contains("20多个") && line.contains("宽带=1000 Mbps"), "{line}");
            let lines = demand["lines"].as_array().unwrap();
            assert_eq!(lines.len(), 3, "分支网关 + 分支 PoE 交换机 + 接收端网关（无汇聚交换机）");
            assert_eq!(lines[0]["class"], "gateway");
            assert_eq!(lines[1]["class"], "switch");
            assert_eq!(lines[2]["class"], "gateway");
            let branch_hard = lines[0]["hard"].as_array().unwrap();
            assert!(branch_hard.iter().any(|h| h["slot"] == "sdwan" && h["at_least"] == 1));
            assert!(branch_hard.iter().any(|h| h["slot"] == "sdwan_camera_endpoints" && h["at_least"] == 20));
            assert!(branch_hard.iter().any(|h| h["slot"] == "copper_ports" && h["at_least"] == 1));
            let sw_hard = lines[1]["hard"].as_array().unwrap();
            assert!(sw_hard.iter().any(|h| h["slot"] == "copper_ports" && h["at_least"] == 21));
            assert!(sw_hard.iter().any(|h| h["slot"] == "poe" && h["at_least"] == 20));
            assert!(sw_hard.iter().any(|h| h["slot"] == "poe_budget_w" && h["at_least"] == 160));
            let hub_hard = lines[2]["hard"].as_array().unwrap();
            assert!(hub_hard.iter().any(|h| h["slot"] == "sdwan_branches" && h["at_least"] == 1));
            assert!(hub_hard.iter().any(|h| h["slot"] == "sdwan_camera_endpoints" && h["at_least"] == 20));
            assert_eq!(demand["semantic_extraction"]["cameras"], 20);
            assert_eq!(demand["semantic_extraction"]["cameras_fuzzy_lower_bound"], true);
            assert_eq!(demand["semantic_extraction"]["wan_mbps"], 1000);
            assert_eq!(profile["cross_site_cctv"], true);
            assert!(human.contains("识别为单分支异地组网摄像头回传"), "{human}");
        }
        TextParseOutcome::Refused { human, normalization_line, error } => {
            panic!("应解析成功，实际拒答：{error}\n{human}\n{normalization_line:?}")
        }
    }
}

#[test]
fn cross_site_hallucinated_camera_count_or_broadband_is_rejected() {
    // 原句没写摄像头路数，模型硬编 30 路 -> 丢弃并追问，绝不出单。
    let fx = Fixture::new("cross-site-no-count");
    let paths = fx.paths(&script(
        r#"{"intent":"cross_site_cctv","stores":null,"cameras_per_store":null,"cameras_total":30,"cameras":30,"wan_mbps":1000,"hq_display":false}"#,
    ));
    let text = "客户异地组网，汕头宽带1000M，摄像头要网传到深圳";
    match parse_text_with_local_model(text, &PortCapacity::default(), &paths) {
        TextParseOutcome::Refused { human, normalization_line, error } => {
            let line = normalization_line.unwrap_or_default();
            assert!(line.contains("结果=追问") && line.contains("missing=cameras"), "{line}");
            assert!(error.contains("摄像头总路数"), "{error}");
            assert!(!error.contains("model"), "不应把内部字段名丢给用户：{error}");
            assert!(human.contains("不会替你猜"), "{human}");
        }
        TextParseOutcome::Parsed { .. } => panic!("编造的摄像头路数不得出单"),
    }

    // 原句有 30 路但没写宽带速率，模型编 1000M -> 宽带字段丢弃，仍按已核对的 30 路出单。
    let fx2 = Fixture::new("cross-site-fake-wan");
    let paths2 = fx2.paths(&script(
        r#"{"intent":"cross_site_cctv","stores":null,"cameras_per_store":null,"cameras_total":30,"cameras":30,"wan_mbps":1000,"hq_display":false}"#,
    ));
    let text2 = "客户异地组网，30路摄像头要网传到深圳";
    match parse_text_with_local_model(text2, &PortCapacity::default(), &paths2) {
        TextParseOutcome::Parsed { demand, normalization_line, .. } => {
            let line = normalization_line.unwrap_or_default();
            assert!(line.contains("宽带=未写"), "{line}");
            assert!(line.contains("wan_mbps:模型1000在原句找不到依据"), "{line}");
            assert_eq!(demand["semantic_extraction"]["wan_mbps"], serde_json::Value::Null);
            let branch_hard = demand["lines"][0]["hard"].as_array().unwrap();
            assert!(!branch_hard.iter().any(|h| h["slot"] == "copper_ports"), "未写宽带不得卡 WAN 端口");
        }
        TextParseOutcome::Refused { error, .. } => panic!("已核对到 30 路应出单：{error}"),
    }
}

#[test]
fn local_only_multi_store_cctv_is_refused_not_accepted() {
    // R-30 反例：多门店 + 每家摄像头 + 只本地存储/不联网；即使模型声称 multi 也不得采用。
    let fx = Fixture::new("local-only-multi");
    let paths = fx.paths(&script(
        r#"{"intent":"multi_site_cctv","stores":5,"cameras_per_store":3,"cameras_total":15,"cameras":null,"wan_mbps":null,"hq_display":true}"#,
    ));
    let text = "一共5家便利店，每家装3个摄像头，只用本地存储，不联网。";
    let rule = parse_rule(text, &PortCapacity::default());
    assert!(matches!(rule.kind, ParsedKind::Refused(_)), "本地-only 多门店句规则不得出多门店方案");
    match parse_text_with_local_model(text, &PortCapacity::default(), &paths) {
        TextParseOutcome::Refused { human, normalization_line, .. } => {
            let line = normalization_line.unwrap_or_default();
            assert!(!line.contains("结果=已采用"), "本地-only 句不得被语义层采用：{line}");
            assert!(!human.contains("识别为多门店组网"), "不得出多门店方案：{human}");
        }
        TextParseOutcome::Parsed { human, .. } => panic!("本地-only 多门店句不得出单：{human}"),
    }

    // 规则路径：不传总部 / 只在本地看也不得直接走修复前的多门店规则。
    let text2 = "6家门店每家装4个摄像头，录像只在本地看，不传总部。";
    let rule2 = parse_rule(text2, &PortCapacity::default());
    assert!(matches!(rule2.kind, ParsedKind::Refused(_)), "本地-only 多门店句规则必须拒答");
}

#[test]
fn cross_site_branch_requires_original_text_scene_not_only_model_intent() {
    // 跨城分支不得只凭模型 intent=cross_site_cctv 放行；原句不像跨城回传时只能回退。
    let fx = Fixture::new("cross-intent-gate");
    let paths = fx.paths(&script(
        r#"{"intent":"cross_site_cctv","stores":null,"cameras_per_store":null,"cameras_total":20,"cameras":20,"wan_mbps":null,"hq_display":false}"#,
    ));
    let text = "门店要装20个摄像头，画面集中管理";
    match parse_text_with_local_model(text, &PortCapacity::default(), &paths) {
        TextParseOutcome::Refused { normalization_line, .. } => {
            let line = normalization_line.unwrap_or_default();
            assert!(!line.contains("结果=已采用"), "非跨城原句不得因模型 intent 放行：{line}");
        }
        TextParseOutcome::Parsed { human, .. } => panic!("模型 intent 不得绕过跨城场景门禁：{human}"),
    }
}
