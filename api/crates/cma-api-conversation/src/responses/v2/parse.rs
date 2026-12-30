use crate::replay_rules::{
    input_text_kind, response_metadata_count_fits, response_metadata_pair_fits, user_message_input,
};
use axum::response::Response;
use layer2_core::{
    sandbox::agent_io::{
        AgentCommand, AgentContent, AgentInput, AgentInputOrder, AnswerContext, CommandSubmission,
    },
    AgentId,
};
use serde_json::Value;
use std::collections::BTreeMap;

fn refusal(field: &str, code: &str, message: &str) -> Box<Response> {
    Box::new(super::error::field(field, code, message))
}

// formal: open — Decode fields from serde_json::Value and assemble the Layer 2 command. Metadata bounds use the checked count and pair rules.
pub(super) fn parse(
    value: Value,
    alias: Option<AgentId>,
    key: String,
) -> Result<CommandSubmission, Box<Response>> {
    let Value::Object(mut body) = value else {
        return Err(refusal(
            "body",
            "invalid_response_request",
            "A response request must be a JSON object.",
        ));
    };
    if body.contains_key("previous_response_id")
        && body.get("previous_response_id") != Some(&Value::Null)
    {
        return Err(refusal("previous_response_id", if body.contains_key("conversation") || alias.is_some() { "conversation_previous_response_conflict" } else { "previous_response_unsupported" }, "Use conversation on every turn. previous_response_id continuation is unsupported and cannot be combined with conversation."));
    }
    for field in body.keys() {
        if !matches!(
            field.as_str(),
            "conversation"
                | "previous_response_id"
                | "input"
                | "stream"
                | "metadata"
                | "event_context"
                | "answer_context"
                | "after_turn_sequence"
                | "task_acceptance"
                | "model"
                | "store"
        ) {
            return Err(refusal(field, "responses_field_unsupported", "This field is outside the streaming Responses subset; execution configuration belongs to the pinned Agent Profile."));
        }
    }
    if body.remove("stream") != Some(Value::Bool(true)) {
        return Err(refusal(
            "stream",
            "stream_required",
            "Response creation requires stream: true.",
        ));
    }
    let conversation = match body.remove("conversation") {
        None => alias.clone().ok_or_else(|| {
            refusal(
                "conversation",
                "conversation_required",
                "conversation must name an existing Agent.",
            )
        })?,
        Some(Value::String(id)) if !id.trim().is_empty() => AgentId(id),
        Some(Value::Object(mut object)) if object.len() == 1 => match object.remove("id") {
            Some(Value::String(id)) if !id.trim().is_empty() => AgentId(id),
            _ => {
                return Err(refusal(
                    "conversation",
                    "invalid_conversation",
                    "conversation must be an Agent ID or an object containing its id.",
                ))
            }
        },
        _ => {
            return Err(refusal(
                "conversation",
                "invalid_conversation",
                "conversation must be an Agent ID or an object containing its id.",
            ))
        }
    };
    if alias.as_ref().is_some_and(|id| id != &conversation) {
        return Err(refusal(
            "conversation",
            "conversation_alias_mismatch",
            "conversation must match the Agent selected by the URL.",
        ));
    }
    let requested_model = match body.remove("model") {
        None => None,
        Some(Value::String(model)) if !model.trim().is_empty() => Some(model),
        _ => {
            return Err(refusal(
                "model",
                "invalid_model",
                "model must be a non-empty string when supplied.",
            ))
        }
    };
    if body
        .remove("store")
        .is_some_and(|value| value != Value::Bool(true))
    {
        return Err(refusal(
            "store",
            "store_required",
            "Responses are durable; only store: true is supported.",
        ));
    }
    let metadata: BTreeMap<String, String> = match body.remove("metadata") {
        None | Some(Value::Null) => BTreeMap::new(),
        Some(value) => serde_json::from_value(value).map_err(|_| {
            refusal(
                "metadata",
                "invalid_metadata",
                "metadata must contain string pairs.",
            )
        })?,
    };
    if !response_metadata_count_fits(metadata.len())
        || metadata.iter().any(|(key, value)| {
            !response_metadata_pair_fits(key.chars().count(), value.chars().count())
        })
    {
        return Err(refusal(
            "metadata",
            "invalid_metadata",
            "metadata allows 16 pairs with at most 64 characters per key and 512 per value.",
        ));
    }
    let mut input = text_input(body.remove("input").unwrap_or(Value::Null))?;
    if let Some(value) = body.remove("task_acceptance") {
        let invalid = || {
            refusal(
                "task_acceptance",
                "invalid_response_input",
                "Supply a versioned task acceptance contract.",
            )
        };
        let intent: layer2_core::sandbox::task_acceptance::TaskAcceptanceIntent =
            serde_json::from_value(value).map_err(|_| invalid())?;
        input.task_acceptance = Some(intent.canonical().map_err(|_| invalid())?);
    }
    if let Some(value) = body.remove("event_context") {
        input.content.push(AgentContent::ExternalEvent {
            context: super::event_context::parse(value)?,
        });
        input = input.canonical().map_err(|_| {
            refusal(
                "event_context",
                "invalid_event_context",
                "Input and event reference exceed the runtime input limit.",
            )
        })?;
    }
    let order = match body.remove("after_turn_sequence") {
        None => AgentInputOrder::Append,
        Some(value) => {
            let turn = value.as_u64().filter(|n| (1..=i64::MAX as u64).contains(n));
            let Some(turn) = turn.filter(|_| !body.contains_key("answer_context")) else {
                return Err(refusal(
                    "after_turn_sequence",
                    "invalid_after_turn_sequence",
                    "Supply a positive Turn sequence without answer_context.",
                ));
            };
            AgentInputOrder::AfterLatestTurn {
                turn_sequence: turn,
            }
        }
    };
    let mut command = AgentCommand::Message {
        input,
        order,
        metadata,
    };
    if let Some(value) = body.remove("answer_context") {
        let invalid = || {
            refusal(
                "answer_context",
                "invalid_answer_context",
                "Supply the exact durable turn_sequence and answer_sequence.",
            )
        };
        let context: AnswerContext = serde_json::from_value(value).map_err(|_| invalid())?;
        context.bind(&mut command).map_err(|_| invalid())?;
    }
    Ok(CommandSubmission {
        agent_id: conversation,
        command,
        idempotency_key: key,
        expected_agent_revision: None,
        requested_model,
    })
}

