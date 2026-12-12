//! 把官网 dump 里的参数按 `config/slot-field-map.json` 折算成**槽位值**，写进本地库。
//!
//! 这是 D-420 的最后一公里：规则层早就有了，但库里 `sku_param` 一直是 0 行——
//! 引擎再聪明也没数可读。这个 bin 只做一件事：跑规则、算值、落库，不做判定。
//!
//! 为什么不写成 Python 脚本：匹配语义（先排除再包含）与归一化（速率档位、PoE 瓦数）
//! 只在 core 实现一次（R-01 / 3.2）。脚本里再写一遍就是第二份真相，必然漂移。
//!
//! 用法：
//! ```text
//! cargo run -p ictwb-ingest --bin import_spec_dump -- \
//!   --db .local/ictwb.db --dump .local/spec-dump --report .local/spec-import-report.json
//! ```
//!
//! `--complete --expect N`：人工声明「这批 dump 抓全了，共 N 个型号」。
//! 补参队列判「官网没有」只认全量批次：`<dump>/manifest.json` 的 `{"complete": true}`（且无失败标记），
//! 或本开关（且无失败标记 + 实际 `.json` 条数与 N 一致）。不声明/对不上时，批次里缺席的型号
//! 只算「这次没抓到」（`not_fetched`），按次日/第三日重试。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use ictwb_db::upsert_param;
use ictwb_spec_job::schedule::{self, AttemptResult};
use ictwb_spec_job::FailReason;
use rusqlite;
use ictwb_match::slot_map::{SlotFieldMap, SlotRule};
use ictwb_normalize::{poe_standards, speeds_gbps, watts, PoeStandard};
use ictwb_registry::Registry;
use ictwb_schema::{Grade, SkuParam};
use serde_json::Value;

