//! Read and qualify the original parents of an Agent operation.

use layer2_core::sandbox::{store::AgentLifecycleStore, Agent, Sandbox, Workspace, Worktree};

use super::{
    context_rules::{
        combine_agent_context_parents, context_needs_restore_check, context_parent_admission,
        AgentContextAdmission, AgentContextParentError,
    },
    missing_parent, parent_store_failure, validate_lineage, WorkerFailure,
};

// formal: blocked — Read all three claimed parents and return the first refusal in Sandbox, Workspace, Worktree order. | Tokio join and legacy AgentLifecycleStore futures | combine_agent_context_parents preserves the original evidence and selects the exact first refusal. | agent_context::parent_reads_preserve_the_original_store_error_order
pub async fn read_context_parents(
    store: &dyn AgentLifecycleStore,
    agent: &Agent,
    parent: Option<Sandbox>,
) -> Result<(Sandbox, Workspace, Worktree), WorkerFailure> {
    let (sandbox, workspace, worktree) = tokio::join!(
        async {
            match parent {
                Some(parent) => Ok(Some(parent)),
                None => store.get_sandbox(&agent.sandbox_id).await,
            }
        },
        store.get_workspace(&agent.workspace_id),
        store.get_worktree(&agent.worktree_id),
    );
    combine_agent_context_parents(sandbox, workspace, worktree).map_err(|error| match error {
        AgentContextParentError::Missing => missing_parent(),
        AgentContextParentError::Store(error) => parent_store_failure(error),
    })
}

// formal: blocked — Validate original lineage before selecting the runtime or checkpoint hold. | Legacy Sandbox restored-connection and aggregate lineage validators | context_needs_restore_check and context_parent_admission select the hold from actual status and observations. | agent_context::rotation_precedes_checkpoint_hold
pub fn validate_context_parents(
    agent: &Agent,
    sandbox: &Sandbox,
    workspace: &Workspace,
    worktree: &Worktree,
) -> Result<(), WorkerFailure> {
    validate_lineage(agent, sandbox, workspace, worktree)?;
    let restored = context_needs_restore_check(sandbox.status)
        .then(|| sandbox.restored_connection_is_ready(agent));
    match context_parent_admission(
        sandbox.status,
        restored,
        sandbox.lifecycle.checkpoint_capture.is_some(),
    ) {
        AgentContextAdmission::Ready => Ok(()),
        AgentContextAdmission::Updating => Err(WorkerFailure::retryable(
            "agent_runtime_update_in_progress",
            "the retained runtime update is pending",
        )),
        AgentContextAdmission::Checkpoint => Err(WorkerFailure::retryable(
            "agent_checkpoint_in_progress",
            "checkpoint writer resumption is pending",
        )),
    }
}
