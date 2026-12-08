//! 在真实 dump 上跑一遍归一化，只打印计数与「定不了档」的样本。
//!
//! 目的不是验收，而是暴露口径缺口：哪类原文最常见地定不了档。用法：
//! `cargo run -q -p ictwb-normalize --offline --example normalize_stats -- .local/spec-dump`

use ictwb_fetch::{parse_table, Table};
use ictwb_normalize::{poe_standards, port_speed_tier, watts};
use std::path::PathBuf;

fn main() {
    let dir = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| ".local/spec-dump".into()));
    let mut files = 0usize;
    let mut rows_total = 0usize;
    let mut speed_rows = 0usize;
    let mut speed_ok = 0usize;
    let mut speed_miss: Vec<String> = Vec::new();
    let mut value_hits = 0usize;
    let mut poe_rows = 0usize;
    let mut poe_definite = 0usize;
    let mut poe_set_unknown = 0usize;
    let mut poe_bt_only = 0usize;
    let mut poe_none = 0usize;
    let mut poe_bt_no_type = 0usize;
    let mut watt_rows = 0usize;
    let mut watt_ok = 0usize;

    let mut entries: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("目录打不开")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    entries.sort();

    for p in entries {
        files += 1;
        let Ok(raw) = std::fs::read_to_string(&p) else { continue };
        let Ok(Table::Params { rows, .. }) = parse_table(&raw) else { continue };
        rows_total += rows.len();
        for r in rows {
            let text = format!("{} {} {}", r.group, r.title, r.value);
            // 速率：只在「像速率」的字段上看，否则会把任意数字都拖进来
            // 分母取两种口径，分开报，别混：
            // ① 标题里带「速率」的字段（字段语义明确）；
            // ② 值本身能被归一化器认出速率的行（值语义）。
            // 反例（实测）：标题写「接口」的行大多是连接器类型（`LC`）或「不支持」；
            // 值里出现字母 `G` 的也可能是光模块型号（`GE-SFP-…`）——都不是速率。
            // 这说明「哪个字段是速率」必须由受控字段表定，不能靠本层猜。
            if r.title.contains("速率") {
                speed_rows += 1;
                match port_speed_tier(&text) {
                    Some(_) => speed_ok += 1,
                    None => {
                        if speed_miss.len() < 5 {
                            speed_miss.push(format!("{} | {} = {}", r.group, r.title, r.value));
                        }
                    }
                }
            }
            if !ictwb_normalize::speeds_gbps(&r.value).is_empty() {
                value_hits += 1;
            }
            if r.value.contains("802.3") || r.value.to_lowercase().contains("poe") {
                poe_rows += 1;
                let set = poe_standards(&r.value);
                // bt 未写 Type 的行单独计数：这是「不敢定档」，与「没有标准」不是一回事。
                // N-105-3：四桶分开数，别再报含混的「有确定标准」
                if set.bt_unknown {
                    poe_bt_no_type += 1;
                    if set.standards.is_empty() {
                        poe_bt_only += 1;
                    } else {
                        poe_set_unknown += 1;
                    }
                } else if set.standards.is_empty() {
                    poe_none += 1;
                } else {
                    poe_definite += 1;
                }
            }
            if r.value.contains('W') || r.value.contains('瓦') {
                watt_rows += 1;
                if watts(&r.value).is_some() {
                    watt_ok += 1;
                }
            }
        }
    }

    println!("文件 {files}");
    println!("参数行 {rows_total}");
    println!("标题含「速率」的行 {speed_rows}（定档 {speed_ok}，定不了 {}）", speed_rows - speed_ok);
    println!("值里能认出速率的行 {value_hits}（不限标题）");
    for m in &speed_miss {
        println!("  定不了：{m}");
    }
    println!(
        "802.3/PoE 行 {poe_rows}：确定 {poe_definite} / 有集合但 bt 未定档 {poe_set_unknown} / 只有 bt 未定档 {poe_bt_only} / 无标准 {poe_none}（bt 未写 Type 合计 {poe_bt_no_type}）"
    );
    println!("功率类行 {watt_rows}（解析出数值 {watt_ok}）");
}