const REGISTRY: &str = "core/registry/slot-registry.yaml";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut db = PathBuf::from(".local/ictwb.db");
    let mut dump = PathBuf::from(".local/spec-dump");
    let mut report: Option<PathBuf> = None;
    // 人工声明「这批 dump 是全量」。没有 manifest 时，这是唯一能让「官网没有」这条路走通的开关：
    // 本仓没有 dump 的生产方（抓取脚本在仓外），所以不能指望它一定写 manifest.json。
    let mut assume_complete = false;
    // `--complete` 必须带这个数：把「声明全量」变成「声明 + 对账」，否则一批只抓一半
    // 也会被当成全量（review 372 P3-1）。
    let mut expect_count: Option<usize> = None;
    // 显式人工覆盖：撞上证据闸门但确认「这批就是该认的」，必须写原因，默认不启用。
    let mut accept_batch: Option<String> = None;
    // 应抓名单（review 393 遗留的 P3 残余）：`--expect N` 只对总数，管不了「该抓的那几个在不在」。
    // 一批 337 个型号、声明抓了 337 个，但客户点名的那台缺席，数量对账照样过。
    let mut expect_models: Option<PathBuf> = None;

    let mut mark_only = false;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--db" => { db = PathBuf::from(&args[i + 1]); i += 2; }
            "--dump" => { dump = PathBuf::from(&args[i + 1]); i += 2; }
            "--report" => { report = Some(PathBuf::from(&args[i + 1])); i += 2; }
            "--complete" => { assume_complete = true; i += 1; }
            "--expect" => {
                expect_count = Some(args[i + 1].parse::<usize>()?);
                i += 2;
            }
            "--accept-batch" => {
                accept_batch = Some(args[i + 1].clone());
                i += 2;
            }
            // 只登记旧口径遗留行：不写参数、不记账、不动补参队列。
            // 给已经跑过导入、但旧口径行还留在能力面上的库补一次登记（round 421）。
            "--mark-stale-only" => { mark_only = true; i += 1; }
            "--expect-models" => {
                expect_models = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            other => return Err(format!("未知参数 {other}").into()),
        }
    }

    let reg = Registry::load(REGISTRY)?.to_schema();
    let map = SlotFieldMap::builtin()?;

    // Db::open 会做 configure → migrate → 启动自检（含参数不变量），比裸 Connection 安全
    let handle = ictwb_db::Db::open(&db, &reg)?;
    let conn = handle.connection();

    let skus: BTreeSet<String> = {
        let mut st = conn.prepare("SELECT sku_id FROM sku")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<_, _>>()?
    };

    let (items, evidence) = load_dump(&dump)?;
    let models: BTreeSet<String> = items.keys().cloned().collect();
    // 精确匹配之上再加一层**归一匹配**：dump 文件名把型号里的 `/` 落成 `_`
    // （`...-10GT_1SFP-P` vs 报价单 `...-10GT/1SFP-P`），精确比对上就整份跳过，
    // 5 个能报价、能被选的机型因此零参数（round 349 review 348 复核确认）。
    // 只在**唯一候选**时接受；多义一律不猜、列出来等人定，宁缺毋滥。
    let (matched, ambiguous, unmatched) = map_dump_models(&models, &skus);

    // 应抓名单对账：名单里点名要的型号，这批 dump 里没有 → **本批不许按全量处理**。
    //
    // 为什么降级而不是报错退出：缺席的型号此时还什么都没写，退回 `not_fetched` 会按
    // 次日/第三日重试，是能自愈的路；直接退出会把「这批其余 300 多个型号」也一起挡在门外。
    // 为什么降级而不是判「官网没有」：名单说的是「我点了名要它」，不是「官网一定有它」。
    // round 418（P3-398-2）：护栏必须按**人写的那一行**判，不能按降级后的值判。
    // 原来先降级（清空 expect_count）再校验，`--expect 5` 单给 + 名单缺型号 → 护栏看到 None，
    // 于是「--expect 必须配 --complete」被绕过、误用还 exit 0。
    let requested_complete = assume_complete;
    let requested_expect = expect_count;
    let mut expect_models_missing: Vec<String> = Vec::new();
    if let Some(path) = &expect_models {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("--expect-models 读不到 {}：{e}", path.display()))?;
        let want = ictwb_ingest::parse_expect_models(&text);
        if want.is_empty() {
            return Err("--expect-models 文件里没有任何型号：这份声明没有对象，不能当成「抓全了」".into());
        }
        let got: BTreeSet<String> = matched.iter().map(|(_, sid)| sid.clone()).collect();
        expect_models_missing = ictwb_ingest::missing_expect_models(&want, &got);
        if !expect_models_missing.is_empty() {
            eprintln!(
                "补参队列：应抓名单缺 {} 个（{}），本批**不按全量**处理",
                expect_models_missing.len(),
                expect_models_missing.join(", ")
            );
            if assume_complete || expect_count.is_some() {
                eprintln!("  注：--complete/--expect 被这条压过——名单里点名的型号还没到，数量对得上也不算全量");
                assume_complete = false;
                expect_count = None;
            }
        }
    }

    let mut written = 0usize;
    // D-587：每个 sku 这次到底写进去几条参数——补参队列判「成功 / 没参数」只看这个数，
    // 不看全局 written（全局数会被别的型号带高）。
    let mut written_by_sku: BTreeMap<String, usize> = BTreeMap::new();
    let mut skipped_no_value: BTreeMap<String, usize> = BTreeMap::new();
    let mut stale_rows: Vec<String> = Vec::new();
    let mut unregistered: BTreeMap<String, usize> = BTreeMap::new();
    let mut per_slot: BTreeMap<String, usize> = BTreeMap::new();
    let mut failed: Vec<String> = Vec::new();

    for (model, sku_id) in &matched {
        // 写库键用**报价单 sku_id**，不是 dump 文件名——否则归一匹配出来的行挂在
        // 一个库里不存在的键上，引擎永远读不到（等于白导）。
        let (rows, fetched_at, src_url) = &items[model];
        for rule in &map.slots {
            let Some((raw, norm)) = evaluate(rule, rows) else {
                *skipped_no_value.entry(rule.slot.clone()).or_default() += 1;
                // 以前把指向文字解析成了数字并入库（型号名里的数字），重跑时该行会因
                // 「本次取不到值」被跳过而永久留着脏值。只在原文确实是指向文字时删，
                // 不做「没值就删」——那会把官网真没写的老数据一起清掉。
                let _ = conn.execute(
                    "DELETE FROM sku_param WHERE sku_model=?1 AND slot_id=?2 \
                     AND (param_value_raw LIKE '%参考整机%' OR param_value_raw LIKE '%参考机箱%' \
                       OR param_value_raw LIKE '%见整机%' OR param_value_raw LIKE '%详见%')",
                    rusqlite::params![sku_id, rule.slot],
                );
                // round 413：本次按当前规则取不到值，但库里这条槽位还有官方行——
                // 说明是旧规则留下的（典型：D-528 改了口径，「总光口数」不再算千兆光口，
                // 而老库那 175 行里就有 49 行是这么来的）。**不删**（删库是人拍板的事），
                // 但必须报出来：不然「重导一遍少 49 行」永远没人知道差在哪。
                let stale: i64 = conn
                    .query_row(
                        "SELECT count(*) FROM sku_param WHERE sku_model=?1 AND slot_id=?2 \
                         AND source_type='official_field' AND manual_entry=0",
                        rusqlite::params![sku_id, rule.slot],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                if stale > 0 {
                    // 登记进 `param_stale`：引擎取参时排除，行本身不删（round 421，收 P2-413-1）
                    let _ = conn.execute(
                        "INSERT INTO param_stale (sku_model, slot_id, detected_at, reason) \
                         VALUES (?1, ?2, ?3, ?4) \
                         ON CONFLICT (sku_model, slot_id) DO UPDATE SET \
                             detected_at=excluded.detected_at, reason=excluded.reason",
                        rusqlite::params![
                            sku_id,
                            rule.slot,
                            fetched_at,
                            "旧口径遗留：当前规则已取不到值（D-528 等口径变更后未清）"
                        ],
                    );
                    stale_rows.push(format!("{}/{}", sku_id, rule.slot));
                }
                continue;
            };
            // `uplink_speed` 按 C-107-2 仍未落槽位编号（`slot_unregistered`），不是缺陷、
            // 也不在这里补登记——补编号属口径变更，须走 D-117 + 用户确认。
            // （`poe_port_w` 已于 D-507 落编号，这里能正常取到 version=1。）
            let Some(version) = reg.version_of(&rule.slot) else {
                *unregistered.entry(rule.slot.clone()).or_default() += 1;
                continue;
            };
            let p = SkuParam {
                sku_model: sku_id.clone(),
                slot_id: Some(rule.slot.clone()),
                normalization_target_version: Some(version),
                param_value_raw: Some(raw),
                norm_value: Some(norm),
                source_url: src_url.clone(),
                source_type: "official_field".into(),
                fetched_at: Some(fetched_at.clone()),
                verified: true,
                manual_entry: false,
                evidence_grade: Grade::E1,
                source_count: 1,
                source_domains: Vec::new(),
            };
            if mark_only {
                continue;
            }
            match upsert_param(&conn, &p, &reg) {
                Ok(()) => {
                    // 反向清理：这个 (型号, 槽位) 已经有新值了，旧口径的登记必须撤掉，
                    // 否则一条过期的登记会把刚写进来的真值也挡在能力面之外（round 421）。
                    let _ = conn.execute(
                        "DELETE FROM param_stale WHERE sku_model = ?1 AND slot_id = ?2",
                        rusqlite::params![sku_id, rule.slot],
                    );
                    written += 1;
                    *written_by_sku.entry(sku_id.clone()).or_default() += 1;
                    *per_slot.entry(rule.slot.clone()).or_default() += 1;
                }
                Err(e) => failed.push(format!("{model}/{}: {e}", rule.slot)),
            }
        }
    }

    if mark_only {
        eprintln!(
            "--mark-stale-only：只登记旧口径遗留 {} 行，不写参数、不记账、不动补参队列",
            stale_rows.len()
        );
        return Ok(());
    }

    // D-587：把这次跑的结果记回补参队列。
    //
    // 只处理**到期**的型号（`at_startup`）：没到期的行不许因为「这次刚好导了 dump」就提前跑，
    // 否则次日/第三日的间隔形同虚设。三类终局对应三种原因：
    //   ① 写进了参数            → 成功，出队；
    //   ② 型号在 dump 里、但一条没写 → `params_empty`（确定性失败，直接转人工）；
    //   ③ 型号压根不在 dump 里      → `not_found`（确定性失败，直接转人工）。
    // 超时/限流这类「这次没抓到」不在这条通路上出现（dump 是离线抓取产物），
    // 真要重试三天的是抓取层，不是这里——所以本工具写下的一定是确定性结论，
    // 与用户 2026-12-12 拍板「按原因分开」一致。
    let today = ictwb_spec_job::schedule::today(conn)?;
    let due_skus = ictwb_spec_job::schedule::at_startup(conn, &today)?;
    // 这批 dump 有没有声明「全量抓过」：没有声明就**不许**把缺席判成「官网没有」
    if requested_expect.is_some() && !requested_complete {
        return Err("--expect 只在 --complete 下有意义，单独给会被静默忽略，所以这里直接拒".into());
    }
    if accept_batch.is_some() && (requested_complete || requested_expect.is_some()) {
        return Err("--accept-batch 与 --complete/--expect 不能混用：前者是「明知形状不对但认这批」，\
                    后者是「声明这批抓全了」，混在一起会让人分不清是谁说的全量"
            .into());
    }
    // 传「真正解析出的型号数」而不是文件数：拦截页也会落成 `<型号>.json`，按文件数算等于没抓也算抓到。
    // 传证据而不是一个数：文件数、识别成功数、有参数数必须分开（review 377 P2-1——
    // 只看「有一个型号」会放过「2 个真型号 + 3 个拦截页」）。
    let batch = ictwb_ingest::evaluate_dump_batch_with_override(
        &dump,
        assume_complete,
        expect_count,
        &evidence,
        accept_batch.as_deref(),
    );
    let batch_complete = batch.complete;
    if let Some(why) = &batch.reason {
        if batch.complete {
            // 覆盖是「明知有形状问题还认」，必须喊出来：日志、报告、stderr 三处都能查到。
            eprintln!("补参队列：**人工覆盖放行** —— {why}");
        } else {
            eprintln!("补参队列：本批**不按全量**处理 —— {why}");
        }
    }
    let matched_ids: BTreeSet<String> = matched.iter().map(|(_, sid)| sid.clone()).collect();
    let mut queue_report = serde_json::Map::new();
    // 批次账的四个去向（review 382/383：`due = written + params_empty + not_found + not_fetched`）。
    // 每个到期行必然落到且只落到四者之一，所以这四个数由同一个循环数出来，不是事后另算一遍。
    let mut due_written = 0u32;
    let mut due_params_empty = 0u32;
    let mut due_not_found = 0u32;
    let mut due_not_fetched = 0u32;
    for sku in &due_skus {
        let (result, why) = if written_by_sku.get(sku).copied().unwrap_or(0) > 0 {
            (AttemptResult::ParamsWritten, None)
        } else if matched_ids.contains(sku) {
            (
                AttemptResult::Failed(FailReason::ParamsEmpty),
                Some("这批 dump 里有这个型号，但一条参数都没取到"),
            )
        } else if batch_complete {
            // 备注要按「谁说的全量」分开：人工覆盖批次写「声明了全量」会让下一个人以为机器说的
            // （review 380 nit）。
            let why = if batch.source == "override" {
                "这批 dump 经**人工覆盖**认成全量（原因见报告 dump_batch_complete_reason），仍没有这个型号 → 按「官网没有」转人工"
            } else {
                "这批 dump 声明了全量，仍没有这个型号 → 按「官网没有」转人工"
            };
            (AttemptResult::Failed(FailReason::NotFound), Some(why))
        } else {
            // 没有全量声明：缺席只说明「这批没抓到」，不能判成官网没有
            // （用户 2026-12-12 拍板）。用 `not_fetched` 而不是借 `timeout`：
            // 这次根本没发请求，写成超时会把排查的人引去查网络。
            (
                AttemptResult::Failed(FailReason::NotFetched),
                Some("这批 dump 未声明全量，型号缺席按「这次没抓到」处理，按次日/第三日重试"),
            )
        };
        match result {
            AttemptResult::ParamsWritten => due_written += 1,
            AttemptResult::Failed(FailReason::ParamsEmpty) => due_params_empty += 1,
            AttemptResult::Failed(FailReason::NotFound) => due_not_found += 1,
            AttemptResult::Failed(FailReason::NotFetched) => due_not_fetched += 1,
            // 其余失败原因走不到这条通路上（dump 是离线产物，没有超时/限流）；
            // 万一真出现，**不许**默默算进别的桶——那会让四个数之和对不上 due，
            // 下面写账时的不变量检查会炸，这里先把话说清。
            other => {
                return Err(format!(
                    "到期型号 {sku} 落到了本通路不该出现的结论 {other:?}：\
                     批次账只有四个去向，多一个就会被静默吞掉，所以直接报错"
                )
                .into())
            }
        }
        let item = ictwb_spec_job::schedule::record_with_note(conn, sku, &today, result, why)?;
        queue_report.insert(
            sku.clone(),
            serde_json::json!({
                "state": item.state,
                "fail_reason": item.fail_reason,
                "attempts": item.attempts,
                "due_on": item.due_on,
            }),
        );
    }

    // 一次算、两处落（review 383 §3②）：库表是账，`--report` 是给当次值班的人看的快照。
    // 两者用**同一份**结构体渲染，任何一处再单独统计都会让两边早晚打架。
    let recorded_at: String = conn.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| r.get(0))?;
    let audit = ictwb_spec_job::batch_audit::BatchAuditRecord {
        // `batch_id` 直接用 `recorded_at`：早先拼「本地日-UTC 时刻」会让 0–8 点写的账
        // 出现同 id 两个日期（2026-12-13-2026-12-12T…），值班的人以为 id 拼错
        // （review 385 §3③）。毫秒已足够唯一，真撞上由主键拒，符合 append-only。
        batch_id: recorded_at.clone(),
        recorded_at: recorded_at.clone(),
        dump_dir: dump.display().to_string(),
        files: evidence.files as u32,
        understood: evidence.understood as u32,
        models: evidence.models as u32,
        // 被拒的批次写 `none` 字符串，不写 NULL（「被拒」是已知状态；NULL 表示不知道）
        source: if batch_complete { batch.source.to_string() } else { "none".to_string() },
        reason: batch.reason.clone(),
        due: due_skus.len() as u32,
        written: due_written,
        params_empty: due_params_empty,
        not_found: due_not_found,
        not_fetched: due_not_fetched,
    };
    ictwb_spec_job::batch_audit::append(conn, &audit)?;

    let summary = serde_json::json!({
        "dump_models": models.len(),
        "db_skus": skus.len(),
        "matched_models": matched.len(),
        "matched_by_normalization": matched
            .iter()
            .filter(|(m, sid)| m != sid)
            .map(|(m, sid)| serde_json::json!({"dump": m, "sku": sid}))
            .collect::<Vec<_>>(),
        "ambiguous_dump_models": ambiguous
            .iter()
            .map(|(m, c)| serde_json::json!({"dump": m, "candidates": c}))
            .collect::<Vec<_>>(),
        "unmatched_dump_models": unmatched.len(),
        "unmatched_names": unmatched,
        "params_written": written,
        "per_slot_models": per_slot,
        "no_value_models": skipped_no_value,
        // round 413：「库里这槽位还有官方行，但按当前规则取不到值」——旧口径遗留，不是本次写入
        "stale_param_rows": stale_rows.len(),
        "stale_param_samples": stale_rows.iter().take(10).cloned().collect::<Vec<_>>(),
        "slot_not_registered": unregistered,
        "failed": failed,
        "spec_job": {
            "today": today,
            "dump_batch_complete": batch_complete,
            "dump_batch_complete_source": batch.source,
            "dump_batch_complete_reason": batch.reason,
            "dump_batch_expect": expect_count,
            "dump_expect_models_missing": expect_models_missing,
            "due": due_skus.len(),
            "processed": queue_report,
        },
        // 与库表 `batch_audit` 那一行同源（同一份 `audit`），单测逐字段比对。
        "batch_audit": {
            "batch_id": audit.batch_id,
            "recorded_at": audit.recorded_at,
            "dump_dir": audit.dump_dir,
            "files": audit.files,
            "understood": audit.understood,
            "models": audit.models,
            "source": audit.source,
            "reason": audit.reason,
            "due": audit.due,
            "written": audit.written,
            "params_empty": audit.params_empty,
            "not_found": audit.not_found,
            "not_fetched": audit.not_fetched,
        },
    });
    if !stale_rows.is_empty() {
        eprintln!(
            "注意：{} 行参数是旧口径留下的、按当前规则已取不到值（样例：{}）。没有删——要清请单独跑清理并留痕。",
            stale_rows.len(),
            stale_rows.iter().take(3).cloned().collect::<Vec<_>>().join(", ")
        );
    }
    println!("{}", serde_json::to_string_pretty(&summary)?);
    if let Some(path) = report {
        std::fs::write(&path, serde_json::to_string_pretty(&summary)?)?;
        eprintln!("报告已写 {}", path.display());
    }
    Ok(())
}

