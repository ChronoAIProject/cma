use super::*;
use serde_json::json;

fn message() -> OutboundMessage {
    serde_json::from_value(json!({"blocks":[{"type":"form","id":"business-form","fields":[
        {"id":"reason","label":"Reason","required":true,"kind":{"type":"text"}},
        {"id":"amount","label":"Amount","required":false,"kind":{"type":"number"}},
        {"id":"day","label":"Day","required":false,"kind":{"type":"date"}},
        {"id":"scope","label":"Scope","required":false,"kind":{"type":"choice","options":[
            {"id":"private-read","label":"Read","selected":true},{"id":"private-write","label":"Write"}]}}
    ]}]})).unwrap()
}

#[test]
fn native_lark_form_canonicalizes_types_and_refuses_unknown_or_invalid_fields() {
    let message = message();
    let input = json!({"f3":"1","f0":"理由","f1":"-12.5","f2":"2024-02-29 +0800"});
    let result = submitted(&message, 0, input.as_object().unwrap()).unwrap();
    assert_eq!(
        serde_json::to_value(result).unwrap(),
        json!({"scope":"private-write","reason":"理由","amount":-12.5,"day":"2024-02-29"})
    );
    assert_eq!(
        submitted(
            &message,
            0,
            json!({"f0":"ok","f1":"","f2":null}).as_object().unwrap()
        )
        .unwrap(),
        BTreeMap::from([("reason".into(), json!("ok"))])
    );
    for invalid in [
        json!({}),
        json!({"f0":null}),
        json!({"f0":""}),
        json!({"f0":1}),
        json!({"f0":"ok","f01":"1"}),
        json!({"f0":"ok","reason":"override"}),
        json!({"f0":"ok","f1":"NaN"}),
        json!({"f0":"ok","f1":"1e400"}),
        json!({"f0":"ok","f1":" 1"}),
        json!({"f0":"ok","f1":1}),
        json!({"f0":"ok","f2":"2023-02-29"}),
        json!({"f0":"ok","f2":"2024-01-01 +2460"}),
        json!({"f0":"ok","f3":"01"}),
        json!({"f0":"ok","f3":"private-write"}),
        json!({"f0":"ok","f3":["1"]}),
        json!({"f0":"x".repeat(1001)}),
    ] {
        assert!(
            submitted(&message, 0, invalid.as_object().unwrap()).is_err(),
            "{invalid}"
        );
    }
    assert!(submitted(&message, 1, input.as_object().unwrap()).is_err());
}
