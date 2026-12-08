//! 重要参数注册表（D-410 / D-416）。
//!
//! 清单本身**不入库**（R-18：属参数库；且官网参数名带厂商字样，入库即踩 R-03）。
//! 所以这里只测「解析 + 整份替换」这两件与内容无关的事；
//! 835 这个数只有在本机生成了 `.local/param-field-important.tsv` 时才额外核一遍——
//! 干净 clone 下没有这个文件，测试必须照常通过（否则门禁不可移植）。

use ictwb_db::{count_important_fields, load_param_fields, parse_param_fields_tsv, replace_param_fields};
use ictwb_schema::ParamField;

const SAMPLE: &str = "field_id\tlabel\ttarget_space_version\tnullable\timportant\tsource\tweb_level
zh:电口数\t电口数\t1\t1\t1\ttable+web\tL2
zh:光口数\t光口数\t1\t1\t1\tweb\tL2
";

fn local_seed() -> Option<Vec<ParamField>> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.local/param-field-important.tsv");
    let text = std::fs::read_to_string(path).ok()?;
    Some(parse_param_fields_tsv(&text).expect("本机清单必须能解析"))
}

#[test]
fn parses_and_replaces_whole_registry() {
    let f = parse_param_fields_tsv(SAMPLE).expect("样本必须能解析");
    assert_eq!(f.len(), 2);
    let db = ictwb_db::Db::open_in_memory(&ictwb_schema::SlotRegistry::new()).unwrap();
    assert_eq!(replace_param_fields(db.connection(), &f).unwrap(), 2);
    assert_eq!(count_important_fields(db.connection()).unwrap(), 2);
    // 整份替换：再来一遍不许翻倍（这正是「先清后插」的意义）。
    assert_eq!(replace_param_fields(db.connection(), &f).unwrap(), 2);
    assert_eq!(count_important_fields(db.connection()).unwrap(), 2);
    let back = load_param_fields(db.connection()).unwrap();
    assert_eq!(back.len(), 2);
    assert_eq!(back[0].field_id, "zh:光口数", "按 field_id 升序读回");
}

#[test]
fn bad_row_is_rejected_not_skipped() {
    // 少一列必须报错：静默跳过等于让「来源不明」的字段进库。
    let broken = "field_id\tlabel\ttarget_space_version\tnullable\timportant\tsource\tweb_level\nzh:x\tx\t1\t1\n";
    assert!(parse_param_fields_tsv(broken).is_err());
    // important 只能是 0/1。
    let bad_flag = "field_id\tlabel\ttarget_space_version\tnullable\timportant\tsource\tweb_level\nzh:x\tx\t1\t1\tyes\ttable\t\n";
    assert!(parse_param_fields_tsv(bad_flag).is_err());
}

#[test]
fn local_seed_if_present_is_835_and_unique() {
    let Some(f) = local_seed() else {
        eprintln!("跳过：本机没有 .local/param-field-important.tsv（干净 clone 的正常情形）");
        return;
    };
    // D-410 的事实值：310（表标重要）+ 667（官网 L1∪L2）− 142（交集）= 835。
    assert_eq!(f.len(), 835, "合并口径变了就必须同步 D-410，不许静默漂移");
    assert!(f.iter().all(|x| x.important));
    let mut ids: Vec<&str> = f.iter().map(|x| x.field_id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 835, "field_id 必须唯一，否则入库会顶掉一条");
}
