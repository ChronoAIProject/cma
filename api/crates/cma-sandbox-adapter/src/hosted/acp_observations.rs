//! Decode the provider's actual retained metadata and usage extension.
use cma_sandbox_contract::conversation_observation::{
    ConversationDescriptionInput, ConversationDescriptionSource, ConversationMetadata,
    ConversationUsage,
};
use serde_json::Value;

use super::observation_policy::{
    hosted_observation_description_input, hosted_observation_fields, hosted_observation_source,
    hosted_observation_update, hosted_observation_usage, DescriptionSource, ObservationFields,
    UsageRequired,
};

pub enum BorrowedObservation<'a> {
    Metadata {
        directory: Option<&'a str>,
        description: Option<&'a str>,
        source: Option<DescriptionSource>,
        input: Option<(&'a str, bool)>,
    },
    Usage {
        required: UsageRequired<'a>,
        context_window: Option<u64>,
        counters_reset: bool,
    },
}

pub enum OwnedObservation {
    Metadata(ConversationMetadata),
    Usage(ConversationUsage),
}

// formal: blocked — Parse the exact original provider extension from the borrowed JSON. | Serde JSON Value | Apply the checked update, extension priority, provenance and usage rules to the original typed fields. | hosted_observation::observations_check_the_actual_provider_extension
pub fn observation(value: &Value) -> Option<BorrowedObservation<'_>> {
    if !hosted_observation_update(value.get("sessionUpdate").and_then(Value::as_str)) {
        return None;
    }
    let extension = value.get("_meta")?.get("cma")?;
    match hosted_observation_fields(
        extension.get("runtimeMetadata"),
        extension.get("usageSnapshot"),
    ) {
        ObservationFields::Metadata(metadata) => {
            let text = |key| metadata.get(key).and_then(Value::as_str);
            Some(BorrowedObservation::Metadata {
                directory: text("workingDirectory"),
                description: text("description"),
                source: hosted_observation_source(text("descriptionSource")),
                input: hosted_observation_description_input(
                    text("descriptionInput"),
                    text("descriptionInputPosition"),
                ),
            })
        }
        ObservationFields::Usage(usage) => read_usage(usage),
        ObservationFields::None => None,
    }
}

// formal: blocked — Read the actual provider usage fields before constructing the retained DTO. | Serde JSON Value | Apply hosted_observation_usage to the incoming turn and each original counter. | hosted_observation::observations_check_the_actual_provider_extension
fn read_usage(usage: &Value) -> Option<BorrowedObservation<'_>> {
    let count = |key| usage.get(key).and_then(Value::as_u64);
    let required = hosted_observation_usage(
        usage.get("turnId").and_then(Value::as_str),
        (
            count("inputTokens"),
            count("outputTokens"),
            count("lastInputTokens"),
            count("lastOutputTokens"),
            count("contextUsed"),
        ),
    )?;
    Some(BorrowedObservation::Usage {
        required,
        context_window: count("contextWindow"),
        counters_reset: usage
            .get("countersReset")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

// formal: blocked — Carry the exact source into the Contract observation. | Contract observation type | Map both source variants directly after hosted_observation_source. | hosted_observation::observations_check_the_actual_provider_extension
fn description_source(source: DescriptionSource) -> ConversationDescriptionSource {
    match source {
        DescriptionSource::ProviderTitle => ConversationDescriptionSource::ProviderTitle,
        DescriptionSource::PromptPreview => ConversationDescriptionSource::PromptPreview,
    }
}

// formal: blocked — Preserve the legacy materialization of the original metadata and usage. | Serde JSON Value and owned strings | Apply the same checked decisions to the original fields after the legacy string copies. | hosted_observation::observations_check_the_actual_provider_extension
pub fn legacy_observation(value: &Value) -> Option<OwnedObservation> {
    if !hosted_observation_update(value.get("sessionUpdate").and_then(Value::as_str)) {
        return None;
    }
    let extension = value.pointer("/_meta/cma")?;
    match hosted_observation_fields(
        extension.get("runtimeMetadata"),
        extension.get("usageSnapshot"),
    ) {
        ObservationFields::Metadata(metadata) => {
            let text = |key: &str| metadata.get(key).and_then(Value::as_str).map(str::to_owned);
            Some(OwnedObservation::Metadata(ConversationMetadata {
                working_directory: text("workingDirectory"),
                description: text("description"),
                description_source: hosted_observation_source(text("descriptionSource").as_deref())
                    .map(description_source),
                description_input: text("descriptionInput").and_then(|input| {
                    let position = text("descriptionInputPosition");
                    let current =
                        hosted_observation_description_input(Some(&input), position.as_deref())?.1;
                    Some(if current {
                        ConversationDescriptionInput::Current(input)
                    } else {
                        ConversationDescriptionInput::First(input)
                    })
                }),
            }))
        }
        ObservationFields::Usage(usage) => read_usage(usage).map(BorrowedObservation::into_owned),
        ObservationFields::None => None,
    }
}

impl BorrowedObservation<'_> {
    // formal: blocked — Materialize only the selected observation with its exact fields. | Rust owned strings and Contract observation types | Carry the original checked description and usage inputs through their typed constructors. | hosted_observation::observations_check_the_actual_provider_extension
    pub fn into_owned(self) -> OwnedObservation {
        match self {
            Self::Metadata {
                directory,
                description,
                source,
                input,
            } => OwnedObservation::Metadata(ConversationMetadata {
                working_directory: directory.map(str::to_owned),
                description: description.map(str::to_owned),
                description_source: source.map(description_source),
                description_input: input.map(|(input, current)| {
                    if current {
                        ConversationDescriptionInput::Current(input.to_owned())
                    } else {
                        ConversationDescriptionInput::First(input.to_owned())
                    }
                }),
            }),
            Self::Usage {
                required,
                context_window,
                counters_reset,
            } => OwnedObservation::Usage(ConversationUsage {
                turn_id: required.turn.to_owned(),
                input_tokens: required.input,
                output_tokens: required.output,
                last_input_tokens: required.last_input,
                last_output_tokens: required.last_output,
                context_used: required.context_used,
                context_window,
                counters_reset,
            }),
        }
    }
}
