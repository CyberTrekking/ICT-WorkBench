//! 出机白名单护栏（R-16 / D-107）：默认拒绝、三桶互斥、整体原子。

use ictwb_egress::*;

fn p() -> Policy {
    Policy::builtin()
}

#[test]
fn builtin_denies_the_nine_named_fields() {
    for f in [
        "last_error",
        "note",
        "raw_for_reapply",
        "requested_url",
        "raw",
        "ocr_text",
        "file_id",
        "customer_id",
        "price",
    ] {
        let err = screen(&p(), &[Field::raw(f)]).unwrap_err();
        assert_eq!(err, Blocked::Denied { field: f.into() }, "{f} 必须拦");
        assert_eq!(err.reason(), "禁止出机字段");
    }
}

#[test]
fn unknown_field_is_denied_by_default() {
    // 白名单的核心：没列过的一律不出去。新增字段不能自动放行。
    let err = screen(&p(), &[Field::raw("some_new_field")]).unwrap_err();
    assert_eq!(err, Blocked::NotListed { field: "some_new_field".into() });
}

#[test]
fn sanitized_flag_alone_does_not_whitelist_a_denied_field() {
    // 声明「我脱敏了」不能绕开 deny——否则一眼就破
    let err = screen(&p(), &[Field::sanitized("price")]).unwrap_err();
    assert_eq!(err, Blocked::Denied { field: "price".into() });
}

#[test]
fn allow_bucket_passes_and_empty_allow_passes_nothing() {
    let pol = p();
    assert!(pol.allow.is_empty(), "今天出机路径为 pending，allow 应为空");
    // 造一个放行了字段的政策，验证 allow 真的生效
    let pol2 = Policy::from_json(r#"{"deny":["price"],"allow":["sku_model"]}"#).unwrap();
    assert_eq!(screen(&pol2, &[Field::raw("sku_model")]).unwrap(), vec!["sku_model"]);
}

#[test]
fn sanitize_bucket_requires_explicit_flag() {
    let pol = Policy::from_json(r#"{"sanitize_before_send":["note"]}"#).unwrap();
    assert_eq!(
        screen(&pol, &[Field::raw("note")]).unwrap_err(),
        Blocked::NeedsSanitize { field: "note".into() }
    );
    assert_eq!(
        screen(&pol, &[Field::sanitized("note")]).unwrap(),
        vec!["note"],
        "脱敏后才放行"
    );
}

#[test]
fn screening_is_atomic() {
    // 前三项合法，最后一项被拦 —— 整体拒绝，不能只发前面那部分
    let pol = Policy::from_json(r#"{"allow":["a","b","c"],"deny":["file_id"]}"#).unwrap();
    let fields = vec![Field::raw("a"), Field::raw("b"), Field::raw("c"), Field::raw("file_id")];
    let err = screen(&pol, &fields).unwrap_err();
    assert_eq!(err.field(), "file_id");
}

#[test]
fn output_keeps_input_order() {
    let pol = Policy::from_json(r#"{"allow":["c","a","b"]}"#).unwrap();
    let got = screen(&pol, &[Field::raw("a"), Field::raw("b"), Field::raw("c")]).unwrap();
    assert_eq!(got, vec!["a", "b", "c"], "出机内容要可复现，不按集合序");
}

#[test]
fn empty_draft_passes() {
    assert!(screen(&p(), &[]).unwrap().is_empty());
}

#[test]
fn overlapping_buckets_are_rejected() {
    let err = Policy::from_json(r#"{"deny":["x"],"allow":["x"]}"#).unwrap_err();
    assert!(err.contains("x"), "重叠必须报出来，不能看查表顺序");
}

#[test]
fn bad_json_shape_is_an_error_not_a_silent_pass() {
    assert!(Policy::from_json(r#"{"deny":"not-an-array"}"#).is_err());
    assert!(Policy::from_json(r#"{"deny":[1,2]}"#).is_err());
    assert!(Policy::from_json("not json").is_err());
    // 缺键当空桶，不算错
    assert!(Policy::from_json("{}").is_ok());
}
