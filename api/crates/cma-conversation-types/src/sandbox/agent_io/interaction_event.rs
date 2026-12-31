#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("interaction_event_spec.rs");

use super::external_event::external_event_key_inputs;
use super::interaction_command::command_external_event;
use super::{external_event_key, AgentCommandEnvelope, ExternalEventContext};

impl AgentCommandEnvelope {
    /// Permanent event identity is independent of key rotation and admission keys.
    // formal: core — Derive the event identity from this envelope and its earliest event. | SHA-256 serializer | Hash the checked authority and event tuple without combining any other source. | sandbox::agent_io::interaction_event::envelope_event_key_inputs
    pub fn external_event_key(&self) -> Option<String> {
        envelope_event_key_inputs(self).map(|(authority, conversation, event)| {
            external_event_key(authority, conversation, event)
        })
    }
}

// Rule — Select the original authority, conversation and event of the earliest event in this envelope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures envelope_event_key_rule(envelope, result)))]
pub fn envelope_event_key_inputs<V, M, P>(
    envelope: &AgentCommandEnvelope<ExternalEventContext<V>, M, P>,
) -> Option<(&str, &str, &str)> {
    let context = command_external_event(&envelope.command)?;
    let key = external_event_key_inputs(
        &envelope.authorization.authority_id,
        &context.conversation_id,
        &context.event_id,
    );
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(selected_key_context(envelope, *context, key));
        assert(any_key_context(envelope, key));
    }
    Some(key)
}
