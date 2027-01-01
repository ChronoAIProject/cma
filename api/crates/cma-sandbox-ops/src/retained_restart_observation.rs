//! Qualify the recorded Stop of the retained Agent before accepting Restart.

use crate::agent_process_proof::parents_permit_close_proof;
use crate::close_proof_purpose::CloseProofPurpose;
use crate::retained_control_rules::{restart_stop_evidence, MissingRestartStop};
use layer2_core::sandbox::store::{
    AgentRestartSource, AgentRuntimeLineage, AgentStopReceipt, SandboxStoreError,
};
use layer2_core::sandbox::{Agent, AgentServiceError, Sandbox, Workspace, Worktree};
use std::future::Future;

pub struct RestartStopEvidence {
    pub conversation_id: String,
    pub stop: AgentStopReceipt,
    pub qualified_runtime: Option<AgentRuntimeLineage>,
}

// formal: blocked — Await the fenced Stop read after qualifying the original parents and apply the exact missing Stop refusal. | std::future::Future | close_parent_authority and restart_stop_evidence | retained_control::restart_observation_refuses_before_read_and_preserves_store_error
pub async fn prove_closed(
    agent: &Agent,
    sandbox: &Sandbox,
    workspace: &Workspace,
    worktree: &Worktree,
    read_stop: impl Future<Output = Result<Option<RestartStopEvidence>, SandboxStoreError>> + Send,
) -> Result<AgentRestartSource, AgentServiceError> {
    if !parents_permit_close_proof(agent, sandbox, workspace, worktree, CloseProofPurpose::AdmitRestart) {
        return Err(AgentServiceError::ControlConflict);
    }
    let active_turn = agent.conversation.active_turn.is_some();
    let owner_first_message = agent.owner_restart_first_message_turn().is_some();
    let observed = read_stop.await.map_err(restart_store_error)?;
    let evidence =
        restart_stop_evidence(observed, active_turn, owner_first_message).map_err(|missing| {
            match missing {
                MissingRestartStop::TurnUnsettled => AgentServiceError::RestartTurnUnsettled,
                MissingRestartStop::ControlConflict => AgentServiceError::ControlConflict,
            }
        })?;
    Ok(AgentRestartSource {
        qualified_runtime: evidence.qualified_runtime,
        conversation_id: evidence.conversation_id,
        stop: evidence.stop,
        worktree_revision: worktree.revision,
        workspace_revision: workspace.revision,
        sandbox_revision: sandbox.revision,
    })
}

// formal: blocked — Match the exact foreign Store error, preserving its original Display text for Unavailable. | retained_control::restart_store_error_preserves_every_raw_variant
pub fn restart_store_error(error: SandboxStoreError) -> AgentServiceError {
    use SandboxStoreError::*;

    match error {
        Conflict => AgentServiceError::ControlConflict,
        other @ (AccountDeletionInProgress
        | Budget(_)
        | AdmissionPaused
        | SessionCapacityUnavailable
        | TransactionCleanupCapacityExhausted
        | NotFound
        | Duplicate
        | AuthorityEnded
        | CheckpointInProgress
        | LifecycleBusy { .. }
        | SequenceConflict
        | CaptureAdvanced
        | CommandOutputMismatch
        | AgentLogCapacityExceeded
        | LimitReached { .. }
        | GlobalCapacityReached
        | SandboxNotReady
        | RetainedRuntimeUnverified
        | WorkspaceRemovalSandboxPaused
        | WorkspaceNameConflict
        | WorkspaceLimitReached { .. }
        | WorkspaceHasLiveAgents
        | WorkspaceOriginConflict
        | WorkspaceRecoveryConflict
        | SandboxOriginConflict
        | WorkspaceNotReady
        | AgentLimitReached { .. }
        | FirstMessageAttributionInvalid
        | AgentCreationConflict
        | InvalidPage
        | InvalidTransaction(_)
        | Unavailable(_)
        | AgentMessageUpdateUnpublished(_)
        | Corrupt(_)) => AgentServiceError::Unavailable(other.to_string()),
    }
}
