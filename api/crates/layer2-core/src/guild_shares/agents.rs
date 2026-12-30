//! The Agent facts a share depends on, read through the existing Agent store.
use super::GuildShareError;
use crate::{
    sandbox::{
        store::{AgentStore, SandboxStore},
        Agent, AgentStatus,
    },
    AgentId, SubjectId,
};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentPresence {
    Present,
    Deleting,
    Deleted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentFacts {
    pub owner: SubjectId,
    pub presence: AgentPresence,
    /// A turn is running or admitted input still waits for one.
    pub turn_open: bool,
    /// A turn is running, whatever waits behind it.
    pub turn_running: bool,
    /// The running turn, while it waits for an approval.
    pub awaiting_approval: Option<u64>,
}

impl AgentFacts {
    /// Whether an Agent that was replaced in a share still holds it: its
    /// record remains and its work has not finished.
    pub fn holds_handover(&self) -> bool {
        self.presence != AgentPresence::Deleted && self.turn_open
    }

    pub fn of(agent: &Agent) -> Self {
        let running = agent.conversation.active_turn.is_some()
            || matches!(
                agent.status,
                AgentStatus::Working | AgentStatus::WaitingApproval
            );
        Self {
            owner: agent.owner.clone(),
            presence: match agent.status {
                AgentStatus::Deleting => AgentPresence::Deleting,
                AgentStatus::Deleted => AgentPresence::Deleted,
                _ => AgentPresence::Present,
            },
            turn_open: running || !agent.conversation.queued_messages.is_empty(),
            turn_running: running,
            awaiting_approval: agent
                .conversation
                .active_turn
                .filter(|_| matches!(agent.status, AgentStatus::WaitingApproval)),
        }
    }
}

#[async_trait::async_trait]
pub trait GuildShareAgents: Send + Sync {
    /// `Ok(None)` is proof that no Agent record exists. A read that fails is
    /// an error and never stands in for absence.
    async fn facts(&self, id: &AgentId) -> Result<Option<AgentFacts>, GuildShareError>;

    /// Agents in the same Sandbox share one credential boundary.
    async fn approval_key_allowed(
        &self,
        _owner: &SubjectId,
        _id: &AgentId,
        _key: &str,
        _hash: &str,
    ) -> Result<bool, GuildShareError> {
        Ok(false)
    }
}

pub struct StoredAgents<S: ?Sized>(pub Arc<S>);

#[async_trait::async_trait]
impl<S: AgentStore + SandboxStore + ?Sized> GuildShareAgents for StoredAgents<S> {
    async fn approval_key_allowed(
        &self,
        owner: &SubjectId,
        id: &AgentId,
        key: &str,
        hash: &str,
    ) -> Result<bool, GuildShareError> {
        let agent = self
            .0
            .get_agent(id)
            .await
            .map_err(|_| GuildShareError::Unavailable)?
            .filter(|agent| &agent.owner == owner && agent.id == *id)
            .ok_or(GuildShareError::NotFound)?;
        self.0
            .approval_key_allowed(&agent.sandbox_id, key, Some(hash))
            .await
            .map_err(|_| GuildShareError::Unavailable)
    }

    async fn facts(&self, id: &AgentId) -> Result<Option<AgentFacts>, GuildShareError> {
        self.0
            .get_agent(id)
            .await
            .map(|agent| agent.as_ref().map(AgentFacts::of))
            .map_err(|_| GuildShareError::Unavailable)
    }
}
