use super::field_refusal;
use crate::replay_rules::{
    legacy_field, legacy_input, legacy_options, response_metadata_count_fits,
    response_metadata_pair_fits, response_nonblank, DecodedInputMessage, DecodedInputPart,
    DecodedMessageText, DecodedResponseInput, ResponseOptionRefusal,
};
use axum::response::Response;
use layer2_core::AgentId;
use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub(super) struct ParsedRequest {
    pub conversation: AgentId,
    pub input: String,
    pub metadata: BTreeMap<String, String>,
    pub previous_response_id: Option<String>,
}

// formal: core — Keep the fixed field refusal order and the original decoded input and option precedence. | replay_rules::legacy_field
pub(super) fn parse(body: Value) -> Result<ParsedRequest, Box<Response>> {
    let Value::Object(mut body) = body else {
        return Err(refusal("body", "A response request must be a JSON object."));
    };
    let keys: Vec<_> = body.keys().map(String::as_str).collect();
    if let Some((index, rank)) = legacy_field(&keys) {
        let field = keys[index];
        let detail = match rank {
            0..=3 => format!("The Responses chat subset does not accept '{field}'."),
            4..=7 => "Background execution and stream resume are not available in the Responses chat subset.".into(),
            _ => format!("The Responses chat subset does not recognise '{field}'."),
        };
        return Err(refusal(field, &detail));
    }
    let conversation = match body.remove("conversation") {
        Some(Value::String(value)) if response_nonblank(Some(&value)).is_some() => AgentId(value),
        _ => {
            return Err(refusal(
                "conversation",
                "conversation is required and must be a Agent conversation identifier; stateless responses are unavailable.",
            ))
        }
    };
    let input = match body.remove("input") {
        Some(value) => parse_input(value)?,
        None => {
            return Err(refusal(
                "input",
                "input is required and must contain exactly one user message.",
            ))
        }
    };
    match legacy_options(
        body.get("stream").map(Value::as_bool),
        body.get("model").map(Value::as_str),
        body.get("store").map(Value::as_bool),
    ) {
        Ok(()) => {}
        Err(ResponseOptionRefusal::Stream) => return Err(refusal(
            "stream", "stream: true is required; non-streaming responses are unavailable in v1.",
        )),
        Err(ResponseOptionRefusal::Model) => return Err(refusal(
                "model",
                "model, when supplied, must be a string; CMA uses the Agent's configured conversation model.",
            )),
        Err(ResponseOptionRefusal::Store) => return Err(refusal(
                "store",
                "store: false is unavailable because chat responses are durable conversation projections.",
            )),
    }
    let metadata = match body.remove("metadata") {
        None | Some(Value::Null) => BTreeMap::new(),
        Some(Value::Object(values)) => parse_metadata(values)?,
        Some(_) => {
            return Err(refusal(
                "metadata",
                "metadata must be an object whose keys and values are strings.",
            ))
        }
    };
    let previous_response_id = match body.remove("previous_response_id") {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) => Some(value),
        Some(_) => {
            return Err(refusal(
                "previous_response_id",
                "previous_response_id must be a response identifier or null.",
            ))
        }
    };
    Ok(ParsedRequest {
        conversation,
        input,
        metadata,
        previous_response_id,
    })
}

// formal: core — Apply the single user message and single input text part rules. | replay_rules::legacy_input
fn parse_input(value: Value) -> Result<String, Box<Response>> {
    let parts;
    let decoded = match &value {
        Value::String(text) => DecodedResponseInput::Text(text),
        Value::Array(messages) => {
            let first = if let Some(message) = messages.first().and_then(Value::as_object) {
                let content = match message.get("content") {
                    Some(Value::String(text)) => DecodedMessageText::Text(text),
                    Some(Value::Array(items)) => {
                        parts = items
                            .iter()
                            .map(|item| DecodedInputPart {
                                fields: item.as_object().map_or(0, Map::len),
                                kind: item.get("type").and_then(Value::as_str),
                                text: item.get("text").and_then(Value::as_str),
                            })
                            .collect::<Vec<_>>();
                        DecodedMessageText::Parts(&parts)
                    }
                    _ => DecodedMessageText::Invalid,
                };
                Some(DecodedInputMessage {
                    fields: message.len(),
                    role: message.get("role").and_then(Value::as_str),
                    kind: message.get("type").map(Value::as_str),
                    content,
                })
            } else {
                None
            };
            DecodedResponseInput::Messages {
                count: messages.len(),
                first,
            }
        }
        _ => DecodedResponseInput::Invalid,
    };
    legacy_input(decoded)
        .map(str::to_owned)
        .ok_or_else(input_refusal)
}

// formal: no decision — Return the fixed user input refusal.
fn input_refusal() -> Box<Response> {
    refusal(
        "input",
        "input must be a non-empty string or an array containing exactly one user message with text content.",
    )
}

// formal: core — Enforce the pair count and the original key and value character limits. | replay_rules::response_metadata_pair_fits
fn parse_metadata(values: Map<String, Value>) -> Result<BTreeMap<String, String>, Box<Response>> {
    if !response_metadata_count_fits(values.len()) {
        return Err(refusal(
            "metadata",
            "metadata accepts at most 16 string pairs.",
        ));
    }
    let mut metadata = BTreeMap::new();
    for (key, value) in values {
        let Value::String(value) = value else {
            return Err(refusal(
                "metadata",
                "metadata keys and values must be strings.",
            ));
        };
        if !response_metadata_pair_fits(key.chars().count(), value.chars().count()) {
            return Err(refusal(
                "metadata",
                "metadata keys accept at most 64 characters and values at most 512 characters.",
            ));
        }
        metadata.insert(key, value);
    }
    Ok(metadata)
}

// formal: no decision — Render the original field and detail.
fn refusal(field: &str, detail: &str) -> Box<Response> {
    Box::new(field_refusal(field, detail))
}
