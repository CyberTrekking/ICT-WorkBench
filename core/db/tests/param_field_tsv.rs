//! 重要参数注册表（D-410）：835 条从两个来源合并，整份替换不翻倍。

use ictwb_db::{count_important_fields, load_param_fields, parse_param_fields_tsv, replace_param_fields};

fn seed() -> Vec<ictwb_schema::ParamField> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/param-field-important.tsv");
    let text = std::fs::read_to_string(path).expect("种子文件必须在仓库里");
    parse_param_fields_tsv(&text).expect("种子文件必须能解析")
}

#[test]
fn merged_list_is_835_and_stable() {
    let f = seed();
    // D-410 的事实值：310（表标重要）+ 667（官网 L1∪L2）− 142（交集）= 835。
    assert_eq!(f.len(), 835, "合并口径变了就必须同步 D-410，不许静默漂移");
    assert!(f.iter().all(|x| x.important), "整份清单都是「采集目标 + 引擎可见」");
    let mut ids: Vec<&str> = f.iter().map(|x| x.field_id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 835, "field_id 必须唯一，否则入库会顶掉一条");
}

#[test]
fn replace_is_idempotent_and_counts_agree() {
    let db = ictwb_db::Db::open_in_memory(&ictwb_schema::SlotRegistry::new()).unwrap();
    let f = seed();
    assert_eq!(replace_param_fields(db.connection(), &f).unwrap(), 835);
    assert_eq!(count_important_fields(db.connection()).unwrap(), 835);
    assert_eq!(replace_param_fields(db.connection(), &f).unwrap(), 835);
    assert_eq!(count_important_fields(db.connection()).unwrap(), 835);
    let back = load_param_fields(db.connection()).unwrap();
    assert_eq!(back.len(), 835);
    let mut want = f.clone();
    want.sort_by(|a, b| b.important.cmp(&a.important).then(a.field_id.cmp(&b.field_id)));
    assert_eq!(back, want, "读回必须与写进去的一致（含排序口径）");
}