/// 把 dump 文件名对到报价单 `sku_id`：先精确，再宽松键兜底（只在唯一候选时接受）。
///
/// 为什么需要兜底：dump 文件名把型号里的 `/` 落成 `_`，精确比对上就整份跳过——
/// 5 个能报价、能被选的机型因此零参数（review 348 复核确认）。多义一律不猜，
/// 返回候选交给人定，宁缺毋滥。
fn map_dump_models(
    models: &BTreeSet<String>,
    skus: &BTreeSet<String>,
) -> (Vec<(String, String)>, Vec<(String, Vec<String>)>, Vec<String>) {
    let mut matched: Vec<(String, String)> = Vec::new();
    let mut unmatched: Vec<String> = Vec::new();
    let mut ambiguous: Vec<(String, Vec<String>)> = Vec::new();
    let mut by_norm: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for sku in skus {
        by_norm.entry(norm_key(sku)).or_default().push(sku.clone());
    }
    for model in models {
        if skus.contains(model) {
            matched.push((model.clone(), model.clone()));
            continue;
        }
        match by_norm.get(&norm_key(model)) {
            Some(c) if c.len() == 1 => matched.push((model.clone(), c[0].clone())),
            Some(c) => ambiguous.push((model.clone(), c.clone())),
            None => unmatched.push(model.clone()),
        }
    }
    (matched, ambiguous, unmatched)
}

