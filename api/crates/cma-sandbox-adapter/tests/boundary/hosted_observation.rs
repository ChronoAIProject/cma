use cma_sandbox_adapter::hosted_observation_policy::hosted_observation_storage;
use cma_sandbox_adapter::hosted_observation_retention::{observation_weight, retained_observation};
use cma_sandbox_adapter::hosted_observations::{legacy_observation, observation, OwnedObservation};
use cma_sandbox_contract::conversation_observation::{
    ConversationDescriptionInput, ConversationDescriptionSource, ConversationMetadata,
    ConversationUsage,
};
use serde_json::json;

#[test]
fn observations_check_the_actual_provider_extension() {
    let mut value = json!({"sessionUpdate":"usage_update","_meta":{"cma":{"usageSnapshot":{
        "turnId":"actual","inputTokens":1,"outputTokens":2,"lastInputTokens":3,
        "lastOutputTokens":4,"contextUsed":5,"contextWindow":6,"countersReset":true
    }}}});
    let expected = ConversationUsage {
        turn_id: "actual".into(),
        input_tokens: 1,
        output_tokens: 2,
        last_input_tokens: 3,
        last_output_tokens: 4,
        context_used: 5,
        context_window: Some(6),
        counters_reset: true,
    };
    assert!(
        matches!(observation(&value).unwrap().into_owned(), OwnedObservation::Usage(actual) if actual == expected)
    );
    assert!(
        matches!(legacy_observation(&value), Some(OwnedObservation::Usage(actual)) if actual == expected)
    );
    for field in [
        "turnId",
        "inputTokens",
        "outputTokens",
        "lastInputTokens",
        "lastOutputTokens",
        "contextUsed",
    ] {
        let mut missing = value.clone();
        missing["_meta"]["cma"]["usageSnapshot"]
            .as_object_mut()
            .unwrap()
            .remove(field);
        assert!(observation(&missing).is_none());
        assert!(legacy_observation(&missing).is_none());
    }

    let absent = ConversationMetadata::default();
    value["_meta"]["cma"]["runtimeMetadata"] = json!(null);
    assert!(
        matches!(observation(&value).unwrap().into_owned(), OwnedObservation::Metadata(actual) if actual == absent)
    );
    assert!(
        matches!(legacy_observation(&value), Some(OwnedObservation::Metadata(actual)) if actual == absent)
    );

    for (source, position, expected_source, expected_input) in [
        (
            "provider_title",
            "first",
            Some(ConversationDescriptionSource::ProviderTitle),
            Some(ConversationDescriptionInput::First("original".into())),
        ),
        (
            "prompt_preview",
            "current",
            Some(ConversationDescriptionSource::PromptPreview),
            Some(ConversationDescriptionInput::Current("original".into())),
        ),
        ("near-match", "elsewhere", None, None),
    ] {
        value["_meta"]["cma"]["runtimeMetadata"] = json!({"descriptionSource": source, "descriptionInputPosition": position, "descriptionInput":"original"});
        let expected = ConversationMetadata {
            description_source: expected_source,
            description_input: expected_input,
            ..Default::default()
        };
        assert!(
            matches!(observation(&value).unwrap().into_owned(), OwnedObservation::Metadata(actual) if actual == expected)
        );
        assert!(
            matches!(legacy_observation(&value), Some(OwnedObservation::Metadata(actual)) if actual == expected)
        );
    }
    value["sessionUpdate"] = json!("another_kind");
    assert!(observation(&value).is_none());
    assert!(legacy_observation(&value).is_none());
}

#[test]
fn retained_frame_uses_the_original_session_update() {
    let mut frame = json!({"method":"session/update","params":{"sessionId":"","update":{
        "sessionUpdate":"session_info_update","_meta":{"cma":{"runtimeMetadata":{"workingDirectory":"/original"}}}
    }}});
    assert!(retained_observation(&frame).is_some());
    frame["params"]["sessionId"] = json!(null);
    assert!(retained_observation(&frame).is_none());
    frame["params"]["sessionId"] = json!("restored");
    frame["method"] = json!("session/another");
    assert!(retained_observation(&frame).is_none());
    frame["method"] = json!("session/update");
    frame["params"]["update"] = json!(null);
    assert!(retained_observation(&frame).is_none());
}

#[test]
fn retained_observation_counts_every_retained_string() {
    let metadata = json!({"sessionUpdate":"session_info_update","_meta":{"cma":{"runtimeMetadata":{
        "workingDirectory":"abc","description":"é","descriptionInput":"12345","descriptionInputPosition":"first"
    }}}});
    let retained = observation(&metadata).unwrap();
    assert_eq!(observation_weight(&retained, 9), Some(19));
    assert_eq!(
        observation_weight(&retained, usize::MAX - 10),
        Some(usize::MAX)
    );
    assert_eq!(observation_weight(&retained, usize::MAX - 9), None);
    assert_eq!(
        hosted_observation_storage(usize::MAX, (0, 0, 0)),
        Some(usize::MAX)
    );
}
