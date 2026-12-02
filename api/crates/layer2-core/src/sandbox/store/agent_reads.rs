use async_trait::async_trait;

use crate::ids::SubjectId;
use crate::sandbox::{Agent, AgentListQuery};

use super::{AgentLogEntry, AgentMessageCheckpoint, Page, PageRequest, SandboxStoreError};

pub struct AgentRetainedOutputCapture {
    pub checkpoint: AgentMessageCheckpoint,
    pub evidence: Vec<AgentLogEntry>,
}

/// Owner-scoped, storage-side agent filtering with bounded cursor paging.
#[async_trait]
pub trait AgentReadQueryStore: Send + Sync {
    /// Read a published legacy answer certificate. Absent or incomplete
    /// evidence leaves the bounded compatibility reader available.
    async fn agent_log_prepared_answer(
        &self,
        _agent: &Agent,
        _sequence: u64,
    ) -> Result<Option<super::AgentLogFinalAnswer>, SandboxStoreError> {
        Ok(None)
    }

    /// Read the immutable capacity prefix from this exact Agent incarnation.
    /// Absence is distinct from unsupported storage or an invalid checkpoint.
    async fn retained_agent_output(
        &self,
        _agent: &Agent,
    ) -> Result<Option<super::AgentMessageCheckpoint>, SandboxStoreError> {
        Err(SandboxStoreError::Unavailable(
            "retained output reads are unavailable".into(),
        ))
    }

    /// Verify the command and capture its checkpoint and supporting rows
    /// together. A missing checkpoint is distinct from an unverified source.
    async fn agent_bound_retained_output(
        &self,
        _agent: &Agent,
        _binding: &crate::sandbox::agent_io::CommandOutputBinding,
    ) -> Result<Option<AgentRetainedOutputCapture>, SandboxStoreError> {
        Err(SandboxStoreError::Unavailable(
            "bound retained output capture is unavailable".into(),
        ))
    }

    async fn list_owned_agents(
        &self,
        owner: &SubjectId,
        query: &AgentListQuery,
        page: &PageRequest,
    ) -> Result<Page<Agent>, SandboxStoreError>;
}

impl AgentListQuery {
    pub(crate) fn matches(&self, agent: &Agent) -> bool {
        self.sandbox_id
            .as_ref()
            .is_none_or(|id| id == &agent.sandbox_id)
            && self
                .workspace_id
                .as_ref()
                .is_none_or(|id| id == &agent.workspace_id)
            && self.status.is_none_or(|status| status == agent.status)
    }
}