/// 型号名的「宽松键」：去掉空格与常见分隔符（`/ _ -`）再大写。
///
/// 只用于**精确匹配失败后的兜底**，且只在唯一候选时接受——不同分隔符写法容易被
/// 当成同一型号，一旦多义就必须停下来问人，不许猜（round 349）。
fn norm_key(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, ' ' | '\u{3000}' | '/' | '_' | '-'))
        .flat_map(|c| c.to_uppercase())
        .collect()
}

/// 读整个 dump 目录，按**文件名**归组成库内型号。兼容两种落盘结构：
/// `{"code":0,"data":{"specItems":[...]}}` 与裸数组。
///
/// 为什么键用文件名而不是 `productModel`：文件名是抓取方按**报价单型号**起的，`sku` 表用的
/// 也是报价单型号；而官网 `productModel` 常带厂商前缀（同一台机器两个名字）。按 `productModel`
/// 归组时，带前缀的子件（线卡 / 电源 / 引擎）会与库内型号对不上，整批 dump 落成
/// `unmatched_dump_models` 却没有任何报错——2026-12-09 抓 49 个机框子件时实测踩到。
/// 文件名缺失或明显是错误页（`api-error` 等）时跳过，不猜。
fn load_dump(
    dir: &Path,
) -> Result<
    (
        BTreeMap<String, (Vec<Value>, String, Option<String>)>,
        ictwb_ingest::BatchEvidence,
    ),
    Box<dyn std::error::Error>,
> {
    // 每个型号带上落盘时刻：`fetched_at` 的全部意义就是「这条是上周的还是去年的」（D-404），
    // 写死一个常量等于把这个能力废掉。用 dump 文件 mtime 作抓取时刻。
    let mut out: BTreeMap<String, (Vec<Value>, String, Option<String>)> = BTreeMap::new();
    let mut evidence = ictwb_ingest::BatchEvidence::default();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        // 只读文件：名字以 `.json` 结尾的目录会让 read_to_string 直接 IsADirectory 崩，
        // 且崩溃点在校验之后，等于「判定认了、进程却死了」（review 374 nit）。
        if !std::fs::metadata(&path).map(|m| m.is_file()).unwrap_or(false) {
            continue;
        }
        // manifest 是声明不是型号，既不解析也不参与计数。
        if path.file_name().is_some_and(|n| n == "manifest.json") {
            continue;
        }
        evidence.files += 1;
        let mtime = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .map(rfc3339_utc)
            .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_string());
        let text = std::fs::read_to_string(&path)?;
        let v: Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(_) => {
                // 解析失败不静默改判，只是不参与；但要记下文件名，拒的时候能点名。
                evidence
                    .unrecognized
                    .push(path.file_name().unwrap_or_default().to_string_lossy().to_string());
                continue;
            }
        };
        // 「被识别成型号响应」：顶层数组，或带 `data.specItems` 数组。空 `specItems` 也算识别成功
        // （型号在、只是没参数），但不算 `models`。
        let items_opt = if v.is_array() {
            Some(v.as_array().cloned().unwrap_or_default())
        } else {
            v.get("data")
                .and_then(|d| d.get("specItems"))
                .and_then(Value::as_array)
                .cloned()
        };
        let Some(items) = items_opt else {
            // 拦截页 / 坏结构：计入 files，不计入 understood，并留名供 reason 点名。
            evidence
                .unrecognized
                .push(path.file_name().unwrap_or_default().to_string_lossy().to_string());
            continue;
        };
        // 顶层数组也要是「对象数组」才算型号响应：`index.json` 写成 `[1,2]` 这种索引，
        // 形状对、内容是数字，不该被当成一个型号（review 378 的 index.json 例子）。
        if !items.iter().all(Value::is_object) {
            evidence
                .unrecognized
                .push(path.file_name().unwrap_or_default().to_string_lossy().to_string());
            continue;
        }
        evidence.understood += 1;
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("").trim();
        if stem.is_empty() || stem == "api-error" || stem == "blocked" {
            continue;
        }
        let key = stem.to_string();
        // 空壳：识别成功，但**一条解析器认得的参数行都没有**——空数组、纯 `{}`、字段改名（`attrName`）
        // 都算。不能用 `items.is_empty()` 判，那等于让「有参数」=「数组非空」（review 380 P3-380-2）。
        if !items.iter().any(ictwb_ingest::is_known_spec_item) {
            evidence
                .shells
                .push(path.file_name().unwrap_or_default().to_string_lossy().to_string());
            continue;
        }
        evidence.models += 1;
        // 抓取时一并落盘的取数地址（`_source.url`）；老 dump 没有这一项就留空，不猜、不拼。
        let src = v
            .get("_source")
            .and_then(|s| s.get("url"))
            .and_then(Value::as_str)
            .map(|u| u.to_string());
        let slot = out
            .entry(key)
            .or_insert_with(|| (Vec::new(), mtime.clone(), src.clone()));
        if slot.2.is_none() {
            slot.2 = src;
        }
        for it in items {
            slot.0.push(it);
        }
    }
    Ok((out, evidence))
}

/// 「参考整机XX」「详见安装手册」这类指向文字：不含本条型号的数值，不能当值解析。
fn is_pointer_text(val: &str) -> bool {
    const MARKS: [&str; 5] = ["参考整机", "参考机箱", "见整机", "详见", "同上"];
    MARKS.iter().any(|m| val.contains(m))
}

/// 规则命中：先判排除、再判包含。顺序不可换（见 `slot_map` 模块注释）。
fn hits(rule: &SlotRule, title: &str) -> bool {
    if rule.exclude.iter().any(|e| title.contains(e)) {
        return false;
    }
    rule.include.iter().any(|i| title.contains(i))
}