// formal: open — Traverse serde_json::Value, apply the checked message and part rules, and canonicalize with AgentInput::canonical.
fn text_input(value: Value) -> Result<AgentInput, Box<Response>> {
    let invalid = || {
        refusal("input", "invalid_response_input", "input must be non-empty text or exactly one user message containing text/input_text parts.")
    };
    let content = match value {
        Value::String(text) => vec![AgentContent::Text { text }],
        Value::Array(mut items) if items.len() == 1 => {
            let Value::Object(mut item) = items.remove(0) else {
                return Err(invalid());
            };
            let role = item.remove("role");
            let kind = item.remove("type");
            let parts = item.remove("content");
            if !user_message_input(
                role.as_ref().and_then(Value::as_str),
                kind.as_ref().map(Value::as_str),
                !item.is_empty(),
            ) {
                return Err(invalid());
            }
            match parts {
                Some(Value::String(text)) => vec![AgentContent::Text { text }],
                Some(Value::Array(parts)) => {
                    let mut content = Vec::new();
                    for part in parts {
                        let Value::Object(mut part) = part else {
                            return Err(invalid());
                        };
                        let kind = part.remove("type");
                        let text = part.remove("text");
                        if !input_text_kind(kind.as_ref().and_then(Value::as_str), !part.is_empty())
                        {
                            return Err(invalid());
                        }
                        let Some(Value::String(text)) = text else {
                            return Err(invalid());
                        };
                        content.push(AgentContent::Text { text });
                    }
                    content
                }
                _ => return Err(invalid()),
            }
        }
        _ => return Err(invalid()),
    };
    AgentInput {
        content,
        task_acceptance: None,
    }
    .canonical()
    .map_err(|_| invalid())
}
