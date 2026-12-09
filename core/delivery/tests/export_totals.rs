//! 交付层护栏：合计口径、偏离六要素、导出保序与「不自洽不许导出」（D-019 / R-07 / M4）。

use ictwb_delivery::*;
use ictwb_schema::Grade;

fn line(sku: &str, qty: u32, price: f64, cost: f64) -> Line {
    Line::new(sku, qty, price, cost, Grade::E1)
}

fn good_dev() -> Deviation {
    Deviation {
        item: "上联速率".into(),
        direction: Direction::Below,
        magnitude: "需求 10G，实配 1G".into(),
        basis: "产品库内无满足的成品".into(),
        impact: "跨楼栋链路带宽受限".into(),
        needs_human: true,
    }
}

#[test]
fn totals_use_price_and_cost_separately() {
    let lines = vec![line("SKU-A", 2, 1000.0, 700.0), line("SKU-B", 1, 500.0, 400.0)];
    let t = totals(&lines);
    assert_eq!(t.price, 2500.0, "单价口径 = 用户参考价");
    assert_eq!(t.cost, 1800.0, "成本价口径 = 工程商 / 普通渠道参考价");
    assert_eq!(t.qty, 3);
}

#[test]
fn empty_plan_has_zero_totals() {
    let t = totals(&[]);
    assert_eq!((t.price, t.cost, t.qty), (0.0, 0.0, 0));
}

#[test]
fn deviation_needs_all_six_elements() {
    assert!(missing_elements(&good_dev()).is_empty(), "六要素齐全即合格");

    let mut d = good_dev();
    d.basis = "  ".into();
    let miss = missing_elements(&d);
    assert_eq!(miss, vec!["依据"], "空白不算填写");
}

#[test]
fn incomplete_deviation_blocks_export() {
    let mut d = good_dev();
    d.impact = String::new();
    let err = export_rows(&[line("SKU-A", 1, 100.0, 80.0)], &[d], true).unwrap_err();
    match err {
        ExportError::IncompleteDeviation { item, missing } => {
            assert_eq!(item, "上联速率");
            assert_eq!(missing, vec!["影响"]);
        }
        other => panic!("应是偏离不完整，实得 {other:?}"),
    }
}

#[test]
fn cannot_export_when_not_self_consistent() {
    // R-07：自洽没过就不许导出，UI 也不能绕
    let err = export_rows(&[line("SKU-A", 1, 100.0, 80.0)], &[], false).unwrap_err();
    assert_eq!(err, ExportError::NotSelfConsistent);
}

#[test]
fn empty_plan_is_an_error_not_an_empty_sheet() {
    assert_eq!(export_rows(&[], &[], true).unwrap_err(), ExportError::Empty);
}

#[test]
fn export_preserves_order_and_carries_provenance() {
    let mut a = line("SKU-Z", 2, 1000.0, 700.0);
    a.layer = Some("接入".into());
    a.source = Some("https://example.invalid/p".into());
    let b = line("SKU-A", 1, 10.0, 8.0);
    let rows = export_rows(&[a, b], &[good_dev()], true).unwrap();

    assert_eq!(rows[0].len(), 9, "九列一个不少");
    assert_eq!(rows[1][1], "SKU-Z", "不得重排：先给的先出");
    assert_eq!(rows[2][1], "SKU-A");
    assert_eq!(rows[1][7], "https://example.invalid/p", "来源必须带上");
    assert_eq!(rows[1][8], "E1", "置信度必须带上");
    assert_eq!(rows[2][7], "未标注", "没来源也不能空着");
}

#[test]
fn money_has_two_decimals() {
    let rows = export_rows(&[line("SKU-A", 3, 0.1, 0.03)], &[], true).unwrap();
    assert_eq!(rows[1][5], "0.30", "浮点尾巴不能漏到报价单上");
}

#[test]
fn deviation_direction_is_readable() {
    assert_eq!(Direction::Above.as_str(), "高于需求");
    assert_eq!(Direction::Below.as_str(), "低于需求");
}

#[test]
fn unknown_cost_is_not_written_as_zero() {
    // round 187 P1：成本缺失原来打成 0.00，等于把「未知」当「免费」。
    let rows = export_rows(&[line("SKU-A", 2, 100.0, 0.0)], &[], true).unwrap();
    let row = &rows[1];
    assert_eq!(row[4], "未知（报价单无成本价）", "单台成本列不能是 0.00");
    assert_eq!(row[6], "未知（报价单无成本价）", "小计成本列不能是 0.00");
    assert_eq!(row[3], "100.00", "单价照旧");
}
