//! 一段中文需求 → 引擎能吃的需求 JSON（D-447）。
//!
//! 用法：
//! `cargo run -p ictwb-ingest --bin parse_demand_text -- --text "酒店130间客房，无线覆盖，另外60个网口给摄像头"`
//! 或者 `--file demand.txt`；`--out x.json` 写文件（默认打屏）。
//!
//! 输出两段：先给人看的核对清单（哪条是原话、哪条是推的、还缺什么），
//! 再是 JSON。**先看清单再看 JSON**——JSON 只是给引擎的，清单才是给客户的。
//!
//! D-767：规则先跑；只有规则拒答/歧义/解析失败时才调用内置最小模型做自然语言归一化，
//! 把候选句再交同一套规则解析。规则成功路径完全不调用模型，输出逐字节不变。
//! 模型不得改动数字 / 台数 / 单位 / 端口 / 否定词 / 限定词 / 型号专名（保真断言不过即回退）。
//! 实现统一在 `ictwb_ingest::text_request`，本 bin 只负责参数、落盘与逐字输出。

use ictwb_ingest::semantic::LocalModelPaths;
use ictwb_ingest::text_request::{
    load_capacity, parse_rule, parse_text, parse_text_with_local_model, ParsedKind, TextParseOutcome,
};
use serde_json::Value;

fn arg(flag: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
}

fn emit_success(human: &str, obj: &Value, out_flag: &Option<String>) {
    let body = serde_json::to_string_pretty(obj).expect("序列化失败");
    print!("{human}");
    println!("\n【需求 JSON】");
    println!("{body}");
    if let Some(out) = out_flag {
        std::fs::write(out, &body).expect("写文件失败");
        println!("\n已写入 {out}");
    }
}

fn flag(flag: &str) -> bool {
    std::env::args().any(|a| a == flag)
}

fn main() {
    let text = match (arg("--text"), arg("--file")) {
        (Some(t), _) => t,
        (None, Some(f)) => std::fs::read_to_string(&f).expect("需求文件读不到"),
        _ => {
            eprintln!("给 --text 或 --file");
            std::process::exit(2);
        }
    };
    let out_flag = arg("--out");
    let cap_arg = arg("--capacity");
    let (cap, warning) = load_capacity(cap_arg.as_deref());
    if let Some(w) = warning {
        eprintln!("{w}");
    }

    if flag("--rule-only") {
        let parsed = parse_rule(&text, &cap);
        match parsed.kind {
            ParsedKind::Success => {
                print!("{}", parsed.human);
                std::process::exit(0);
            }
            ParsedKind::Refused(msg) => {
                print!("{}", parsed.human);
                if parsed.human.trim().is_empty() {
                    print!("{msg}");
                }
                std::process::exit(3);
            }
        }
    }

    // 仅评测/开发用：显式指定 llama-cli 与候选 GGUF（跳过随包权重 hash 锁）。
    // 不传这两个参数时仍走生产 parse_text（随包路径 + MODEL_SHA256 强校验）。
    let local_paths = match (arg("--local-model-bin"), arg("--local-model-gguf")) {
        (Some(bin), Some(model)) => Some(LocalModelPaths {
            bin: std::path::PathBuf::from(bin),
            model: std::path::PathBuf::from(model),
        }),
        _ => None,
    };
    let outcome = match local_paths.as_ref() {
        Some(paths) => parse_text_with_local_model(&text, &cap, paths),
        None => parse_text(&text, &cap),
    };
    match outcome {
        TextParseOutcome::Parsed { human, demand, normalization_line, .. } => {
            if let Some(line) = normalization_line {
                println!("{line}");
            }
            emit_success(&human, &demand, &out_flag);
        }
        TextParseOutcome::Refused { human, normalization_line, .. } => {
            print!("{human}");
            if let Some(line) = normalization_line {
                println!("{line}");
            }
            std::process::exit(3);
        }
    }
}