/// 一个型号在一个槽位上的取值。返回 `(原值, 归一化值)`；取不到返回 `None`，**不造 0**。
fn evaluate(rule: &SlotRule, rows: &[Value]) -> Option<(String, String)> {
    let mut hits_rows: Vec<(&str, &str)> = rows
        .iter()
        .filter_map(|it| {
            // 键名与闸门共用常量：两处各写各的，字段一改名就变成「闸门说有、这里说没有」。
            let title = it.get(ictwb_ingest::SPEC_ITEM_TITLE_KEY).and_then(Value::as_str)?;
            let val = it.get(ictwb_ingest::SPEC_ITEM_VALUE_KEY).and_then(Value::as_str)?;
            // 子件页常把数值写成指向文字：「整机包转发率 = 参考整机某型号」。
            // 规则里的 `exclude: ["参考"]` 只查标题，查不到这里，于是 `first_int` 从型号名里
            // 抽出 7006 当包转发率（2026-12-09 抓机框子件实测）。指向文字不算值，整行跳过。
            if is_pointer_text(val) {
                return None;
            }
            // D-552：标题同名不同义时靠**值**区分（「上联口」OLT 写 `2 x 10G SFP+ 全光口`，
            // AP 写 `1 x 千兆SC分光口` / `1000Mbps`）。给了 val_include 就必须命中其一。
            if !rule.val_include.is_empty()
                && !rule.val_include.iter().any(|k| val.contains(k.as_str()))
            {
                return None;
            }
            hits(rule, title).then_some((title, val))
        })
        .collect();
    if hits_rows.is_empty() {
        return None;
    }

    // 官网 dump 里同一 `(标题, 值)` 会重复出现（149 个型号共 4162 条，实测 2026-12-09），
    // 而 `aggregate=sum` 会把重复行当成两个分项相加——一台 8 口机器被算成 16 口，
    // 于是 16 口需求错配到 8 口机型上、价格还更低，表面上"更优"。
    // 完全相同的一行不是两个分项，按 (title, val) 去重；不同标题（千兆电口 / 万兆电口）照旧相加。
    let mut seen: std::collections::HashSet<(&str, &str)> = std::collections::HashSet::new();
    hits_rows.retain(|(t, v)| seen.insert((*t, *v)));

    // 有总计字段就只认总计，避免与分项重复相加
    if !rule.prefer.is_empty() {
        let preferred: Vec<(&str, &str)> = hits_rows
            .iter()
            .copied()
            .filter(|(t, _)| rule.prefer.iter().any(|p| *t == p))
            .collect();
        if !preferred.is_empty() {
            hits_rows = preferred;
        }
    }

    let raw = hits_rows
        .iter()
        .map(|(_, v)| *v)
        .collect::<Vec<_>>()
        .join(" | ");

    let norm = if rule.from_standard {
        // 「PoE 受电标准」给的是标准名，换算成 PD 侧功率上限；`bt` 未写 Type 时取已知下界
        poe_pd_watts(&raw)?.to_string()
    } else {
        match rule.value_kind.as_str() {
            "count" => {
                // 「固化业务接口」把几种介质挤在一段话里：
                //   `8个10/100/1000BASE-T接口\n2个1000BASE-X SFP接口`
                // 直接取第一个整数会得到 8（铜口对，光口错），取全加会得到 10（两个都错）。
                // 所以这类标题必须按介质分句抽（见 count_media）。
                if let Some(n) = count_media_ports(rule, &hits_rows) {
                    format!("{}", n as i64)
                } else if rule.aggregate == "max" {
                    // `aggregate=max` 的计数类（整机包转发率）官网会把两档写在一格里：
                    // `8640Mpps/57600Mpps`、`76.8Tbps/336Tbps` 的转发侧同理。
                    // 用 first_int 只读第一档 = 拿「空载/单主控」当整机上限，合格的机箱会被
                    // 判成不够（实测：6 槽机箱被读成 8640Mpps，57600 的需求直接淘汰）。
                    // 取格内最大那个数，对应满配能力；跨格仍取 max。
                    let n = sum_or_max(rule, &hits_rows, |s| max_decimal(s))?;
                    trim_f(n as f32)
                } else if rule.aggregate == "gateway" {
                    // D-555：同一格里的「配套专用网关」那一档。只取括号前那个数，
                    // 取不到就空着——空着才是真话（官网没写这一档）。
                    let n = sum_or_max(rule, &hits_rows, |s| int_before_gateway(s))?;
                    format!("{}", n as i64)
                } else {
                    let n = sum_or_max(rule, &hits_rows, |s| first_int(s))?;
                    format!("{}", n as i64)
                }
            }
            // 「推荐无线关联终端数」这类字段把各频段/各协议的带机量挤在一段文本里
            // （`12(2.4G) / 36(5G) / 48(同时启用)`），首个数字是单频段的最小数，
            // 按它判会**系统性低估**带机量。peak = 取文本里最大的那个数字，
            // 对应「同时启用」那一档，也是厂商标称的整机带机量。
            // D-513：机箱业务接口板槽位数。官网把三类槽写在同一格：
            //   `2个系统电源模块插槽 / 1个主控引擎插槽 / 2个业务接口板插槽`
            // 直接 first_int 会拿到电源槽数（2），对 6 槽机箱正好蒙对、对 3 槽机箱全错。
            // 只认含「业务接口板插槽」的那一句。
            "slot_count" => {
                let n = sum_or_max(rule, &hits_rows, slots_for_board)?;
                format!("{}", n as i64)
            }
            "peak" => {
                let n = sum_or_max(rule, &hits_rows, |s| peak_int(s))?;
                format!("{}", n as i64)
            }
            "watts" => {
                let w = sum_or_max(rule, &hits_rows, watts)?;
                trim_f(w)
            }
            // 容量类（Gbps）：一段文本里可能同时出现「336Gbps」和「1.2Tbps」，
            // 用 first_int 会得到 336 / 1，单位丢失。走 speeds_gbps 统一换成 Gbps 再取最大。
            "rate_gbps" => {
                // 同一格里可能并列两种口径（「758Gbps/7.58Tbps」是同一个机器的两种写法，
                // 而 7.58Tbps≠758Gbps 说明厂商自己也写错），取最大会放大 10 倍。
                // 规矩：**每格取第一个**（主口径写在最前），跨格取最大。
                let mut best: Option<f32> = None;
                for (_, v) in &hits_rows {
                    if let Some(g) = speeds_gbps(v).into_iter().next() {
                        best = Some(best.map_or(g, |m: f32| m.max(g)));
                    }
                }
                // 抽不出就当没值（「不支持」「参考整机XX」这类），不猜
                trim_f(best?)
            }
            "enum" => {
                if rule.aggregate == "max" {
                    // 速率类：取最高档（G 值），解析不出就退回原值
                    let mut best: Option<f32> = None;
                    for (_, v) in &hits_rows {
                        for g in speeds_gbps(v) {
                            best = Some(best.map_or(g, |m: f32| m.max(g)));
                        }
                    }
                    match best {
                        Some(g) => trim_f(g),
                        None => hits_rows[0].1.to_string(),
                    }
                } else {
                    hits_rows[0].1.to_string()
                }
            }
            // 关键字命中（D-543）：「上联口 = 1 x 2.5G SC分光口」这类靠物理介质名定性质的字段，
            // bool 只认「支持/不支持」，认不出「分光」。命中任一关键字即真，全不命中即假；
            // 没有命中行则返回 None（不猜）。
            "has" => {
                if rule.has.is_empty() || hits_rows.is_empty() {
                    return None;
                }
                // D-550：先认否定，再认命中。原来纯子串判定，`has: ["支持"]` 会把
                // 「不支持」也判成真——实测一份新槽位一导就落 291 行「支持」，其中
                // 6 台远端官网明写「不支持」。这与下面 bool 分支踩的是同一个坑，
                // 只是先踩在 bool 上、晚踩在 has 上。
                let hit = hits_rows.iter().any(|(_, v)| {
                    let t = v.trim();
                    if t.starts_with("不支持") || t.starts_with("不") || t == "否" || t == "无" {
                        return false;
                    }
                    rule.has.iter().any(|k| t.contains(k))
                });
                (if hit { "true" } else { "false" }).to_string()
            }
            // 布尔：**先认「不支持」再认「支持」**。
            // 旧写法 `v.contains("支持")` 把「不支持」也判成支持（子串），一直没人发现是因为
            // 产品侧此前没有 bool 槽位。D-477 的 layer3 是第一个，必须先把这处修掉。
            // 取值是数字/「—」这类无信息内容时不据此判否，宁可返回 None 让型号进「证据不足」。
            "bool" => {
                let mut saw_any = false;
                let mut saw_support = false;
                for (_, v) in &hits_rows {
                    let t = v.trim();
                    if t.starts_with("不支持") || t.starts_with("不") || t == "否" || t == "无" {
                        saw_any = true;
                        continue;
                    }
                    if t.contains("支持") || t == "是" || t.starts_with("有") {
                        saw_any = true;
                        saw_support = true;
                    }
                }
                if !saw_any {
                    return None;
                }
                (if saw_support { "true" } else { "false" }).to_string()
            }
            _ => return None,
        }
    };
    Some((raw, norm))
}

