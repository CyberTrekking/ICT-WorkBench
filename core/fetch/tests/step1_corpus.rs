//! 真实 step1 语料回归（第 134 轮 G2 / 第 135 轮 H2）。
//!
//! 语料已**脱敏入仓**（`tests/fixtures/step1/`，真型号换 `PM-1`、外站域名换 `example.com`）：
//! - `real.json`：真型号，`data` 是数组、带 `software`
//! - `fake.json`：伪造型号，`code=0` 且 `data=""`（键在、值为空）
//! - `malformed.html`：畸形型号（含特殊字符与引号），端点直接回 HTML 405。
//!   文件名用 `.html`：内容就是 HTML，叫 `.json` 是撒谎（第 136 轮小账）。
//!
//! 语料缺失时**直接失败**，不许「跳过冒充通过」（第 135 轮 H2）。

use std::path::PathBuf;

fn fixture(name: &str) -> String {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop(); // core
    p.pop(); // repo root
    p.push("tests/fixtures/step1");
    p.push(name);
    std::fs::read_to_string(&p)
        .unwrap_or_else(|e| panic!("测试语料缺失（必须入仓，不得静默跳过）：{} → {e}", p.display()))
}

#[test]
fn real_step1_corpus_matches_online_behaviour() {
    let real = fixture("real.json");
    assert!(
        ictwb_fetch::parse_software(&real).is_some(),
        "真型号应答必须能取到 software：{}",
        &real[..real.len().min(120)]
    );

    let fake = fixture("fake.json");
    assert_eq!(
        ictwb_fetch::classify(&fake, "{}", "u", "2026-12-08T00:00:00Z"),
        ictwb_fetch::FetchOutcome::NotFound,
        "伪造型号是「键在、值为空」，判 NotFound"
    );

    let bad = fixture("malformed.html");
    assert_eq!(
        ictwb_fetch::classify(&bad, "{}", "u", "2026-12-08T00:00:00Z"),
        ictwb_fetch::FetchOutcome::StructureChanged,
        "畸形型号回的是 HTML 405，判结构变化进人工，不得当成「没这个型号」"
    );
}

#[test]
fn literal_bujishe_is_a_valid_version_token() {
    // 第 136 轮 U4：线上真实字面值「不涉及」必须被当作可用版本。
    // 线上只读探针已确认：`software=不涉及` 拼进 step2 仍返回 200 + 625 条 specItems
    // （证据：.local/spec-dump/probe/step2-bujishe.json），所以不需要为它特判。
    let real = fixture("real.json");
    assert_eq!(
        ictwb_fetch::parse_software(&real).as_deref(),
        Some("不涉及"),
        "fixture 必须保留线上原字面值，不得为了好看改写成 V1"
    );
}
