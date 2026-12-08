//! 跨 crate 契约：`spec_job::RunReport::audit_row()` 产出的那一串，
//! 必须能被 `ictwb_audit::parse_audit_row` 吃下并原样落库。
//!
//! 为什么这条测试必须存在：两边的格式约定（`v=1`、` | ` 分隔、`-` 占位、
//! 值里 ` | ` 换 ` / `）写在两个 crate 的注释里，谁也不调用谁。
//! 只靠各自的单测，改了一边另一边照样绿——那正是「看起来对」的典型。

use ictwb_audit::{append_audit_row, parse_audit_row};
use ictwb_spec_job::{FailReason, ParamsBasis, RunReport, State};

fn report(last_error: Option<&str>) -> RunReport {
    RunReport {
        sku: "PM-0001".into(),
        state: State::Failed,
        fail_reason: Some(FailReason::Challenge),
        last_error: last_error.map(|s| s.to_string()),
        note: None,
        params_basis: ParamsBasis::RowsOnly,
        params_written: 7,
        attempts: 2,
        fetch_calls: 3,
        raw_for_reapply: None,
    }
}

#[test]
fn audit_row_parses_back_field_by_field() {
    let row = report(Some("HTTP 403 challenge")).audit_row();
    let rec = parse_audit_row(&row).expect("spec_job 产出的行必须能被 audit 解析");
    assert_eq!(rec.schema_v, 2, "spec_job 现在出 v2 行");
    assert_eq!(rec.note, None, "无 note 时落 None，不留字面量");
    assert_eq!(rec.sku, "PM-0001");
    assert_eq!(rec.state, "failed");
    assert_eq!(rec.fail_reason.as_deref(), Some("challenge"));
    assert_eq!(rec.params_basis, "rows_only");
    assert_eq!(rec.params_written, 7);
    assert_eq!(rec.attempts, 2);
    assert_eq!(rec.fetch_calls, 3);
    assert_eq!(rec.last_error.as_deref(), Some("HTTP 403 challenge"));
}

#[test]
fn missing_reason_and_error_become_null_not_dashes() {
    let mut r = report(None);
    r.state = State::Done;
    r.fail_reason = None;
    let row = r.audit_row();
    // 占位符写法由生产方决定（N-163-1），这里只断言「解析侧读出来的语义」是 None。
    let rec = parse_audit_row(&row).expect("解析");
    assert_eq!(rec.fail_reason, None, "`-` 必须落成 NULL，而不是字符串 \"-\"");
    assert_eq!(rec.last_error, None);
    assert_eq!(rec.state, "done");
}

#[test]
fn separator_inside_last_error_cannot_break_the_row() {
    // 自由文本里的 ` | ` 会被 audit_row 换成 ` / `：换来的是「一行一记录」结构不被切开。
    // 换过就得留痕（N-170-1），所以断言「前半段原样 + 末尾有转义说明」而不是精确相等。
    let row = report(Some("a | b | c")).audit_row();
    let rec = parse_audit_row(&row).expect("解析");
    let le = rec.last_error.as_deref().expect("必须有值");
    assert!(le.starts_with("a / b / c"), "分隔符必须被替换掉：{le}");
    assert!(le.contains("已转义"), "替换过必须留痕：{le}");
}

#[test]
fn note_survives_parse_and_lands_in_its_column() {
    let mut r = report(Some("HTTP 403"));
    r.note = Some("参数表里没有有值的行".into());
    let row = r.audit_row();
    assert!(row.starts_with("v=2 |"), "note 只在 v2 起存在：{row}");
    let rec = parse_audit_row(&row).expect("解析");
    assert_eq!(rec.note.as_deref(), Some("参数表里没有有值的行"));

    let db = ictwb_db::Db::open_in_memory(&ictwb_schema::SlotRegistry::new()).expect("open");
    let id = append_audit_row(db.connection(), &row).expect("落库");
    let note: Option<String> = db
        .connection()
        .query_row("SELECT note FROM audit_log WHERE audit_id = ?1", rusqlite::params![id], |x| {
            x.get(0)
        })
        .expect("读回");
    assert_eq!(note.as_deref(), Some("参数表里没有有值的行"));
}

#[test]
fn legacy_v1_text_still_lands_with_null_note() {
    // 历史 v1 文本（9 段）必须还能读、能落库，note 为 NULL——回放旧日志不能炸。
    let v1 = "v=1 | sku=PM-0001 | state=done | fail_reason=- | params_basis=rows_only \
              | params_written=3 | attempts=1 | fetch_calls=1 | last_error=-";
    let db = ictwb_db::Db::open_in_memory(&ictwb_schema::SlotRegistry::new()).expect("open");
    let id = append_audit_row(db.connection(), v1).expect("v1 仍须可落库");
    let got: (i64, Option<String>) = db
        .connection()
        .query_row("SELECT schema_v, note FROM audit_log WHERE audit_id = ?1", rusqlite::params![id], |x| {
            Ok((x.get(0)?, x.get(1)?))
        })
        .expect("读回");
    assert_eq!(got, (1, None));
}

#[test]
fn row_lands_in_audit_log_with_same_values() {
    let row = report(Some("HTTP 403")).audit_row();
    let db = ictwb_db::Db::open_in_memory(&ictwb_schema::SlotRegistry::new()).expect("open");
    let id = append_audit_row(db.connection(), &row).expect("落库");
    let got: (String, String, Option<String>, String, i64, i64, i64, Option<String>) = db
        .connection()
        .query_row(
            "SELECT sku, state, fail_reason, params_basis, params_written, attempts, fetch_calls, last_error
               FROM audit_log WHERE audit_id = ?1",
            rusqlite::params![id],
            |r| {
                Ok((
                    r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?,
                    r.get(7)?,
                ))
            },
        )
        .expect("读回");
    assert_eq!(
        got,
        (
            "PM-0001".to_string(),
            "failed".to_string(),
            Some("challenge".to_string()),
            "rows_only".to_string(),
            7,
            2,
            3,
            Some("HTTP 403".to_string())
        )
    );
}