/// 「固化业务接口」这类自由文本里的端口计数：按介质分句抽，只数自己这一种。
///
/// 句子里必须先出现介质线索才算数——`5个10/100/1000BASE-T接口` 数铜口，
/// `2个1000BASE-X SFP接口` 数光口；两种线索都没有的句子（如 `1个Console接口`）
/// 直接跳过，否则 Console/USB 会被算成业务口。
fn count_media_ports(rule: &SlotRule, rows: &[(&str, &str)]) -> Option<f64> {
    let fiber = rule.slot.contains("fiber");
    let mut total = 0.0;
    let mut any = false;
    for (title, v) in rows {
        if !(title.contains("业务接口") || title.contains("固化接口")) {
            continue;
        }
        for seg in v.split(['\n', '；', ';', '、', ',', '，']) {
            let Some(n) = int_before_ge(seg) else { continue };
            let up = seg.to_uppercase();
            let is_fiber = up.contains("SFP") || up.contains("BASE-X") || seg.contains("光口");
            let is_console = up.contains("CONSOLE") || up.contains("MGMT") || up.contains("管理口");
            let is_copper = up.contains("BASE-T") || seg.contains("电口") || up.contains("RJ45");
            if is_console {
                continue;
            }
            let hit = if fiber { is_fiber } else { is_copper && !is_fiber };
            if hit {
                total += n as f64;
                any = true;
            }
        }
    }
    any.then_some(total)
}

/// 从「模块插槽」那一格里只抽**业务接口板**的槽位数。
///
/// 同一格里还有电源槽、主控引擎槽、风扇槽，句式固定为「N个XX插槽」。
/// 分句后只认同时含「业务接口板」的那一句；句中带「个」按 `N个` 抽，
/// 不带「个」的写法（`业务接口板插槽：2`）退回该句首个整数。
fn slots_for_board(s: &str) -> Option<f64> {
    for seg in s.split(['\n', '；', ';', '、', ',', '，', '/']) {
        if !(seg.contains("业务接口板") || seg.contains("业务板")) {
            continue;
        }
        if let Some(n) = int_before_ge(seg) {
            return Some(f64::from(n));
        }
        if let Some(n) = first_int(seg) {
            return Some(f64::from(n));
        }
    }
    None
}

/// 取「（配套…）」括号前那个数（D-555）。
///
/// 官网把两档写在同一格：`400（产品自身能力）/ 800（配套专用网关）`。
/// 整机上限槽位取第一个数（自身能力），这个槽位取「配套」那个数。
/// **不能用 max_decimal**：那会把自身能力 400 和配套 800 一起看，然后取到 800——
/// 等于把「加一台网关才行」当成「默认就能带」。
fn int_before_gateway(seg: &str) -> Option<u32> {
    let chars: Vec<char> = seg.chars().collect();
    for (i, _) in seg.match_indices("配套") {
        // 从「配套」往前找到第一个数字串，中间只允许空白 / 全角半角括号 / 冒号
        let mut j = i; // 注意 i 是字节偏移，下面按字符重算
        j = seg[..i].chars().count();
        while j > 0 {
            let c = chars[j - 1];
            if c.is_ascii_digit() {
                break;
            }
            if c.is_whitespace() || c == '（' || c == '(' || c == ':' || c == '：' {
                j -= 1;
                continue;
            }
            j = 0; // 中间夹了别的字（如「不低于」），这处不算
            break;
        }
        if j == 0 {
            continue;
        }
        let mut k = j;
        while k > 0 && chars[k - 1].is_ascii_digit() {
            k -= 1;
        }
        let digits: String = chars[k..j].iter().collect();
        if let Ok(n) = digits.parse::<u32>() {
            return Some(n);
        }
    }
    None
}

/// 取「N个」里的 N。**不能用 first_int**：`10/100/1000BASE-T` 的首个整数是 10。
fn int_before_ge(seg: &str) -> Option<u32> {
    let chars: Vec<char> = seg.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        if *c != '个' {
            continue;
        }
        let mut j = i;
        let mut digits = String::new();
        while j > 0 && chars[j - 1].is_ascii_digit() {
            j -= 1;
            digits.insert(0, chars[j]);
        }
        if let Ok(n) = digits.parse::<u32>() {
            return Some(n);
        }
    }
    None
}

fn sum_or_max<T, F>(rule: &SlotRule, rows: &[(&str, &str)], parse: F) -> Option<f32>
where
    T: Into<f64>,
    F: Fn(&str) -> Option<T>,
{
    let mut acc: Option<f32> = None;
    for (_, v) in rows {
        let Some(x) = parse(v) else { continue };
        let x: f32 = x.into() as f32;
        acc = Some(match (rule.aggregate.as_str(), acc) {
            ("sum", Some(a)) => a + x,
            ("max", Some(a)) => a.max(x),
            _ => x,
        });
    }
    acc
}

