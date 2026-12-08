//! 真实 step1 语料回归（第 134 轮 G2）。
//!
//! 语料来自线上只读探针，落在 `.local/spec-dump/step1/`（`.local` 不入库）：
//! - `real.json`：真型号，`data` 是数组、带 `software`
//! - `fake.json`：伪造型号，`code=0` 且 `data=""`（键在、值为空）
//! - `malformed.json`：畸形型号（含特殊字符与引号），端点直接回 HTML 405
//!
//! 语料不在时测试跳过（CI 干净检出没有 `.local`）。

use std::path::PathBuf;

fn corpus(name: &str) -> Option<String> {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop(); // core
    p.pop(); // repo root
    p.push(".local/spec-dump/step1");
    p.push(name);
    std::fs::read_to_string(p).ok()
}

#[test]
fn real_step1_corpus_matches_online_behaviour() {
    let Some(real) = corpus("real.json") else {
        eprintln!("skip: 没有 real.json 语料");
        return;
    };
    assert!(
        ictwb_fetch::parse_software(&real).is_some(),
        "真型号应答必须能取到 software：{}",
        &real[..real.len().min(120)]
    );

    let Some(fake) = corpus("fake.json") else {
        eprintln!("skip: 没有 fake.json 语料");
        return;
    };
    assert_eq!(
        ictwb_fetch::classify(&fake, "{}", "u", "2026-12-08T00:00:00Z"),
        ictwb_fetch::FetchOutcome::NotFound,
        "伪造型号是「键在、值为空」，判 NotFound"
    );

    let Some(bad) = corpus("malformed.json") else {
        eprintln!("skip: 没有 malformed.json 语料");
        return;
    };
    assert_eq!(
        ictwb_fetch::classify(&bad, "{}", "u", "2026-12-08T00:00:00Z"),
        ictwb_fetch::FetchOutcome::StructureChanged,
        "畸形型号回的是 HTML 405，判结构变化进人工，不得当成「没这个型号」"
    );
}
