use super::form_fixture::{message, values};
use super::{form as discord_form, form_values as discord_form_values};
use cmaeg_core::message::{Block, FormFieldKind};
use serde_json::{json, Value};

#[test]
fn discord_modal_payloads_keep_opaque_locators_and_roundtrip_values() {
    let message = message();
    let id = "30d4d6fe-46f6-4e2d-b382-123456789abc";
    let button = discord_form::button(&message, id, 2).unwrap();
    assert_eq!(
        button,
        json!([{"type":1,"components":[{"type":2,"style":1,"label":"Open form","custom_id":"cdf1:30d4d6fe46f64e2db382123456789abc:2:0"}]}])
    );
    let modal = discord_form::modal(&message, id, 2, "900").unwrap();
    assert_eq!(modal["type"], 9);
    assert_eq!(
        modal["data"]["custom_id"],
        "cdm1:30d4d6fe46f64e2db382123456789abc:2:900"
    );
    assert!(!modal.to_string().contains("private-"));
    let mut components = modal["data"]["components"].clone();
    for (index, submitted) in values().as_array().unwrap().iter().enumerate() {
        let submitted = &submitted["component"];
        let key = if submitted["type"] == 3 {
            "values"
        } else {
            "value"
        };
        components[index]["component"][key] = submitted[key].clone();
    }
    assert_eq!(
        discord_form_values::submitted(&message, &components).unwrap(),
        discord_form_values::submitted(&message, &values()).unwrap()
    );
    assert_eq!(components[0]["component"]["max_length"], 1000);
    assert_eq!(components[1]["component"]["min_values"], 0);
    assert_eq!(components[2]["component"]["max_length"], 64);
    assert_eq!(components[3]["component"]["max_length"], 10);
}

#[test]
fn discord_modal_fields_are_canonical_and_keep_private_business_ids() {
    let decoded = discord_form_values::submitted(&message(), &values()).unwrap();
    assert_eq!(
        serde_json::to_value(decoded).unwrap(),
        json!({"private-text":"Ada","private-choice":"private-write","private-number":12.5,"private-date":"2028-02-29"})
    );
    let mut optional = values();
    optional[1]["component"]["values"] = json!([]);
    assert!(!discord_form_values::submitted(&message(), &optional)
        .unwrap()
        .contains_key("private-choice"));
    optional.as_array_mut().unwrap().remove(1);
    assert!(discord_form_values::submitted(&message(), &optional).is_ok());
    let mut unicode = values();
    unicode[0]["component"]["value"] = "🌍".repeat(1000).into();
    assert!(discord_form_values::submitted(&message(), &unicode).is_ok());
    unicode[0]["component"]["value"] = "🌍".repeat(1001).into();
    assert!(discord_form_values::submitted(&message(), &unicode).is_err());
}
#[test]
fn discord_modal_number_date_and_shapes_are_strictly_validated() {
    for invalid in [
        "NaN", "Infinity", " 1", "1 ", "+1", "01", "1_000", "1,000", "", "1e999",
    ] {
        let mut payload = values();
        payload[2]["component"]["value"] = invalid.into();
        assert!(
            discord_form_values::submitted(&message(), &payload).is_err(),
            "{invalid}"
        );
    }
    for invalid in [
        "2027-02-29",
        "2028-2-29",
        "2028-02-30",
        "2028-13-01",
        "2028-02-29Z",
        " 2028-02-29",
        "29/02/2028",
        "",
    ] {
        let mut payload = values();
        payload[3]["component"]["value"] = invalid.into();
        assert!(
            discord_form_values::submitted(&message(), &payload).is_err(),
            "{invalid}"
        );
    }
    for (pointer, value) in [
        ("/0/type", json!(1)),
        ("/0/component/type", json!(3)),
        ("/0/component/custom_id", json!("f00")),
        ("/0/component/custom_id", json!("private-text")),
        ("/0/component/custom_id", json!("f9")),
        ("/1/component/custom_id", json!("f0")),
        ("/1/component/values", json!(["private-write"])),
        ("/1/component/values", json!(["01"])),
        ("/1/component/values", json!(["0", "1"])),
        ("/1/component/values", json!(["2"])),
        ("/0/component/value", Value::Null),
        ("/0/component/value", json!("")),
    ] {
        let mut payload = values();
        *payload.pointer_mut(pointer).unwrap() = value;
        assert!(
            discord_form_values::submitted(&message(), &payload).is_err(),
            "{pointer}"
        );
    }
    let mut absent = values();
    absent.as_array_mut().unwrap().remove(0);
    assert!(discord_form_values::submitted(&message(), &absent).is_err());
    let mut extra = values();
    let duplicate = extra[0].clone();
    extra.as_array_mut().unwrap().push(duplicate);
    assert!(discord_form_values::submitted(&message(), &extra).is_err());
}
#[test]
fn discord_modal_native_eligibility_is_bounded_without_changing_neutral_forms() {
    let base = message();
    for count in [1, 5, 6] {
        let mut candidate = base.clone();
        let Block::Form { fields, .. } = &mut candidate.blocks[0] else {
            panic!()
        };
        let field = fields[0].clone();
        *fields = (0..count)
            .map(|i| {
                let mut f = field.clone();
                f.id = format!("f{i}");
                f
            })
            .collect();
        candidate.validate().unwrap();
        assert_eq!(discord_form::schema(&candidate).is_ok(), count <= 5);
    }
    for chars in [45, 46] {
        let mut candidate = base.clone();
        let Block::Form { fields, .. } = &mut candidate.blocks[0] else {
            panic!()
        };
        fields[0].label = "界".repeat(chars);
        assert_eq!(discord_form::schema(&candidate).is_ok(), chars == 45);
    }
    let mut mixed = base.clone();
    mixed.blocks.extend(
        serde_json::from_value::<cmaeg_core::message::OutboundMessage>(
            json!({"blocks":[{"type":"buttons","id":"b","options":[{"id":"x","label":"X"}]}]}),
        )
        .unwrap()
        .blocks,
    );
    assert!(discord_form::schema(&mixed).is_err());
    let mut duplicate = base.clone();
    duplicate.blocks.push(base.blocks[0].clone());
    assert!(discord_form::schema(&duplicate).is_err());
    let mut duplicates = base;
    let Block::Form { fields, .. } = &mut duplicates.blocks[0] else {
        panic!()
    };
    let FormFieldKind::Choice { options } = &mut fields[1].kind else {
        panic!()
    };
    options[1].id = options[0].id.clone();
    assert!(discord_form::schema(&duplicates).is_err());
}
