//! Qualify the retained Agent and parent records for lifecycle bootstrap.

use crate::agent_transition::{no_agent_runtime_effects, AgentRuntimeEffects};
use crate::lease::{MajorOpKind, OpExecPhase};
use crate::provenance_records::AgentOrigin;
use crate::status::{AgentStatus, SandboxStatus, WorkspaceStatus};
use crate::workspace_bootstrap::{
    lifecycle_bootstrap_allows, workspace_bootstrap_lineage, BootstrapParent, BootstrapWorkspace,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_bootstrap_spec.rs");

/// Retained Agent fields shared by initial and prepared creation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BootstrapAgent<'a> {
    pub owner: &'a str,
    pub sandbox_id: &'a str,
    pub workspace_id: &'a str,
    pub status: AgentStatus,
    pub lease: Option<(MajorOpKind, OpExecPhase)>,
    pub stop_requested: bool,
}

/// Retained fields used only by the prepared retry path.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedAgentState {
    pub ready: bool,
    pub failed: bool,
    pub stopped: bool,
    pub deleted: bool,
    pub active_turn: bool,
    pub operation: bool,
    pub warm_conversation: bool,
}

/// Select the original Lifecycle operation for early Agent creation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_bootstrap_operation_rule(origin, agent, parent, effects, result)))]
pub fn agent_bootstrap_operation<'a>(
    origin: &'a AgentOrigin,
    agent: BootstrapAgent<'_>,
    parent: BootstrapParent<'_>,
    effects: AgentRuntimeEffects,
) -> Option<&'a str> {
    let AgentOrigin::Lifecycle { operation_id } = origin else {
        return None;
    };
    if agent.owner == parent.owner
        && agent.sandbox_id == parent.sandbox_id
        && matches!(agent.status, AgentStatus::Starting)
        && matches!(agent.lease, None | Some((MajorOpKind::StartAgent, OpExecPhase::Executing)))
        && !agent.stop_requested
        && no_agent_runtime_effects(origin, effects)
        && lifecycle_bootstrap_allows(
            parent.status, parent.sandbox_id.as_bytes(), operation_id.as_str(), parent.lifecycle,
        )
    {
        Some(operation_id.as_str())
    } else {
        None
    }
}

/// Match the Agent's Workspace before admitting the original Lifecycle operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_bootstrap_lineage_rule(origin, agent, parent, effects, workspace_id, workspace, result)))]
pub fn agent_bootstrap_lineage<'a>(
    origin: &'a AgentOrigin,
    agent: BootstrapAgent<'_>,
    parent: BootstrapParent<'_>,
    effects: AgentRuntimeEffects,
    workspace_id: &str,
    workspace: BootstrapWorkspace<'_>,
) -> Option<&'a str> {
    let operation = agent_bootstrap_operation(origin, agent, parent, effects)?;
    if agent.workspace_id == workspace_id && workspace_bootstrap_lineage(parent, workspace) {
        Some(operation)
    } else {
        None
    }
}

/// Allow prepared creation to retry against the original active parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_agent_bootstrap_rule(origin, agent, parent, prepared, workspace_id, workspace, result)))]
pub fn prepared_agent_bootstrap<'a>(
    origin: &'a AgentOrigin,
    agent: BootstrapAgent<'_>,
    parent: BootstrapParent<'_>,
    prepared: PreparedAgentState,
    workspace_id: &str,
    workspace: BootstrapWorkspace<'_>,
) -> Option<&'a str> {
    let AgentOrigin::Lifecycle { operation_id } = origin else {
        return None;
    };
    let Some(parent_lifecycle) = parent.lifecycle else {
        return None;
    };
    if parent_lifecycle.origin_operation == operation_id.as_str()
        && agent.owner == parent.owner
        && agent.sandbox_id == parent.sandbox_id
        && agent.workspace_id == workspace_id
        && workspace_bootstrap_lineage(parent, workspace)
        && matches!(workspace.status, WorkspaceStatus::Ready)
        && matches!(parent.status, SandboxStatus::Active)
        && !parent_lifecycle.has_suspension
        && !parent_lifecycle.retired
        && !parent_lifecycle.failed
        && matches!(agent.status, AgentStatus::Starting)
        && matches!(agent.lease, Some((MajorOpKind::StartAgent, OpExecPhase::Executing)))
        && !prepared.ready
        && !agent.stop_requested
        && !prepared.failed
        && !prepared.stopped
        && !prepared.deleted
        && !prepared.active_turn
        && !prepared.operation
        && prepared.warm_conversation
    {
        Some(operation_id.as_str())
    } else {
        None
    }
}
