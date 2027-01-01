use async_trait::async_trait;
use serde::{Deserialize, Serialize};

pub use super::AgentControlStoreError;

use crate::agent::Agent;
use crate::agent_retirement_stop::{retirement_stop_replays, RetirementStopIdentity};
use crate::sandbox::Sandbox;
use crate::status::AgentStatus;
use crate::store::AgentStopReason;
use cma_types::{AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId};

/// The exact aggregate snapshot an owner-authorized control request observed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentControlTarget {
    pub agent_id: AgentId,
    pub worktree_id: WorktreeId,
    pub workspace_id: WorkspaceId,
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub expected_status: AgentStatus,
    pub expected_revision: u64,
}

impl From<&Agent> for AgentControlTarget {
    // formal: no decision — Copy the identities, the status and the revision of the Agent. Each identity has its own type.
    fn from(agent: &Agent) -> Self {
        Self {
            agent_id: agent.id.clone(),
            worktree_id: agent.worktree_id.clone(),
            workspace_id: agent.workspace_id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
            owner: agent.owner.clone(),
            expected_status: agent.status,
            expected_revision: agent.revision,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentStopRequest {
    pub target: AgentControlTarget,
    pub reason: AgentStopReason,
    pub requested_at: String,
}

impl AgentStopRequest {
    /// Call after the store has verified the request's full Agent lineage.
    // formal: core — Pass the original Agent stop custody and Sandbox fields to the replay rule. | retirement_stop_replay_rule
    pub fn replays_retirement_stop<Request>(
        &self,
        agent: &Agent,
        sandbox: &Sandbox<Request>,
    ) -> bool {
        retirement_stop_replays(
            &self.reason,
            agent.status,
            agent.requested_stop_reason.as_ref(),
            agent.operation_lease(),
            sandbox.status,
            RetirementStopIdentity {
                sandbox_id: agent.sandbox_id.as_str(),
                owner: agent.owner.as_str(),
            },
            RetirementStopIdentity {
                sandbox_id: sandbox.id.as_str(),
                owner: sandbox.owner.as_str(),
            },
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentDeleteRequest {
    pub target: AgentControlTarget,
    pub requested_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentControlResult {
    /// This request performed the single durable scheduling mutation.
    Scheduled(Agent),
    /// The same durable workflow was already in progress or complete.
    Existing(Agent),
}

impl AgentControlResult {
    // formal: no decision — Return the Agent held by either result variant.
    pub fn agent(&self) -> &Agent {
        match self {
            Self::Scheduled(agent) | Self::Existing(agent) => agent,
        }
    }

    // formal: no decision — Return the Agent held by either result variant.
    pub fn into_agent(self) -> Agent {
        match self {
            Self::Scheduled(agent) | Self::Existing(agent) => agent,
        }
    }
}

/// Atomic owner authorization, aggregate CAS, lineage validation, and work scheduling.
#[async_trait]
pub trait AgentControlStore: Send + Sync {
    /// Recover only a never-ready failed checkout. Stores must atomically fence all
    /// parents, reserve a new worktree, and retain the original failed worktree.
    // formal: no decision — A store without this recovery always refuses.
    async fn begin_agent_worktree_recovery(
        &self,
        _id: &AgentId,
        _caller: &cma_types::Caller,
        _operation_id: &str,
        _successor_id: &WorktreeId,
        _now: String,
    ) -> Result<Agent, AgentControlStoreError> {
        Err(AgentControlStoreError::WorktreeRecoveryConflict)
    }

    /// Read an exact acceptance or atomically reserve capacity for a proven restart.
    /// A replay never needs a fresh runtime observation.
    // formal: no decision — A store without owner restarts always refuses.
    async fn schedule_agent_restart(
        &self,
        _request: super::agent_restart::AgentRestartRequest,
    ) -> Result<super::agent_restart::AgentRestartAcceptance, AgentControlStoreError> {
        Err(AgentControlStoreError::Conflict)
    }

    /// Schedule stop once; matching active stop work is an idempotent replay.
    async fn schedule_agent_stop(
        &self,
        request: AgentStopRequest,
    ) -> Result<AgentControlResult, AgentControlStoreError>;

    /// Schedule delete once; deletion work and `Deleted` are idempotent replays.
    async fn schedule_agent_delete(
        &self,
        request: AgentDeleteRequest,
    ) -> Result<AgentControlResult, AgentControlStoreError>;
}
