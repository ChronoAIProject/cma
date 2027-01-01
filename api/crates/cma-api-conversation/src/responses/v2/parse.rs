use crate::replay_rules::{
    response_create_plan, response_metadata_fits, response_predecessor, response_text_parts,
    DecodedConversation, DecodedInputMessage, DecodedInputPart, DecodedMessageText,
    DecodedResponseInput, DecodedResponseOptions, PreviousResponseRefusal,
    ResponseConversationRefusal, ResponseCreateRefusal,
};
use axum::response::Response;
use cma_conversation_service::agent_command_service::CommandSubmission;
use layer2_core::sandbox::agent_io::AgentInputPolicy as _;
use layer2_core::sandbox::task_acceptance::TaskAcceptanceIntentPolicy as _;
use layer2_core::{
    sandbox::agent_io::{AgentCommand, AgentContent, AgentInput, AgentInputOrder, AnswerContext},
    AgentId,
};
use serde_json::Value;
use std::collections::BTreeMap;

fn refusal(field: &str, code: &str, message: &str) -> Box<Response> {
    Box::new(super::error::field(field, code, message))
}

// formal: blocked — serde_json::Value and serde_json::from_value decode the request. Layer 2 applies its canonical input and AnswerContext. | replay_rules::response_create_plan | replay_rules::response_metadata_fits | replay_rules::response_text_parts | replay_rules::response_predecessor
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
    let fields: Vec<_> = body.keys().map(String::as_str).collect();
    let options = response_create_plan(DecodedResponseOptions {
        fields: &fields,
        has_previous_response: body
            .get("previous_response_id")
            .is_some_and(|value| !value.is_null()),
        path_agent: alias.as_ref().map(AgentId::as_str),
        conversation: body.get("conversation").map(decode_conversation),
        stream: body.get("stream").map(Value::as_bool),
        model: body.get("model").map(Value::as_str),
        store: body.get("store").map(Value::as_bool),
    })
    .map_err(create_options_error)?;
    let conversation = AgentId(options.agent.to_owned());
    let requested_model = options.model.map(str::to_owned);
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
    let pair_lengths: Vec<_> = metadata
        .iter()
        .map(|(key, value)| (key.chars().count(), value.chars().count()))
        .collect();
    if !response_metadata_fits(&pair_lengths) {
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

// formal: no decision — Project Serde's decoded conversation shape, field count and optional string ID.
fn decode_conversation(value: &Value) -> DecodedConversation<'_> {
    match value {
        Value::String(id) => DecodedConversation::Text(id),
        Value::Object(object) => DecodedConversation::Object {
            fields: object.len(),
            id: object.get("id").and_then(Value::as_str),
        },
        _ => DecodedConversation::Invalid,
    }
}

// formal: no decision — Render the exact public error corresponding to the verified request refusal.
fn create_options_error(reason: ResponseCreateRefusal<'_>) -> Box<Response> {
    match reason {
        ResponseCreateRefusal::Previous(reason) => {
            let code = match reason {
                PreviousResponseRefusal::ConversationConflict => "conversation_previous_response_conflict",
                PreviousResponseRefusal::Unsupported => "previous_response_unsupported",
            };
            refusal("previous_response_id", code, "Use conversation on every turn. previous_response_id continuation is unsupported and cannot be combined with conversation.")
        }
        ResponseCreateRefusal::Field(field) => refusal(field, "responses_field_unsupported", "This field is outside the streaming Responses subset; execution configuration belongs to the pinned Agent Profile."),
        ResponseCreateRefusal::Stream => refusal("stream", "stream_required", "Response creation requires stream: true."),
        ResponseCreateRefusal::Conversation(reason) => {
            let (code, message) = match reason {
                ResponseConversationRefusal::Required => ("conversation_required", "conversation must name an existing Agent."),
                ResponseConversationRefusal::Invalid => ("invalid_conversation", "conversation must be an Agent ID or an object containing its id."),
                ResponseConversationRefusal::AliasMismatch => ("conversation_alias_mismatch", "conversation must match the Agent selected by the URL."),
            };
            refusal("conversation", code, message)
        }
        ResponseCreateRefusal::Model => refusal("model", "invalid_model", "model must be a non-empty string when supplied."),
        ResponseCreateRefusal::Store => refusal("store", "store_required", "Responses are durable; only store: true is supported."),
    }
}

// formal: blocked — serde_json::Value supplies the decoded shape and Layer 2 AgentInput::canonical checks runtime limits. | replay_rules::response_text_parts
fn text_input(value: Value) -> Result<AgentInput, Box<Response>> {
    let invalid = || {
        refusal("input", "invalid_response_input", "input must be non-empty text or exactly one user message containing text/input_text parts.")
    };

    let parts;
    let decoded = match &value {
        Value::String(text) => DecodedResponseInput::Text(text),
        Value::Array(messages) => {
            let first = if let Some(message) = messages.first().and_then(Value::as_object) {
                let content = match message.get("content") {
                    Some(Value::String(content)) => DecodedMessageText::Text(content),
                    Some(Value::Array(items)) => {
                        parts = items.iter().map(decode_input_part).collect::<Vec<_>>();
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
    let texts = response_text_parts(decoded).ok_or_else(invalid)?;
    AgentInput {
        content: texts
            .into_iter()
            .map(|text| AgentContent::Text {
                text: text.to_owned(),
            })
            .collect(),
        task_acceptance: None,
    }
    .canonical()
    .map_err(|_| invalid())
}

// formal: no decision — Project the original field count and raw optional string values from Serde.
fn decode_input_part(value: &Value) -> DecodedInputPart<'_> {
    match value.as_object() {
        Some(part) => DecodedInputPart {
            fields: part.len(),
            kind: part.get("type").and_then(Value::as_str),
            text: part.get("text").and_then(Value::as_str),
        },
        None => DecodedInputPart {
            fields: 0,
            kind: None,
            text: None,
        },
    }
}