/// 带机量字段取「括号前的那个数」里的最大值。
///
/// 官网把各频段/各协议挤成一段：`12（2.4GHz） / 36（5GHz） / 48（2.4GHz和5GHz同时启用）`。
/// 规律是**数字紧跟全角括号**，而协议号（802.11ax）、频宽（160MHz）都不跟括号——
/// 这条规律比「取文本里最大的数」稳，后者会把 802 和 160 当带机量（实测犯过）。
/// 文本里一个括号都没有时（如单值 `20`）退回取最大整数。
/// 取一段文本里**所有完整小数**的最大值，用来读「8640Mpps/57600Mpps」这类双档写法。
///
/// 不能用 `peak_int`：它只认整数、且把 `0.75` 拼成 `075`→75（实测把百兆小交换机
/// 的 0.75Mpps 读成 75Mpps，凭空放大 100 倍）。这里按小数扫描，跨 token 取最大。
fn max_decimal(s: &str) -> Option<f64> {
    let mut best: Option<f64> = None;
    let mut cur = String::new();
    let bytes: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < bytes.len() {
        let ch = bytes[i];
        if ch.is_ascii_digit() {
            cur.push(ch);
            // 紧跟一个小数点时连上
            if i + 1 < bytes.len() && bytes[i + 1] == '.' {
                cur.push('.');
                i += 1;
            }
        } else {
            if let Ok(v) = cur.trim_end_matches('.').parse::<f64>() {
                best = Some(best.map_or(v, |b: f64| b.max(v)));
            }
            cur.clear();
        }
        i += 1;
    }
    if let Ok(v) = cur.trim_end_matches('.').parse::<f64>() {
        best = Some(best.map_or(v, |b: f64| b.max(v)));
    }
    best
}

fn peak_int(s: &str) -> Option<f64> {
    let mut best: Option<f64> = None;
    let chars: Vec<char> = s.chars().collect();
    for i in 0..chars.len() {
        if chars[i] != '（' {
            continue;
        }
        // 从括号向左跳过空白，收集数字
        let mut j = i;
        while j > 0 && (chars[j - 1] == ' ' || chars[j - 1] == '\n' || chars[j - 1] == '\r' || chars[j - 1] == '\t') {
            j -= 1;
        }
        let end = j;
        while j > 0 && chars[j - 1].is_ascii_digit() {
            j -= 1;
        }
        if j == end {
            continue;
        }
        let num: String = chars[j..end].iter().collect();
        if let Ok(v) = num.parse::<f64>() {
            best = Some(best.map_or(v, |b: f64| b.max(v)));
        }
    }
    if best.is_some() {
        return best;
    }
    // 没有括号：取所有整数里最大的
    let mut cur = String::new();
    for ch in s.chars() {
        if ch.is_ascii_digit() {
            cur.push(ch);
        } else {
            if let Ok(v) = cur.parse::<f64>() {
                best = Some(best.map_or(v, |b: f64| b.max(v)));
            }
            cur.clear();
        }
    }
    if let Ok(v) = cur.parse::<f64>() {
        best = Some(best.map_or(v, |b: f64| b.max(v)));
    }
    best
}

fn first_int(s: &str) -> Option<f64> {
    let mut num = String::new();
    let mut started = false;
    for ch in s.chars() {
        if ch.is_ascii_digit() {
            num.push(ch);
            started = true;
        } else if started {
            break;
        }
    }
    num.parse::<f64>().ok()
}

fn poe_pd_watts(raw: &str) -> Option<f32> {
    let set = poe_standards(raw);
    let mut best: Option<f32> = None;
    for s in [PoeStandard::Af, PoeStandard::At, PoeStandard::BtType3, PoeStandard::BtType4] {
        if set.contains(s) {
            let w = s.pd_watts();
            best = Some(best.map_or(w, |a: f32| a.max(w)));
        }
    }
    best
}

