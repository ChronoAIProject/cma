use super::{TriggerQuickMessage, TriggerServiceError};
use crate::sandbox::Agent;
use crate::Caller;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentTriggerSource {
    pub public_id: String,
    pub title: String,
    pub revision: u32,
    pub quick_messages: Vec<TriggerQuickMessage>,
}

/// Reads the public Trigger source of an owned Agent.
#[async_trait::async_trait]
pub trait AgentTriggerSourceReader: Send + Sync {
    async fn agent_source(
        &self,
        caller: &Caller,
        agent: &Agent,
    ) -> Result<Option<AgentTriggerSource>, TriggerServiceError>;
}

impl super::Launch {
    /// A durable resolution binds the complete hierarchy, not just an Agent ID.
    pub fn resolved_agent_matches(&self, agent: &Agent) -> bool {
        self.owner == agent.owner
            && self.resolution.sandbox.id() == Some(&agent.sandbox_id)
            && self.resolution.workspace.id() == Some(&agent.workspace_id)
            && self.resolution.agent.id() == Some(&agent.id)
    }
}
