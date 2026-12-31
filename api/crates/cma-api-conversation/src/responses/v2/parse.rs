use layer2_core::sandbox::agent_io::AgentInputPolicy as _;
use layer2_core::sandbox::task_acceptance::TaskAcceptanceIntentPolicy as _;
use crate::replay_rules::{
    input_text_kind, previous_response, response_conversation, response_creation_field_allowed,
    response_message_count_fits, response_metadata_count_fits, response_metadata_pair_fits,
    response_model, response_predecessor, response_true_flag, user_message_input,
    PreviousResponseRefusal, ResponseConversationRefusal,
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

// formal: blocked — serde_json::Value, serde_json::from_value and Layer 2 AnswerContext::bind surround the checked creation, continuation, alias, metadata, model, flag and predecessor rules. | responses_v2_creation_shape_keeps_field_and_flag_refusals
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
    if let Err(reason) = previous_response(
        body.get("previous_response_id")
            .is_some_and(|value| !value.is_null()),
        body.contains_key("conversation"),
        alias.is_some(),
    ) {
        let code = match reason {
            PreviousResponseRefusal::ConversationConflict => {
                "conversation_previous_response_conflict"
            }
            PreviousResponseRefusal::Unsupported => "previous_response_unsupported",
        };
        return Err(refusal("previous_response_id", code, "Use conversation on every turn. previous_response_id continuation is unsupported and cannot be combined with conversation."));
    }
    for field in body.keys() {
        if !response_creation_field_allowed(field) {
            return Err(refusal(field, "responses_field_unsupported", "This field is outside the streaming Responses subset; execution configuration belongs to the pinned Agent Profile."));
        }
    }
    if !response_true_flag(
        body.remove("stream")
            .map(|value| value == Value::Bool(true)),
        true,
    ) {
        return Err(refusal(
            "stream",
            "stream_required",
            "Response creation requires stream: true.",
        ));
    }
    let requested_conversation = body.remove("conversation");
    let body_id = requested_conversation.as_ref().map(|value| {
        let id = match value {
            Value::String(id) => Some(id.as_str()),
            Value::Object(object) if object.len() == 1 => object.get("id").and_then(Value::as_str),
            _ => None,
        };
        id.filter(|id| !id.trim().is_empty())
    });
    let conversation = response_conversation(body_id, alias.as_ref().map(AgentId::as_str))
        .map(|id| AgentId(id.to_owned()))
        .map_err(|reason| {
            let (code, message) = match reason {
                ResponseConversationRefusal::Required => (
                    "conversation_required",
                    "conversation must name an existing Agent.",
                ),
                ResponseConversationRefusal::Invalid => (
                    "invalid_conversation",
                    "conversation must be an Agent ID or an object containing its id.",
                ),
                ResponseConversationRefusal::AliasMismatch => (
                    "conversation_alias_mismatch",
                    "conversation must match the Agent selected by the URL.",
                ),
            };
            refusal("conversation", code, message)
        })?;
    let requested_model = response_model(body.remove("model").map(|value| match value {
        Value::String(model) if !model.trim().is_empty() => Some(model),
        _ => None,
    }))
    .map_err(|_| {
        refusal(
            "model",
            "invalid_model",
            "model must be a non-empty string when supplied.",
        )
    })?;
    if !response_true_flag(
        body.remove("store").map(|value| value == Value::Bool(true)),
        false,
    ) {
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
    let predecessor = response_predecessor(
        body.remove("after_turn_sequence")
            .as_ref()
            .map(Value::as_u64),
        body.contains_key("answer_context"),
    )
    .map_err(|_| {
        refusal(
            "after_turn_sequence",
            "invalid_after_turn_sequence",
            "Supply a positive Turn sequence without answer_context.",
        )
    })?;
    let order = match predecessor {
        Some(turn_sequence) => AgentInputOrder::AfterLatestTurn { turn_sequence },
        None => AgentInputOrder::Append,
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

// formal: blocked — serde_json::Value supplies the decoded input to the checked count, message and part rules before Layer 2 AgentInput::canonical. | responses_v2_checks_decoded_metadata_and_message_before_turn_order
fn text_input(value: Value) -> Result<AgentInput, Box<Response>> {
    let invalid = || {
        refusal("input", "invalid_response_input", "input must be non-empty text or exactly one user message containing text/input_text parts.")
    };
    let content = match value {
        Value::String(text) => vec![AgentContent::Text { text }],
        Value::Array(mut items) if response_message_count_fits(items.len()) => {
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
