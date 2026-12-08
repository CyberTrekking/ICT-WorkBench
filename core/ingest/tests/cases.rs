//! 案例参考（D-446）。
//!
//! 这里只钉死行为边界，不钉相似度具体数值——Jaccard 的值会随语料变，
//! 钉死数字等于每次换语料都要改测试。

use std::path::PathBuf;

use ictwb_ingest::plan::{best_case, load_cases_excluding, CaseRef, CASE_COVER};

fn c(id: &str, scene: &str, demand: &str, sol: &str) -> CaseRef {
    CaseRef {
        case_id: id.into(),
        scene: scene.into(),
        demand_text: demand.into(),
        solution: sol.into(),
        sim: 0.0,
    }
}

#[test]
fn same_scene_demand_hits() {
    let cases = vec![
        c("001", "连锁酒店客房改造", "酒店客房换墙面AP，住客刷短视频", "A"),
        c("002", "乡镇中学教学楼", "教学楼办公室和教室上网", "B"),
    ];
    let (sim, hit) = best_case("酒店客房换墙面AP", &cases, CASE_COVER).expect("应命中");
    assert_eq!(hit.case_id, "001");
    assert!(sim >= CASE_COVER);
}

#[test]
fn unrelated_demand_returns_none() {
    let cases = vec![c("001", "连锁酒店客房改造", "酒店客房换墙面AP", "A")];
    // 机房机柜上架，和酒店客房毫无共同片段
    assert!(best_case("机房机柜上架要光纤跳线", &cases, CASE_COVER).is_none());
}

#[test]
fn floor_is_a_floor_not_decoration() {
    let cases = vec![c("001", "连锁酒店客房改造", "酒店客房换墙面AP", "A")];
    // 覆盖率不到底线的必须返回 None，而不是"最像的那个"凑数
    assert!(best_case("机房机柜上架", &cases, 0.95).is_none());
}

#[test]
fn short_query_is_not_punished_by_length() {
    // N-173-3 的核心：短查询在旧 Jaccard 下永远够不着阈值。
    // 换成「查询侧包含度」后，短句只要内容基本都在案例里出现过就该命中。
    let cases = vec![c("001", "连锁酒店客房改造", "酒店客房换墙面AP 住客刷短视频", "A")];
    let hit = best_case("酒店客房换墙面AP", &cases, CASE_COVER);
    assert!(hit.is_some(), "这句话的内容几乎都在案例里，不该因为查询短就被判不像");
    assert_eq!(hit.unwrap().1.case_id, "001");
}

#[test]
fn empty_corpus_is_not_an_error() {
    assert!(best_case("酒店客房换墙面AP", &[], CASE_COVER).is_none());
}

#[test]
fn golden_sourced_cases_can_be_excluded() {
    let dir = std::env::temp_dir().join(format!("ictwb-case-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("t.db");
    // 测试的工作目录是 crate 目录，槽位表在仓库根下
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let reg = ictwb_registry::Registry::load(root.join("core/registry/slot-registry.yaml"))
        .expect("槽位表");
    let db = ictwb_db::Db::open(db_path.to_str().unwrap(), &reg.to_schema()).expect("开库");
    let conn = db.connection();
    for (id, src) in [("001", "golden案例集.xlsx"), ("900", "客户成交 2026-11")] {
        conn.execute(
            "INSERT INTO case_lib (case_id, scene, demand_text, solution, channel, level, source)
             VALUES (?1, 's', 'd', 'M', 'verified', 1, ?2)",
            rusqlite::params![id, src],
        )
        .unwrap();
    }
    assert_eq!(load_cases_excluding(&db, "golden案例集").len(), 1, "评测集必须被排掉");
    assert_eq!(load_cases_excluding(&db, "").len(), 2, "不排除时两条都在");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ties_are_broken_by_absolute_hits() {
    // 覆盖率对短查询会饱和：两条案例都覆盖 100%，但命中条数多的更贴题。
    let mk = |id: &str, text: &str| CaseRef {
        case_id: id.into(),
        scene: String::new(),
        demand_text: text.into(),
        solution: String::new(),
        sim: 0.0,
    };
    let cases = vec![mk("c1", "酒店"), mk("c2", "酒店 客房 无线")];
    let (_, picked) = best_case("酒店 客房", &cases, 0.5).expect("要命中");
    assert_eq!(picked.case_id, "c2", "并列时命中多的优先");
}
