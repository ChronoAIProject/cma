use cmaeg_whatsapp::whatsapp::{
    interactive::extract_control,
    webhook::{private_shape, Content, Error},
};
use serde_json::{json, Value};

fn control(kind: &str, locator: &str) -> Value {
    json!({"interactive":{"type":kind, (kind):{"id":locator, "title":"Untrusted title"}},
        "context":{"id":"wamid.parent", "from":"447700900123"}})
}

#[test]
fn static_controls_keep_only_locator_and_parent() {
    for (kind, prefix) in [("button_reply", "cw1b:"), ("list_reply", "cw1l:")] {
        let locator = format!("{prefix}{}", "x".repeat(59));
        assert_eq!(locator.len(), 64);
        let mut raw = control(kind, &locator);
        let expected = Content::Control {
            locator: locator.clone(),
            context: "wamid.parent".into(),
        };
        assert_eq!(extract_control(&raw).unwrap(), expected);
        raw["interactive"][kind]["title"] = json!({"arbitrary":"display"});
        raw["context"]["from"] = Value::Null;
        assert_eq!(extract_control(&raw).unwrap(), expected);
        raw["interactive"][kind]["id"] = format!("{locator}x").into();
        assert_eq!(extract_control(&raw), Err(Error::Message));
    }
}

#[test]
fn foreign_mixed_malformed_and_flow_controls_are_refused() {
    for (kind, other, prefix) in [
        ("button_reply", "list_reply", "cw1b:"),
        ("list_reply", "button_reply", "cw1l:"),
    ] {
        for locator in [
            "foreign".to_owned(),
            format!("{prefix}\n"),
            format!("{prefix}\u{7f}"),
            format!("{prefix}{}", "é".repeat(30)),
        ] {
            assert_eq!(
                extract_control(&control(kind, &locator)),
                Err(Error::Message)
            );
        }
        let mut mixed = control(kind, &format!("{prefix}fixture"));
        mixed["interactive"][other] = Value::Null;
        assert_eq!(extract_control(&mixed), Err(Error::Message));
        for context in [Value::Null, json!(false), json!(""), json!("../parent")] {
            let mut raw = control(kind, &format!("{prefix}fixture"));
            raw["context"]["id"] = context;
            assert_eq!(extract_control(&raw), Err(Error::Message));
        }
    }
    for raw in [
        control("button_reply", "cw1l:fixture"),
        control("list_reply", "cw1b:fixture"),
        json!({"interactive":{"type":"nfm_reply", "nfm_reply":{"name":"flow", "response_json":"{}"}}}),
        json!({"interactive":{"type":"future_reply"}}),
        json!({}),
    ] {
        assert_eq!(extract_control(&raw), Err(Error::Message));
    }
}

#[test]
fn private_shape_refuses_group_markers_even_when_null() {
    assert!(private_shape(&json!({})));
    assert!(private_shape(&json!({"recipient_type":"individual"})));
    for field in ["group_id", "group", "participant"] {
        assert!(!private_shape(&json!({(field):null})));
    }
    for kind in [
        Value::Null,
        json!(false),
        json!("group"),
        json!("broadcast"),
    ] {
        assert!(!private_shape(&json!({"recipient_type":kind})));
    }
}
