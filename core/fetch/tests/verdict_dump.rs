//! 取证工具：把语料逐份过一遍**实现自己的**判定入口，输出机读行供门禁统计（第 143 轮 N-142-1）。
//!
//! 默认不跑（读 `.local/` 本地语料，不入库）。用法：
//!   cargo test -p ictwb-fetch --offline -- --ignored verdict_dump --nocapture
//! 输出每行：`VERDICT\t<相对路径>\t<status>\t<分组>\t<verdict>`
//!   分组 = blocked（被挡页）/ api_error（接口报错体）/ step1（型号列表应答）/ page（step2 参数页）
//! 门禁 `scripts/challenge_gate.py` 只做统计与门槛判断，不再自己复刻分类器。

use std::path::{Path, PathBuf};

#[test]
#[ignore = "读本地 .local 语料，供门禁取证；需要 --ignored"]
fn verdict_dump() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.local/spec-dump");
    if !root.exists() {
        println!("VERDICT-SKIP 没有 .local/spec-dump");
        return;
    }

    let mut samples: Vec<(PathBuf, u16, String)> = Vec::new();
    for (manifest, group) in [
        (root.join("blocked/manifest.tsv"), "blocked"),
        (root.join("api-error/manifest.tsv"), "api_error"),
    ] {
        collect_manifest(&manifest, group, &mut samples);
    }

    // 入仓夹具（脱敏后的 405 拦截页）也一起判，免得门禁只信 .local。
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/step1");
    let fixture_405 = fixtures.join("malformed.html");
    if fixture_405.exists() {
        samples.push((fixture_405, 405, "blocked".to_string()));
    }
    // 200 + 拦截正文：唯一危险的形态（形似成功）。正文是真实 405 页，只回放了状态码。
    let fixture_200 = fixtures.join("challenge-200.html");
    if fixture_200.exists() {
        samples.push((fixture_200, 200, "blocked".to_string()));
    }

    // 其余 .json 一律当「页面」逐份判；step1 目录单独分组（型号列表应答不是参数表）。
    let mut rest: Vec<PathBuf> = Vec::new();
    walk(&root, &mut rest);
    for p in rest {
        if p.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        if samples.iter().any(|(q, _, _)| *q == p) {
            continue;
        }
        let group = if p.components().any(|c| c.as_os_str() == "step1") {
            "step1"
        } else {
            "page"
        };
        samples.push((p, 200, group.to_string()));
    }

    for (path, status, group) in samples {
        let Ok(body) = std::fs::read_to_string(&path) else { continue };
        let (verdict, _) = ictwb_fetch::step2_verdict(status, &body, true);
        let rel = path.strip_prefix(&root).unwrap_or(&path);
        println!("VERDICT\t{}\t{}\t{}\t{}", rel.display(), status, group, verdict);
    }
    println!("VERDICT-SKIP done");
}

fn collect_manifest(path: &Path, group: &str, out: &mut Vec<(PathBuf, u16, String)>) {
    let Ok(text) = std::fs::read_to_string(path) else { return };
    let base = path.parent().unwrap_or(Path::new("."));
    for line in text.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 2 {
            continue;
        }
        let Ok(status) = cols[1].trim().parse::<u16>() else { continue };
        out.push((base.join(cols[0].trim()), status, group.to_string()));
    }
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}
