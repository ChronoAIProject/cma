use super::AgentCommandEnvelope;

pub use cma_conversation_types::sandbox::agent_io::{
    external_event_key, ExternalEventContext, MAX_EXTERNAL_EVENT_BYTES,
};

impl AgentCommandEnvelope {
    /// Permanent event identity is independent of key rotation and admission keys.
    pub fn external_event_key(&self) -> Option<String> {
        self.command.external_event().map(|context| {
            external_event_key(
                &self.authorization.authority_id,
                &context.conversation_id,
                &context.event_id,
            )
        })
    }
}
