//! 把替代表初稿写进 `substitution_graph`（D-440）。
//!
//! 输入 `.local/substitution-rows.csv`（`scripts/gen_substitution.py` 产出，
//! 口径照抄人工核对表，不在这里另判一次）。
//!
//! **只搬运，不判定**：`to_model` 在不在这份报价单里由这里报告，但不替用户决定去留——
//! 替代目标可能是本次没采购的型号，那是有信息量的事实，不是错误。
//!
//! 重复执行按 `(from_model, to_model)` 覆盖，不清空别的来源（友商映射将来另填）。

use std::path::PathBuf;

use ictwb_db::Db;

fn arg(flag: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
}

/// 极简 CSV：本文件只有一列带中文标点，没有内嵌逗号/换行，够用。
fn parse_csv(text: &str) -> Vec<Vec<String>> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.split(',').map(|c| c.trim().to_string()).collect())
        .collect()
}

fn main() {
    let db_path = arg("--db").unwrap_or_else(|| ".local/ictwb.db".into());
    let rows_path = arg("--rows").unwrap_or_else(|| ".local/substitution-rows.csv".into());
    let registry =
        ictwb_registry::Registry::load(PathBuf::from("core/registry/slot-registry.yaml"))
            .expect("槽位登记表必须可读");
    let db = Db::open(&db_path, &registry.to_schema()).expect("开库失败");
    let conn = db.connection();

    let text = std::fs::read_to_string(&rows_path).expect("替代行文件读不到");
    let rows = parse_csv(&text);
    if rows.len() < 2 {
        eprintln!("没有数据行：{rows_path}");
        std::process::exit(2);
    }
    let head = &rows[0];
    let idx = |name: &str| head.iter().position(|h| h == name).unwrap_or_else(|| panic!("缺列 {name}"));
    let (c_from, c_to, c_rel, c_scope, c_note, c_conf, c_src, c_rev) = (
        idx("from_model"),
        idx("to_model"),
        idx("relation"),
        idx("scope"),
        idx("note"),
        idx("confidence"),
        idx("source"),
        idx("reviewed"),
    );

    let known: Vec<String> = {
        let mut stmt = conn.prepare("SELECT sku_id FROM sku").expect("读 sku");
        stmt.query_map([], |r| r.get::<_, String>(0))
            .expect("query")
            .filter_map(Result::ok)
            .collect()
    };
    let has = |m: &str| known.iter().any(|k| k.eq_ignore_ascii_case(m));

    // (from,to) → 已见过的 scope 集合，用来发现「同一对判读不一致」
    let mut seen: std::collections::BTreeMap<(String, String), Vec<String>> =
        std::collections::BTreeMap::new();
    let mut conflicts = 0usize;
    let tx = conn.unchecked_transaction().expect("事务");
    let mut n = 0usize;
    let mut miss_from = Vec::new();
    let mut miss_to = Vec::new();
    for r in &rows[1..] {
        let get = |i: usize| r.get(i).cloned().unwrap_or_default();
        if get(c_from).is_empty() || get(c_to).is_empty() {
            continue;
        }
        if !has(&get(c_from)) {
            miss_from.push(get(c_from));
        }
        if !has(&get(c_to)) {
            miss_to.push(get(c_to));
        }
        let conf: f64 = get(c_conf).parse().unwrap_or(0.0);
        // 同一对型号在不同需求下可能判读不同（需求要 8 口时换 16 口不等价，需求本来就要
        // 16 口时就等价）。表主键只有 (from,to)，容纳不下这个差别，于是**冲突取保守**：
        // 只要有任一条判「否」，就不自动换、只提示。宁可让用户多点一下，不可替他决定。
        let conflicting = seen_conflict(&seen, &get(c_from), &get(c_to), &get(c_scope));
        let scope = if conflicting { "ask".to_string() } else { get(c_scope) };
        let note = if conflicting {
            format!("{}（同一对型号在另一条需求里判为不可等价，此处不自动替换）", get(c_note))
        } else {
            get(c_note)
        };
        tx.execute(
            "INSERT INTO substitution_graph
               (from_model, to_model, relation, scope, note, confidence, source, reviewed, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8, datetime('now'))
             ON CONFLICT (from_model, to_model) DO UPDATE SET
               relation=excluded.relation,
               -- 保守合并：已落库的 ask 不被后来的 auto 降级
               scope=CASE WHEN substitution_graph.scope='ask' THEN 'ask' ELSE excluded.scope END,
               note=excluded.note,
               confidence=excluded.confidence, source=excluded.source, reviewed=excluded.reviewed",
            rusqlite::params![
                get(c_from),
                get(c_to),
                get(c_rel),
                scope,
                note,
                conf,
                get(c_src),
                get(c_rev) == "1",
            ],
        )
        .expect("写 substitution_graph");
        seen.entry((get(c_from), get(c_to)))
            .or_default()
            .push(get(c_scope));
        if conflicting {
            conflicts += 1;
        }
        n += 1;
    }
    tx.commit().expect("提交");

    fn seen_conflict(
        seen: &std::collections::BTreeMap<(String, String), Vec<String>>,
        from: &str,
        to: &str,
        scope: &str,
    ) -> bool {
        seen.get(&(from.to_string(), to.to_string()))
            .map(|v| v.iter().any(|x| x != scope))
            .unwrap_or(false)
    }

    let auto: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM substitution_graph WHERE scope='auto'",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    println!("写入 {n} 条替代关系（其中直接替换 {auto} 条）");
    // 降级数按「CSV 说 auto、库里变 ask」的差集算，比过程中计次准（同一条重复出现只算一次）
    let want_auto: usize = rows[1..]
        .iter()
        .filter(|r| r.get(c_scope).map(|x| x == "auto").unwrap_or(false))
        .map(|r| (r[c_from].clone(), r[c_to].clone()))
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    let got_auto = auto as usize;
    let _ = conflicts;
    if want_auto > got_auto {
        println!(
            "**{} 对型号判读不一致**（初稿说可自动换，另一条需求说不等价），已按保守口径降为「只提示不自动换」",
            want_auto - got_auto
        );
    }
    // 「原型号不在本库」很常见：友商型号、停产型号本来就不该在报价单里。
    // 「替代目标不在本库」才是要看的——那条替代落不了地。
    if !miss_to.is_empty() {
        println!("**替代目标不在本库 {} 个**（这条替代落地不了）：", miss_to.len());
        for m in miss_to.iter().take(15) {
            println!("   - {m}");
        }
    }
    if !miss_from.is_empty() {
        println!("原型号不在本库 {} 个（友商/停产型号属正常）", miss_from.len());
    }
}
