use super::components::*;
use cmaeg_core::message::OutboundMessage;
use serde_json::{json, Value};
fn message(value: Value) -> OutboundMessage {
    serde_json::from_value(value).unwrap()
}

#[test]
fn component_payloads_keep_styles_indices_and_unicode_placeholders() {
    let message = message(json!({"blocks":[
        {"type":"buttons","id":"actions","options":[
            {"id":"private-default","label":"Default"},
            {"id":"private-primary","label":"Primary","style":"primary"},
            {"id":"private-danger","label":"Danger","style":"danger"}
        ]},
        {"type":"choice","id":"scope","prompt":"界".repeat(101),"multi":false,"options":[{"id":"private-option","label":"Option"}]}
    ]}));
    assert!(requested(&message));
    assert!(!multiselect_requested(&message));
    let rendered = render(&message, "30d4d6fe-46f6-4e2d-b382-123456789abc", 2).unwrap();
    assert_eq!(
        rendered[0],
        json!({"type":1,"components":[
            {"type":2,"style":2,"label":"Default","custom_id":"cd1:30d4d6fe46f64e2db382123456789abc:2:0"},
            {"type":2,"style":1,"label":"Primary","custom_id":"cd1:30d4d6fe46f64e2db382123456789abc:2:1"},
            {"type":2,"style":4,"label":"Danger","custom_id":"cd1:30d4d6fe46f64e2db382123456789abc:2:2"}
        ]})
    );
    let select = &rendered[1]["components"][0];
    assert_eq!(select["placeholder"], "界".repeat(100));
    assert_eq!(select["options"][0]["value"], "3");
    assert_eq!(select["min_values"], 1);
    assert!(!rendered.to_string().contains("private-"));
    assert!(render(&message, "30d4d6fe46f64e2db382123456789abc", 0).is_err());
}
#[test]
fn native_discord_rows_and_single_selects_have_exact_bounds_and_opaque_values() {
    let options: Vec<_> = (0..8)
        .map(|i| json!({"id":format!("secret-{i}"),"label":format!("Choice {i}")}))
        .collect();
    let value = message(
        json!({"blocks":[{"type":"buttons","id":"buttons","options":options},{"type":"choice","id":"scope","prompt":"Choose","multi":false,"options":[{"id":"secret-select","label":"Selected"}]}]}),
    );
    let result = render(&value, "30d4d6fe-46f6-4e2d-b382-123456789abc", 1).unwrap();
    assert_eq!(result.as_array().unwrap().len(), 3);
    assert_eq!(result[0]["components"].as_array().unwrap().len(), 5);
    assert_eq!(result[1]["components"].as_array().unwrap().len(), 3);
    assert_eq!(result[2]["components"][0]["type"], 3);
    assert_eq!(result[2]["components"][0]["options"][0]["value"], "8");
    assert!(!result.to_string().contains("secret-"));
    let blocks: Vec<_> = (0..6).map(|i| json!({"type":"choice","id":format!("c{i}"),"prompt":"Choose","multi":false,"options":[{"id":"x","label":"X"}]})).collect();
    assert!(render(
        &message(json!({"blocks":blocks})),
        "30d4d6fe46f64e2db382123456789abc",
        1
    )
    .is_err());
    let mut multi = serde_json::to_value(value).unwrap();
    multi["blocks"][1]["multi"] = true.into();
    let result = render(&message(multi), "30d4d6fe46f64e2db382123456789abc", 1).unwrap();
    assert_eq!(result[2]["components"][0]["min_values"], 0);
    assert_eq!(result[2]["components"][0]["max_values"], 1);
}

#[test]
fn native_discord_multiselect_keeps_neutral_bounds_and_private_option_ids() {
    let options: Vec<_> = (0..20)
        .map(|i| json!({"id":format!("private-{i}"),"label":format!("Option {i}"),"selected":i<2}))
        .collect();
    let value = json!({"blocks":[{"type":"choice","id":"scope","prompt":"Choose","multi":true,"options":options}]});
    let markup = render(
        &message(value.clone()),
        "30d4d6fe46f64e2db382123456789abc",
        1,
    )
    .unwrap();
    let select = &markup[0]["components"][0];
    assert_eq!(select["min_values"], 0);
    assert_eq!(select["max_values"], 20);
    assert_eq!(select["options"][19]["value"], "19");
    assert_eq!(select["options"][1]["default"], true);
    assert!(!markup.to_string().contains("private-"));
    let mut excessive = value.clone();
    excessive["blocks"][0]["options"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"extra","label":"Extra"}));
    assert!(render(&message(excessive), "30d4d6fe46f64e2db382123456789abc", 1).is_err());
    let mut single = value;
    single["blocks"][0]["multi"] = false.into();
    assert!(render(&message(single), "30d4d6fe46f64e2db382123456789abc", 1).is_err());
}