/// `SystemTime` → `YYYY-MM-DDTHH:MM:SSZ`，不引第三方依赖（R-14）。
fn rfc3339_utc(t: std::time::SystemTime) -> String {
    let secs = t
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// 1970-01-01 起的天数 → 公历年月日（Howard Hinnant 的 civil_from_days）。
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn trim_f(x: f32) -> String {
    if (x.fract()).abs() < 1e-4 {
        format!("{}", x as i64)
    } else {
        format!("{x}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rule(slot: &str, kind: &str, agg: &str, inc: &[&str], exc: &[&str]) -> SlotRule {
        SlotRule {
            slot: slot.into(),
            value_kind: kind.into(),
            aggregate: agg.into(),
            prefer: Vec::new(),
            include: inc.iter().map(|s| s.to_string()).collect(),
            exclude: exc.iter().map(|s| s.to_string()).collect(),
            from_standard: false,
            has: Vec::new(),
            val_include: Vec::new(),
            note: String::new(),
        }
    }

    fn row(title: &str, val: &str) -> Value {
        json!({"title": title, "val": val})
    }

    #[test]
    fn exclude_wins_over_include() {
        // 「单口最大PoE输出功率」含 include 的「最大PoE输出功率」，必须被 exclude 挡住
        let r = rule("poe_budget_w", "watts", "max",
            &["整机最大PoE输出功率"], &["单口", "单端口"]);
        assert!(!hits(&r, "单口最大PoE输出功率"));
        assert!(hits(&r, "整机最大PoE输出功率"));
    }

    #[test]
    fn prefer_picks_total_not_parts() {
        let mut r = rule("copper_ports", "count", "sum", &["总电口数", "百兆电口"], &[]);
        r.prefer = vec!["总电口数".into()];
        let rows = [row("总电口数", "26"), row("百兆电口", "24")];
        let (raw, norm) = evaluate(&r, &rows).unwrap();
        assert_eq!(norm, "26", "有总计就只认总计，不能 26+24 翻倍");
        assert_eq!(raw, "26");
    }

    #[test]
    fn forwarding_reads_the_full_config_figure_not_the_bare_chassis() {
        // 官网原文 `8640Mpps/57600Mpps` 是空载/满配两档。第一档是裸机箱，
        // 拿它去比 57600 的需求会把能配的机箱判死。`aggregate=max` 的计数类取格内最大。
        let r = rule("forwarding_mpps", "count", "max", &["整机包转发率"], &[]);
        assert_eq!(
            evaluate(&r, &[row("整机包转发率", "8640Mpps/57600Mpps")]).unwrap().1,
            "57600"
        );
        // 单值机型不受影响
        assert_eq!(
            evaluate(&r, &[row("整机包转发率", "336Mpps")]).unwrap().1,
            "336"
        );
        // 小数不许被拼成整数：0.75 不能读成 75（放大 100 倍会让百兆小交换机过关）
        assert_eq!(
            evaluate(&r, &[row("整机包转发率", "0.75 Mpps")]).unwrap().1,
            "0.75"
        );
        assert_eq!(
            evaluate(&r, &[row("整机包转发率", "65.472Mpps")]).unwrap().1,
            "65.472"
        );
    }

    #[test]
    fn duplicate_rows_do_not_double_the_count() {
        // 官网 dump 同一 (标题, 值) 会重复出现；sum 相加会把 8 口机器算成 16 口，
        // 于是 16 口需求错配到 8 口机上（2026-12-09 实测：一台 8 口 PoE 机被算成 16 口）
        let r = rule("copper_ports", "count", "sum", &["总电口数", "千兆电口"], &[]);
        let rows = [row("千兆电口", "8"), row("千兆电口", "8")];
        assert_eq!(evaluate(&r, &rows).unwrap().1, "8", "重复行不是两个分项");
    }

    #[test]
    fn distinct_titles_still_add_up() {
        // 去重只去「完全相同的一行」，不同标题照旧相加
        let r = rule("copper_ports", "count", "sum", &["千兆电口", "百兆电口"], &[]);
        let rows = [row("千兆电口", "8"), row("百兆电口", "4")];
        assert_eq!(evaluate(&r, &rows).unwrap().1, "12");
    }

    #[test]
    fn pointer_text_is_not_a_value() {
        // 「整机包转发率 = 参考整机某型号」曾被 first_int 从型号名里抽出数字当包转发率
        assert!(is_pointer_text("参考整机某型号或某型号"));
        assert!(is_pointer_text("详见安装手册"));
        let mut r = rule("forwarding_mpps", "count", "max", &["整机包转发率"], &[]);
        let rows = [row("整机包转发率", "参考整机某型号或某型号")];
        assert!(evaluate(&r, &rows).is_none(), "指向文字不是数值，不许抽型号里的数字");
    }

    #[test]
    fn no_hit_means_no_value_not_zero() {
        let r = rule("fiber_ports", "count", "sum", &["总光口数"], &[]);
        assert!(evaluate(&r, &[row("千兆电口", "24")]).is_none(), "没命中就不写，不许造 0");
    }

    #[test]
    fn poe_in_w_converts_standard_to_pd_watts() {
        let mut r = rule("poe_in_w", "watts", "max", &["受电标准"], &[]);
        r.from_standard = true;
        // at 档 PD 侧 25.5W（PSE 侧 30W），受电需求按 PD 算
        let (_, norm) = evaluate(&r, &[row("PoE受电标准", "802.3at")]).unwrap();
        assert_eq!(norm, "25.5");
        let (_, norm2) = evaluate(&r, &[row("PoE受电标准", "802.3af")]).unwrap();
        assert_eq!(norm2, "12.95");
    }

    #[test]
    fn uplink_speed_takes_max_tier() {
        let r = rule("uplink_speed", "enum", "max", &["端口速率"], &[]);
        let rows = [row("端口速率", "1G"), row("端口速率", "10G")];
        let (_, norm) = evaluate(&r, &rows).unwrap();
        assert_eq!(norm, "10");
    }

    #[test]
    #[test]
    fn media_split_counts_only_its_own_kind() {
        // 电口 8 个 + 光口 2 个；Console 不算业务口
        let v = "8个10/100/1000BASE-T接口\n2个1000BASE-X SFP接口\n1个RJ45的Console接口";
        let rows = vec![("固化业务接口", v)];
        let cu = SlotRule { slot: "copper_ports".into(), value_kind: "count".into(), aggregate: "sum".into(), prefer: vec![], include: vec![], exclude: vec![], from_standard: false, has: Vec::new(), val_include: Vec::new(), note: String::new() };
        let fi = SlotRule { slot: "fiber_ports".into(), ..cu.clone() };
        // Console 那句虽然也含 RJ45，但按管理口排除
        assert_eq!(count_media_ports(&cu, &rows), Some(8.0));
        assert_eq!(count_media_ports(&fi, &rows), Some(2.0));
    }

    #[test]
    fn console_line_is_not_a_business_port() {
        let rows = vec![("固化业务接口", "1个RJ45的Console接口")];
        let cu = SlotRule { slot: "copper_ports".into(), value_kind: "count".into(), aggregate: "sum".into(), prefer: vec![], include: vec![], exclude: vec![], from_standard: false, has: Vec::new(), val_include: Vec::new(), note: String::new() };
        assert_eq!(count_media_ports(&cu, &rows), None, "Console 不是业务口");
    }

    #[test]
    fn first_int_would_have_read_the_speed_not_the_count() {
        // 这是不用 first_int 的原因
        assert_eq!(first_int("10/100/1000BASE-T"), Some(10.0));
        assert_eq!(int_before_ge("8个10/100/1000BASE-T接口"), Some(8));
    }

    fn aggregate_sum_adds_parts() {
        let r = rule("poe", "count", "sum", &["PoE供电接口数"], &[]);
        let (_, norm) = evaluate(&r, &[row("PoE供电接口数", "8"), row("PoE供电接口数", "16")]).unwrap();
        assert_eq!(norm, "24");
    }

    #[test]
    fn has_keyword_must_not_read_bu_zhi_chi_as_zhi_chi() {
        // D-550：`has: ["支持"]` 用纯子串会把「不支持」判成真——实测新槽位一导就落 291 行
        // 误值，其中 6 台远端官网明写「不支持」。这条和 bool 分支踩的是同一个坑。
        let mut r = rule("pon_ethernet_adaptive", "has", "first", &["PON/以太光模块自适应"], &[]);
        r.has = vec!["支持".into()];
        let no = [row("PON/以太光模块自适应", "不支持")];
        assert_eq!(evaluate(&r, &no).unwrap().1, "false");
        let yes = [row("PON/以太光模块自适应", "支持")];
        assert_eq!(evaluate(&r, &yes).unwrap().1, "true");
    }
}

#[cfg(test)]
mod card_slot_tests {
    use super::slots_for_board;

    #[test]
    fn slots_for_board_reads_board_slots_only() {
        // 同一格里三类槽并列：只能认业务接口板那一段
        let v = "2个系统电源模块插槽\n1个主控引擎插槽\n2个业务接口板插槽";
        assert_eq!(slots_for_board(v), Some(2.0));
        let v6 = "4个系统电源模块插槽 / 2个主控引擎插槽 / 6个业务接口板插槽";
        assert_eq!(slots_for_board(v6), Some(6.0));
        // 只写电源槽的机器不是机框，不许凭空给槽位
        assert_eq!(slots_for_board("2个系统电源模块插槽"), None);
        // 「不支持」不是 0 槽，是没这个能力项
        assert_eq!(slots_for_board("不支持"), None);
    }
}

#[cfg(test)]
mod model_matching_tests {
    use super::*;

    fn set(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn exact_name_wins() {
        let (m, a, u) = map_dump_models(&set(&["A-1"]), &set(&["A-1", "A/1"]));
        assert_eq!(m, vec![("A-1".to_string(), "A-1".to_string())]);
        assert!(a.is_empty() && u.is_empty(), "精确命中不许走兜底");
    }

    #[test]
    fn separator_difference_matches_single_candidate() {
        let (m, a, u) = map_dump_models(&set(&["X-10GT_1SFP"]), &set(&["X-10GT/1SFP", "Y-10GT/1SFP"]));
        assert_eq!(m, vec![("X-10GT_1SFP".to_string(), "X-10GT/1SFP".to_string())]);
        assert!(a.is_empty() && u.is_empty());
    }

    #[test]
    fn ambiguous_never_guessed() {
        // 去掉分隔符后两台同键：不许挑一台，必须报多义
        let (m, a, u) = map_dump_models(&set(&["Z-1"]), &set(&["Z/1", "Z_1"]));
        assert!(m.is_empty(), "多义时不许猜");
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].1.len(), 2);
        assert!(u.is_empty());
    }
}
