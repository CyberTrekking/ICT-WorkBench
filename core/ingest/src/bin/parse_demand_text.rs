//! 一段中文需求 → 引擎能吃的需求 JSON（D-447）。
//!
//! 用法：
//! `cargo run -p ictwb-ingest --bin parse_demand_text -- --text "酒店130间客房，无线覆盖，另外60个网口给摄像头"`
//! 或者 `--file demand.txt`；`--out x.json` 写文件（默认打屏）。
//!
//! 输出两段：先给人看的核对清单（哪条是原话、哪条是推的、还缺什么），
//! 再是 JSON。**先看清单再看 JSON**——JSON 只是给引擎的，清单才是给客户的。

use ictwb_ingest::nlq;

fn arg(flag: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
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

    // 先看是不是「按层列的清单」。真实案例里这种写法很常见（案例10 就是），
    // 场景解析对它只会抓第一个数字，把几层压成一层。
    if let Some((lines, notes)) = nlq::bom_layers(&text) {
        println!("【识别为按层清单】{} 层（每层按端口数与介质选型）", lines.len());
        for n in &notes {
            println!("  · {n}");
        }
        let body = serde_json::to_string_pretty(&serde_json::json!({
            "title": text.trim(),
            "lines": lines,
        }))
        .expect("序列化失败");
        println!("\n【需求 JSON】");
        println!("{body}");
        if let Some(out) = arg("--out") {
            std::fs::write(&out, &body).expect("写文件失败");
            println!("\n已写入 {out}");
        }
        return;
    }

    let n = nlq::digest(&text);
    println!("【读到了什么】");
    print!("{}", nlq::explain(&n));

    match nlq::to_demand(&n, text.trim()) {
        Ok(v) => {
            let body = serde_json::to_string_pretty(&v).expect("序列化失败");
            println!("\n【需求 JSON】");
            println!("{body}");
            if let Some(out) = arg("--out") {
                std::fs::write(&out, &body).expect("写文件失败");
                println!("\n已写入 {out}");
            }
        }
        Err(e) => {
            println!("\n【配不出来】{e}");
            println!("请补一句：要配无线还是要配有线、大概多少个点。");
            std::process::exit(3);
        }
    }
}
