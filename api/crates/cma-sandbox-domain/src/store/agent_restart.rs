#[cfg(not(verus_keep_ghost))]
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::{agent::Agent, lifecycle::ActiveOpLease};
use cma_runtime_wire::agent::AgentOpenRequest;
use cma_types::{AgentId, Caller, OperationClaim, SandboxId, WorkspaceId, WorktreeId};

use super::agent_control::AgentControlTarget;

#[cfg(verus_keep_ghost)]
include!("agent_restart_spec.rs");

/// The service supplies the qualified Stop receipt after verifying the retained conversation.
#[derive(Clone)]
pub struct AgentRestartRequest {
    pub target: AgentControlTarget,
    pub caller: Caller,
    pub claim: OperationClaim,
    pub observed_process: Option<AgentRestartSource>,
    pub requested_at: String,
}

/// The original accepted result, independent of later lifecycle work.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentRestartAcceptance {
    pub operation_id: String,
    pub agent_id: AgentId,
    pub worktree_id: WorktreeId,
    pub revision: u64,
    pub accepted_at: String,
    /// Historical acceptance can be replayed without qualifying a new Stop.
    #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Option::is_none"))]
    pub source: Option<AgentRestartSource>,
    pub next_incarnation: u64,
    pub predecessor_stop_operation: String,
}

/// Identity of the retained runtime qualified by a control acknowledgement.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentRuntimeLineage {
    pub sandbox_id: SandboxId,
    pub generation: u64,
    pub home_identity: String,
    pub boot_id: String,
}

/// Evidence recorded after the admitted stop proves the Agent has no processes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentStopReceipt {
    pub agent_id: AgentId,
    pub workspace_id: WorkspaceId,
    pub runtime: AgentRuntimeLineage,
    pub operation_id: String,
    pub originating_fence: u64,
    pub completed_at: String,
}

/// The durable Stop and retained conversation qualified before restart admission.
/// The acceptance retains this source across dispatch and reconciliation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentRestartSource {
    pub conversation_id: String,
    pub stop: AgentStopReceipt,
    /// A later retained boot on which Revive proved the stopped slot stayed closed.
    #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Option::is_none"))]
    pub qualified_runtime: Option<AgentRuntimeLineage>,
    pub worktree_revision: u64,
    pub workspace_revision: u64,
    pub sandbox_revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl AgentRestartSource {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_source_runtime_rule(self, result)))]
    pub fn runtime(&self) -> &AgentRuntimeLineage {
        match &self.qualified_runtime {
            Some(qualified) => qualified,
            None => &self.stop.runtime,
        }
    }
}


/// A restart accepted in the control transaction and its immutable Open,
/// once the worker has crossed the durable dispatch boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRestartWork {
    pub acceptance: AgentRestartAcceptance,
    pub lease: ActiveOpLease,
    pub dispatched_open: Option<AgentOpenRequest>,
}

#[derive(Clone)]
pub struct AgentRestartDispatch {
    pub claimed: Agent,
    pub work: AgentRestartWork,
    pub open: AgentOpenRequest,
    pub dispatched_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRestartTeardown {
    pub operation_id: String,
    pub acceptance: AgentRestartAcceptance,
    pub lease: ActiveOpLease,
    pub open: AgentOpenRequest,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentRestartTeardownProof {
    /// The admitted cleanup confirmed that the Agent has no processes.
    Stopped(Box<AgentStopReceipt>),
    /// The retained runtime's absence was confirmed independently.
    MissingRuntime,
}

#[derive(Clone)]
pub struct AgentRestartTeardownPublication {
    pub claimed: Agent,
    pub teardown: AgentRestartTeardown,
    pub proof: AgentRestartTeardownProof,
    pub parents: super::agent_publication::AgentWorkPublicationParents,
    pub published_at: String,
}
