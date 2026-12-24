use super::{AgentCommand, AgentCommandEnvelope, AgentContent, AgentInput};

pub use cma_conversation_types::sandbox::agent_io::{
    external_event_key, ExternalEventContext, MAX_EXTERNAL_EVENT_BYTES,
};

impl AgentInput {
    pub fn external_event(&self) -> Option<&ExternalEventContext> {
        self.content.iter().find_map(|item| match item {
            AgentContent::ExternalEvent { context } => Some(context),
            _ => None,
        })
    }
}
impl AgentCommand {
    pub fn external_event_mut(&mut self) -> Option<&mut ExternalEventContext> {
        let input = match self {
            Self::Message { input, .. } | Self::Steer { input } => input,
            _ => return None,
        };
        input.content.iter_mut().find_map(|item| match item {
            AgentContent::ExternalEvent { context } => Some(context),
            _ => None,
        })
    }
    pub fn external_event(&self) -> Option<&ExternalEventContext> {
        match self {
            Self::Message { input, .. } | Self::Steer { input } => input.external_event(),
            _ => None,
        }
    }
}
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
