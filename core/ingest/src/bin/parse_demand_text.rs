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

/// round 589（用户 2026-12-15 拍板「只出声、不改预算」）：把客户写明的
/// 「N 台 AP、每台 X W」放进 `context`，供配单页和机型受电参数比对。
/// **不动 `poe_load_w`**——机型参数仍是预算口径，差得多就提示客户复核。
fn attach_ap_stated(obj: &mut serde_json::Value, text: &str) {
    let Some((qty, per)) = nlq::stated_ap_load(text) else {
        return;
    };
    if !obj.get("context").is_some_and(|c| c.is_object()) {
        obj["context"] = serde_json::json!({});
    }
    if let Some(m) = obj["context"].as_object_mut() {
        m.insert("ap_stated_qty".to_string(), serde_json::json!(qty.to_string()));
        m.insert("ap_stated_per_w".to_string(), serde_json::json!(per.to_string()));
    }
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
    // round 529（D-666）：端口归属先按「库里接不接得了」筛。能力表由
    // `scripts/export_port_capacity.py` 从库导出；**没给/读不到就退回旧行为**（不剔人），
    // 不因为少一个文件就把可能接得了的设备排除掉。
    // round 542（T28 P3-529-3）：能力表原来只有显式 `--capacity` 才生效——同一个引擎，
    // 命令行加了表会「按库里接不接得了筛」，产品路径不加就静默退回旧行为，两套口径。
    // 现在默认按 `ICTWB_CAPACITY` 或 `.local/port-capacity.tsv` 找；找不到就在 stderr 明确说一声，
    // **不静默**（读不到的降级与「本来就没必要筛」不是一回事）。
    let default_cap = std::env::var("ICTWB_CAPACITY")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::path::PathBuf::from(".local/port-capacity.tsv"));
    let cap_path = arg("--capacity").map(std::path::PathBuf::from).or_else(|| {
        if default_cap.is_file() {
            Some(default_cap.clone())
        } else {
            None
        }
    });
    let cap = match cap_path.as_ref().map(|p| p.to_str().unwrap_or("")) {
        Some(p) => match nlq::PortCapacity::load(std::path::Path::new(p)) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("能力表读不了（{e}）——本轮按不剔人处理");
                nlq::PortCapacity::default()
            }
        },
        None => {
            eprintln!(
                "能力表没配（{} 不在，也没给 --capacity）——本轮不按「库里接不接得了」筛端口归属",
                default_cap.display()
            );
            nlq::PortCapacity::default()
        }
    };
    if let Some((lines, notes)) = nlq::bom_layers_with_capacity(&text, &cap) {
        // D-487：把「库外物料」占位层抽出来单列，不参与选型
        let (skip, keep): (Vec<_>, Vec<_>) = lines
            .into_iter()
            .partition(|l| l.get("class").and_then(|v| v.as_str()) == Some("out_of_scope"));
        let mut os: Vec<String> = Vec::new();
        let mut parts: Vec<String> = Vec::new();
        // round 410：超出产品库能力的层（25G/40G/100G…）单列，不和「网线机柜」混在一起。
        let mut beyond: Vec<String> = Vec::new();
        for l in &skip {
            let label = l.get("label").and_then(|v| v.as_str()).unwrap_or("");
            let qty = l.get("qty").and_then(|v| v.as_u64()).unwrap_or(1);
            // round 518：label 里常常已经带着台数（「2 台 100G 交换机」），再拼「× 2」就成了
            // 「2 台 100G 交换机 × 2」——同一个数说了两遍，读者会以为要买 4 台。
            let item = if label.chars().any(|c| c.is_ascii_digit()) && label.contains('台') {
                label.to_string()
            } else {
                format!("{label} × {qty}")
            };
            // 电源模块/板卡/引擎是**随主机配套**的配件，不是要另买的东西（R-06 配件不单独推荐）
            // D-493：光模块**不属于**这一类——它是单独计价、要按光口数量配的（案例 3 光模块
            // 花了 64,000，占整单 38%）。把它塞进「不单独计价」等于白送，漏一笔大钱。
            if nlq::layer_beyond_capacity(label) {
                beyond.push(item);
            } else if label.contains("光模块") || label.contains("SFP") {
                os.push(item);
            } else if ["电源模块", "电源", "板卡", "引擎", "模块", "授权"].iter().any(|k| label.contains(k)) {
                parts.push(item);
            } else {
                os.push(item);
            }
        }
        println!("【识别为按层清单】{} 层（每层按端口数与介质选型）", keep.len());
        if !parts.is_empty() {
            println!("  · 随主机配套的配件（不单独计价）：{}", parts.join("、"));
        }
        if !beyond.is_empty() {
            println!(
                "  · 超出产品库能力（需单独立项 / 另行选购，不是「再买一台」就行）：{}",
                beyond.join("、")
            );
        }
        if !os.is_empty() {
            println!("  · 另需采购（库里没有）：{}", os.join("、"));
        }
        for n in &notes {
            println!("  · {n}");
        }
        // round 402：多台的层把「每台 / 合计」怎么读的当面说清（结果页照抄这句）。
        for l in &keep {
            if let Some(b) = l.get("port_basis").and_then(|v| v.as_str()) {
                println!("  · 口径：{b}");
            }
        }
        // round 415：主备层单列一行。埋在 JSON 字段里等于没写——人看的是屏幕，
        // 而这句决定「两台都买、但容量只算一台」会不会被当成少配。
        let standby: Vec<&str> = keep
            .iter()
            .filter(|l| l.get("redundancy").and_then(|v| v.as_str()) == Some("active_standby"))
            .filter_map(|l| l.get("label").and_then(|v| v.as_str()))
            .collect();
        if !standby.is_empty() {
            println!(
                "  · 主备：{} —— 两台都要买，容量只按单台算（不是按台数翻倍）",
                standby.join("、")
            );
        }
        let mut obj = serde_json::json!({"title": text.trim(), "lines": keep});
        // D-493：「满配光模块等全套」写在规格段里，决定模块按每口配还是按链路配
        if ["满配光模块", "配齐光模块", "光模块全套", "满配SFP", "满配光", "配齐光"]
            .iter()
            .any(|k| text.contains(k))
        {
            obj["context"] = serde_json::json!({"modules": "full"});
        }
        // round 579：客户写明「20 台摄像头，每台 8 W」——负载带进 demand，
        // 否则 PoE 预算环节只能说「型号参数里没有受电功率」，等于把他说过的数丢了。
        if let Some(w) = nlq::stated_terminal_load(&text) {
            obj["poe_load_w"] = serde_json::json!(w);
            let mut ctx = obj["context"].clone();
            if !ctx.is_object() {
                ctx = serde_json::json!({});
            }
            ctx["poe_load_basis"] = serde_json::json!("stated_per_unit_w");
            obj["context"] = ctx;
        }
        // D-523：解析阶段的提示（框式按机框处理、小口数写框式、板卡规格取自下一段……）
        // 原来只在解析窗口打屏，进不了 plan_network 的结果页——交付时等于没说。
        // 写进 demand JSON 带下去，由结果页原样打印。
        // D-524（round 182 P2）：没有提示也要写空数组。原来无提示就整个字段不写，
        // plan_network 读不到就静默跳过——旧文件/手工 JSON 一跑，「解析提示 0 条」
        // 分不清是「本来没提示」还是「提示在这一步丢了」。
        // round 548（T28 P3-542-1）：`＠未挂：` 开头的提示（纯端口尾巴挂不上任何设备）
        // 结构化带进 `unattached_ports`，方案页的缺口区要列，不能只在解析提示里说一句。
        let (un, rest): (Vec<String>, Vec<String>) =
            notes.into_iter().partition(|n| n.starts_with("＠未挂："));
        obj["parse_notes"] = serde_json::json!(rest);
        if !un.is_empty() {
            obj["unattached_ports"] = serde_json::json!(un
                .into_iter()
                .map(|n| n.trim_start_matches("＠未挂：").to_string())
                .collect::<Vec<_>>());
        }
        let mut oos = os.clone();
        if !parts.is_empty() {
            oos.extend(parts.iter().map(|p| format!("（配件，随主机配）{p}")));
        }
        if !oos.is_empty() {
            obj["out_of_scope"] = serde_json::json!(oos);
        }
        if !beyond.is_empty() {
            obj["beyond_capacity"] = serde_json::json!(beyond);
        }
        attach_ap_stated(&mut obj, &text);
        let body = serde_json::to_string_pretty(&obj).expect("序列化失败");
        println!("\n【需求 JSON】");
        println!("{body}");
        if let Some(out) = arg("--out") {
            std::fs::write(&out, &body).expect("写文件失败");
            println!("\n已写入 {out}");
        }
        return;
    }

    let n = nlq::digest(&text);
    // round 584：先算需求再打印核对清单——两段话不能自相矛盾。
    // 「交换机 6 台」这类只写了台数、没写端口的句子，`hits` 是空的，于是清单第一行说
    // 「没有认出任何可配单的信息」，紧接着【配不出来】又说「你写了 6 台交换机」——
    // 客户会以为引擎前后打架。真读到了设备台数就必须承认读到。
    let res = nlq::to_demand(&n, text.trim());
    let explain = match &res {
        Err(e) => nlq::explain_after_refusal(&n, e),
        Ok(v) => nlq::explain_for_demand(&n, v),
    };
    println!("【读到了什么】");
    print!("{explain}");

    match res {
        Ok(mut v) => {
            attach_ap_stated(&mut v, &text);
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
