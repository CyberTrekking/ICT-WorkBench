//! 自然语言规则入库（原型「规则与案例」页；D-437 解析 / D-441 持久化）。
//!
//! 一条规则要做三件事才允许进库，顺序不能换：
//!   ① 解析——解析不了就不入库，把认不出的词说出来（D-415 不猜）；
//!   ② 查冲突——与库内已有规则「条件完全相同但偏好不同」时**不入库**，
//!      把冲突的那条摆出来让用户裁决（用户口径：有冲突提示、无冲突才入库）；
//!   ③ 入库——存的是解析后的结构化条件，不是原话。
//!
//! 用法：
//!   load_rule --text "别墅场景优先用 MODEL-0620" [--id R-101]
//!   load_rule --rows .local/rules.csv        # 表头 rule_id,text
//!   load_rule --list                          # 只列库内现有规则

use std::path::PathBuf;

use ictwb_db::Db;
use ictwb_match::prefer::Preference;
use ictwb_match::rule_text::{self, Known};

fn arg(flag: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
}

fn flag_on(flag: &str) -> bool {
    std::env::args().any(|a| a == flag)
}

/// 库内现有规则 → `Preference`（供冲突比对）
fn load_existing(conn: &rusqlite::Connection) -> Vec<Preference> {
    let mut stmt = conn
        .prepare("SELECT rule_id, when_json, prefer FROM rule WHERE enabled = 1 AND status = 'active'")
        .expect("读 rule");
    let rows: Vec<(String, String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .expect("query")
        .filter_map(Result::ok)
        .collect();
    rows.into_iter()
        .map(|(id, when_json, prefer)| {
            let when: Vec<(String, Vec<String>)> = serde_json::from_str(&when_json).unwrap_or_default();
            Preference { rule_id: id, when, prefer }
        })
        .collect()
}

fn main() {
    let db_path = arg("--db").unwrap_or_else(|| ".local/ictwb.db".into());
    let registry =
        ictwb_registry::Registry::load(PathBuf::from("core/registry/slot-registry.yaml"))
            .expect("槽位登记表必须可读");
    let db = Db::open(&db_path, &registry.to_schema()).expect("开库失败");
    let conn = db.connection();

    if flag_on("--list") {
        let mut stmt = conn
            .prepare("SELECT rule_id, text, prefer, status FROM rule ORDER BY rule_id")
            .expect("读 rule");
        let n = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })
            .expect("query")
            .filter_map(Result::ok)
            .collect::<Vec<_>>();
        println!("库内规则 {} 条", n.len());
        for (id, text, prefer, status) in n {
            println!("  {id} [{status}] {text} → 优先 {}", ictwb_match::prefer::display_prefer(&prefer));
        }
        return;
    }

    // 待入库清单：(id, 原话)
    let mut incoming: Vec<(String, String)> = Vec::new();
    if let Some(t) = arg("--text") {
        let id = arg("--id").unwrap_or_else(|| format!("R-{}", now_stamp()));
        incoming.push((id, t));
    } else if let Some(path) = arg("--rows") {
        let text = std::fs::read_to_string(&path).expect("规则行文件读不到");
        for (i, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || (i == 0 && line.starts_with("rule_id")) {
                continue;
            }
            let mut it = line.splitn(2, ',');
            let id = it.next().unwrap_or("").trim().to_string();
            let body = it.next().unwrap_or("").trim().to_string();
            if !id.is_empty() && !body.is_empty() {
                incoming.push((id, body));
            }
        }
    } else {
        eprintln!("用法：load_rule --text \"...\" [--id R-xxx] | --rows x.csv | --list");
        std::process::exit(2);
    }
    if incoming.is_empty() {
        eprintln!("没有可入库的规则");
        std::process::exit(2);
    }

    // 型号与槽位口径都从库里取，不从需求里猜
    let models: Vec<String> = {
        let mut stmt = conn.prepare("SELECT sku_id FROM sku").expect("读 sku");
        stmt.query_map([], |r| r.get::<_, String>(0))
            .expect("query")
            .filter_map(Result::ok)
            .collect()
    };
    let slots: Vec<String> = registry.slots.iter().map(|s| s.id.clone()).collect();
    let known = Known { slots: &slots, models: &models };

    let mut existing = load_existing(&conn);
    let mut accepted = 0usize;
    let mut rejected = 0usize;
    let tx = conn.unchecked_transaction().expect("事务");
    for (id, text) in &incoming {
        let p = match rule_text::parse(text, &known) {
            Ok(p) => p,
            Err(e) => {
                println!("✗ {id} 未入库：{} —— {}", e.message(), text);
                rejected += 1;
                continue;
            }
        };
        if let Some((other, model)) = rule_text::conflict(&p, &existing) {
            // 冲突时不入库，也不替用户选。用户要的是「提示冲突」
            println!(
                "✗ {id} 未入库：与库内 {other} 条件相同但偏好不同（它要 {}，这条要 {}）——请先裁决",
                ictwb_match::prefer::display_prefer(&model),
                ictwb_match::prefer::display_prefer(&p.prefer)
            );
            rejected += 1;
            continue;
        }
        let when_json = serde_json::to_string(&p.when).expect("序列化条件");
        tx.execute(
            "INSERT INTO rule (rule_id, text, when_json, prefer, enabled, status, version, created_at)
             VALUES (?1,?2,?3,?4,1,'active',1,datetime('now'))
             ON CONFLICT (rule_id) DO UPDATE SET
               text=excluded.text, when_json=excluded.when_json, prefer=excluded.prefer,
               enabled=1, status='active', version=rule.version+1",
            rusqlite::params![id, text, when_json, p.prefer],
        )
        .expect("写 rule");
        println!("✓ {id} 入库：{} → 优先 {}", text, ictwb_match::prefer::display_prefer(&p.prefer));
        existing.push(Preference { rule_id: id.clone(), when: p.when, prefer: p.prefer });
        accepted += 1;
    }
    tx.commit().expect("提交");

    println!("入库 {accepted} 条 / 拒绝 {rejected} 条");
    if rejected > 0 {
        std::process::exit(1); // 有被拒的规则就红，别让半截规则集看起来完整
    }
}

fn now_stamp() -> String {
    // 不引 chrono（R-14）；规则 id 只要在本机内不撞即可
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    d.to_string()
}
