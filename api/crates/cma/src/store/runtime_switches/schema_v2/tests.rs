use mongodb::bson::Bson;

use super::*;

#[test]
fn expansion_keeps_the_original_validator_and_recognizes_partial_retry() {
    let fixtures: serde_json::Value =
        serde_json::from_str(include_str!("v1_validators.json")).unwrap();
    for (name, key) in [(SETTINGS, "settings"), (CHANGES, "changes")] {
        let old = Bson::try_from(fixtures[key].clone()).unwrap();
        let expanded = expansion(name, old.as_document().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(expanded.get_array("$or").unwrap()[0], old);
        assert_eq!(expansion(name, &expanded), Ok(None));

        let mut altered = expanded;
        altered.get_array_mut("$or").unwrap()[1] = Bson::Document(doc! {});
        assert!(expansion(name, &altered).is_err());
    }
    let old = Bson::try_from(fixtures["checkpoints"].clone()).unwrap();
    assert_eq!(expansion(CHECKPOINTS, old.as_document().unwrap()), Ok(None));
    assert!(expansion(CHECKPOINTS, &doc! {}).is_err());
}

#[test]
fn v2_key_is_stored_as_a_scalar_even_when_it_contains_periods() {
    let validator = validator_v2(SETTINGS);
    let decision_key = validator
        .get_document("$jsonSchema")
        .unwrap()
        .get_document("properties")
        .unwrap()
        .get_document("decisions")
        .unwrap()
        .get_document("items")
        .unwrap()
        .get_document("properties")
        .unwrap()
        .get_document("key")
        .unwrap()
        .get_array("enum")
        .unwrap();
    assert!(decision_key.contains(&Bson::String(
        "CHRONO_TASK_EXPERIENCE_POLICY.capabilities.tool_exit_codes".into()
    )));
}
