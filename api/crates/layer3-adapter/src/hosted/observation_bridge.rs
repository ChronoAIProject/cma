use cma_sandbox_adapter::hosted_observations::{legacy_observation, OwnedObservation};
use serde_json::Value;

// formal: blocked — Forward the original extension to the legacy decoder. | Serde JSON and Layer 3 conversation enum | The Adapter applies the proved observation rules before materializing the exact update. | hosted::acp_observations::tests::observation_decoding_never_guesses_usage_and_ignores_unrelated_metadata
pub(super) fn observation(value: &Value) -> Option<crate::ConversationUpdate> {
    legacy_observation(value).map(into_update)
}

// formal: blocked — Carry the selected observation into the original conversation update. | Layer 3 conversation enum | Preserve the exact Contract value from the proved metadata or usage route. | hosted::observation_retention::tests::borrowed_selection_preserves_metadata_usage_and_malformed_extension_behavior
pub(super) fn into_update(value: OwnedObservation) -> crate::ConversationUpdate {
    match value {
        OwnedObservation::Metadata(value) => crate::ConversationUpdate::Metadata(value),
        OwnedObservation::Usage(value) => crate::ConversationUpdate::Usage(value),
    }
}

#[cfg(test)]
use crate::{
    ConversationDescriptionInput, ConversationDescriptionSource,
    ConversationUpdate, ConversationUsage,
};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn observation_decoding_never_guesses_usage_and_ignores_unrelated_metadata() {
        let value = serde_json::json!({"sessionUpdate":"usage_update","used":50,"size":100,"_meta":{"cma":{"usageSnapshot":{"turnId":"t","inputTokens":30,"outputTokens":5,"lastInputTokens":20,"lastOutputTokens":2,"contextUsed":22,"contextWindow":100}}}});
        assert!(matches!(
            observation(&value),
            Some(ConversationUpdate::Usage(ConversationUsage {
                input_tokens: 30,
                output_tokens: 5,
                ..
            }))
        ));
        let mut invalid = value.clone();
        invalid["_meta"]["cma"]["usageSnapshot"]["inputTokens"] = serde_json::json!(-1);
        assert!(observation(&invalid).is_none());
        assert!(observation(
            &serde_json::json!({"sessionUpdate":"usage_update","used":100,"size":200})
        )
        .is_none());
        assert!(observation(&serde_json::json!({"sessionUpdate":"session_info_update","_meta":{"other":{"cwd":"/different"}}})).is_none());
    }
}

#[cfg(test)]
mod provenance_tests {
    use super::*;

    #[test]
    fn observation_preserves_exact_input_evidence_without_guessing_missing_source() {
        let mut value = serde_json::json!({"sessionUpdate":"session_info_update","_meta":{"cma":{"runtimeMetadata":{
            "description":"Setup exact input", "descriptionSource":"prompt_preview",
            "descriptionInput":"Setup exact\ninput", "descriptionInputPosition":"first"
        }}}});
        let Some(ConversationUpdate::Metadata(metadata)) = observation(&value) else {
            panic!("metadata")
        };
        assert_eq!(
            metadata.description_source,
            Some(ConversationDescriptionSource::PromptPreview)
        );
        assert_eq!(
            metadata.description_input,
            Some(ConversationDescriptionInput::First(
                "Setup exact\ninput".into()
            ))
        );
        value["_meta"]["cma"]["runtimeMetadata"]
            .as_object_mut()
            .unwrap()
            .remove("descriptionSource");
        let Some(ConversationUpdate::Metadata(metadata)) = observation(&value) else {
            panic!("metadata")
        };
        assert_eq!(metadata.description_source, None);
    }
}
