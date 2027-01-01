//! Retained observation data and Store effects shared with Conversation Service.

use super::AgentReadError;
use crate::{resource_access::ResourceAccessSnapshot, AgentId};
use tokio::time::Instant;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AgentObservationToken {
    pub agent_id: AgentId,
    pub created_at: String,
    pub instance_id: String,
    pub epoch: u64,
}

pub struct AgentObservationRefresh {
    pub token: AgentObservationToken,
    pub until: Instant,
    /// None means another claimed refresh has not yet reached its next slot.
    pub snapshot: Option<Result<ResourceAccessSnapshot, AgentReadError>>,
}

#[derive(Clone)]
pub struct ObservedCommand {
    pub record: super::agent_io::AdmittedAgentCommand,
    pub review_required: bool,
}

#[async_trait::async_trait]
pub trait AgentObservationStore: Send + Sync {
    fn ready(&self) -> bool;
    async fn source_generation(
        &self,
        agent: &super::Agent,
    ) -> Result<Option<Vec<u8>>, super::store::SandboxStoreError>;
    /// Bind reusable output evidence to its independently published projection
    /// generation and current integrity state as well as the aggregate.
    async fn output_generation(
        &self,
        agent: &super::Agent,
    ) -> Result<Option<Vec<u8>>, super::store::SandboxStoreError> {
        self.source_generation(agent).await
    }
    async fn commands(
        &self,
        _ids: &[crate::ids::AgentResponseId],
    ) -> Result<Vec<Result<ObservedCommand, AgentReadError>>, AgentReadError> {
        Err(unavailable())
    }
    /// Current read custody and resource facts for release requests only. No
    /// earlier observation is permission to release a later buffered result.
    async fn fresh(
        &self,
        tokens: &[AgentObservationToken],
    ) -> Result<Vec<Result<ResourceAccessSnapshot, AgentReadError>>, AgentReadError>;
    /// Atomically claim periodic slots, renew exact read epochs, then read fresh
    /// facts for the claimed cohort. Successors retain the next-refresh bound.
    async fn refresh(
        &self,
        tokens: &[AgentObservationToken],
    ) -> Result<Vec<AgentObservationRefresh>, AgentReadError>;
}

// formal: no decision — Return the original unavailable shared-observation error.
pub(super) fn unavailable() -> AgentReadError {
    AgentReadError::Unavailable(
        "shared observation unavailable; reconnect from acknowledged progress".into(),
    )
}
