use super::{compile, test_fixture::*, values};
use serde_json::json;

#[test]
fn all_four_fields_are_static_typed_and_do_not_expose_business_ids() {
    let compiled = compile::compile(&message()).unwrap();
    assert_eq!(compiled.json["version"], "7.3");
    let raw = compiled.json.to_string();
    assert!(!raw.contains("business/name"));
    assert!(!raw.contains("endpoint"));
    assert!(raw.contains("CalendarPicker"));
    assert!(raw.contains("init-values"));
    let got = values::submitted(&message(), &values()).unwrap();
    assert_eq!(got["amount"], json!(-250.0));
    assert_eq!(got["when"], "2028-02-29");
    assert_eq!(got["choice"], "yes");
    let mut fields = values();
    fields.remove("f3");
    assert!(!values::submitted(&message(), &fields)
        .unwrap()
        .contains_key("choice"));
    fields.insert("f3".into(), json!(null));
    assert!(!values::submitted(&message(), &fields)
        .unwrap()
        .contains_key("choice"));
}
#[test]
fn malformed_extra_duplicate_and_oversize_completions_are_refused() {
    for raw in [
        r#"{"flow_token":"a","f0":"x","f0":"y"}"#,
        r#"{"flow_token":"a","f0":{}}"#,
        r#"{"flow_token":"a","flow_token":"b"}"#,
    ] {
        assert!(values::decode(raw).is_err());
    }
    for (key, value) in [
        ("f1", json!("01")),
        ("f1", json!(" NaN")),
        ("f1", json!("1e9999")),
        ("f2", json!("2025-02-29")),
        ("f2", json!("2026-01-01+08:00")),
        ("f3", json!("01")),
        ("f3", json!("2")),
        ("f4", json!("x")),
        ("f00", json!("x")),
        ("f0", json!("x".repeat(1001))),
    ] {
        let mut fields = values();
        fields.insert(key.into(), value);
        assert!(values::submitted(&message(), &fields).is_err(), "{key}");
    }
    let mut fields = values();
    fields.remove("f0");
    assert!(values::submitted(&message(), &fields).is_err());
    assert!(super::unique_json::decode(br#"{"a":{"b":1,"b":2}}"#).is_err());
}
#[test]
fn mixed_or_oversize_messages_are_refused_before_preparation() {
    let mut msg = message();
    msg.text = Some("x".repeat(1025));
    assert!(compile::compile(&msg).is_err());
    let mut msg = message();
    msg.thread_reply = true;
    assert!(compile::compile(&msg).is_err());
    let mut msg = message();
    msg.blocks.push(msg.blocks[0].clone());
    assert!(compile::compile(&msg).is_err());
    let mut msg = message();
    msg.blocks.push(
        serde_json::from_value(
            json!({"type":"buttons","id":"b","options":[{"id":"x","label":"X"}]}),
        )
        .unwrap(),
    );
    assert!(compile::compile(&msg).is_err());
}
