#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("external_event_spec.rs");

use crate::ConversationValueError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_EXTERNAL_EVENT_BYTES: usize = 1_048_576;

/// Immutable external event data admitted with an input. The interface owns the
/// payload schema; the core retains every field without projecting or fetching it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ExternalEventContext<Payload = serde_json::Value> {
    /// Selected by the provider adapter after authenticating the source event.
    /// The original transport conversation remains immutable in `payload`.
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub provider_conversation_id: Option<String>,
    pub source_id: String,
    pub conversation_id: String,
    pub event_id: String,
    pub reference: String,
    pub payload: Payload,
}

impl ExternalEventContext {
    // formal: core — Require nonblank text without control characters within each byte limit and an object that serializes to at most 1,048,576 bytes. | sandbox::agent_io::external_event::validate_event_fields
    pub fn validate(&self) -> Result<(), ConversationValueError> {
        validate_event_fields(
            EventText {
                source: &self.source_id,
                provider: self.provider_conversation_id.as_deref(),
                conversation: &self.conversation_id,
                event: &self.event_id,
                reference: &self.reference,
            },
            || self.payload.is_object(),
            || {
                serde_json::to_vec(&self.payload)
                    .ok()
                    .map(|bytes| bytes.len())
            },
        )
        .map_err(|()| {
            ConversationValueError::InvalidRequest("external event context is invalid".into())
        })
    }

    // formal: core — Prefix the verbatim stored reference for runtime input. | sandbox::agent_io::external_event::render_runtime_reference
    pub fn runtime_reference(&self) -> String {
        render_runtime_reference(&self.reference)
    }
}

// Rule — Return two newlines, the event_ref label and one space, followed by the reference verbatim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_reference_text(reference, result@)))]
pub fn render_runtime_reference(reference: &str) -> String {
    let mut rendered = String::new();
    rendered.push_str("\n\nevent_ref: ");
    rendered.push_str(reference);
    rendered
}

// Rule — Check every required text field and the optional provider ID, then accept only a JSON object that serializes within the payload byte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(r => requires payload_checks_ready(&text, object, encode), ensures event_result(&text, object, encode, r)))]
pub fn validate_event_fields<Object, Encode>(
    text: EventText<'_>,
    object: Object,
    encode: Encode,
) -> Result<(), ()>
where
    Object: FnOnce() -> bool,
    Encode: FnOnce() -> Option<usize>,
{
    if !external_event_text_allowed(ExternalEventField::Identifier, text.source)
        || match text.provider {
            Some(value) => !external_event_text_allowed(ExternalEventField::Identifier, value),
            None => false,
        }
        || !external_event_text_allowed(ExternalEventField::Identifier, text.conversation)
        || !external_event_text_allowed(ExternalEventField::Identifier, text.event)
        || !external_event_text_allowed(ExternalEventField::Reference, text.reference)
        || !object()
    {
        return Err(());
    }

    match encode() {
        Some(bytes) if external_event_bytes_allowed(ExternalEventField::Payload, bytes) => Ok(()),
        _ => Err(()),
    }
}

// formal: core — Serialize the ordered authority, conversation, and event tuple and hash the bytes as lowercase hexadecimal. | sandbox::agent_io::external_event::external_event_key_inputs
pub fn external_event_key(authority: &str, conversation: &str, event: &str) -> String {
    let inputs = external_event_key_inputs(authority, conversation, event);
    let bytes = serde_json::to_vec(&inputs).expect("string tuple is serializable");
    format!("{:x}", Sha256::digest(bytes))
}

// Rule — The tuple contains the original authority, conversation, and event text in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures external_event_key_fields(authority, conversation, event, r)))]
pub fn external_event_key_inputs<'a>(
    authority: &'a str,
    conversation: &'a str,
    event: &'a str,
) -> (&'a str, &'a str, &'a str) {
    (authority, conversation, event)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ExternalEventField {
    Identifier,
    Reference,
    Payload,
}

// Rule — Allow at most 512 bytes per identifier, 4096 bytes per reference, and 1,048,576 bytes per serialized payload.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures external_event_length(field, bytes, r)))]
pub fn external_event_bytes_allowed(field: ExternalEventField, bytes: usize) -> bool {
    let limit = match field {
        ExternalEventField::Identifier => 512,
        ExternalEventField::Reference => 4096,
        ExternalEventField::Payload => MAX_EXTERNAL_EVENT_BYTES,
    };
    bytes <= limit
}

// Rule — A text field must fit its byte limit, contain a non-whitespace scalar, and contain no control scalar.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures event_text(field, value, r)))]
pub fn external_event_text_allowed(field: ExternalEventField, value: &str) -> bool {
    let bytes = value.as_bytes();
    if !external_event_bytes_allowed(field, bytes.len()) {
        return false;
    }

    let mut nonblank = false;
    let mut scalars = value.chars();
    #[cfg_attr(
        verus_keep_ghost,
        verus_spec(
            invariant
                event_text_prefix(value@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars), nonblank),
                external_event_length(field, bytes.len(), true),
                bytes@ == value.spec_bytes(),
            decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars).len()
        )
    )]
    loop {
        let Some(scalar) = scalars.next() else {
            return nonblank;
        };
        // Unicode Cc has the two permanently fixed ranges used by char::is_control.
        if matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}') {
            return false;
        }
        nonblank = nonblank || !scalar.is_whitespace();
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct EventText<'a> {
    pub source: &'a str,
    pub provider: Option<&'a str>,
    pub conversation: &'a str,
    pub event: &'a str,
    pub reference: &'a str,
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl<Payload: serde::Serialize> serde::Serialize for ExternalEventContext<Payload> { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de, Payload: serde::Deserialize<'de>> serde::Deserialize<'de> for ExternalEventContext<Payload> { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
