//! Qualify the recorded Stop of the retained Agent before accepting Restart.

use crate::agent_process_proof::parents_permit_close_proof;
use crate::retained_control_rules::{restart_stop_evidence, MissingRestartStop};
use layer2_core::sandbox::store::{
    AgentRestartSource, AgentRuntimeLineage, AgentStopReceipt, SandboxStoreError,
};
use layer2_core::sandbox::{Agent, AgentServiceError, Sandbox, Workspace, Worktree};

pub struct RestartStopEvidence {
    pub conversation_id: String,
    pub stop: AgentStopReceipt,
    pub qualified_runtime: Option<AgentRuntimeLineage>,
}

#[async_trait::async_trait]
pub trait RestartStopReader: Send + Sync {
    async fn read_stop(
        &self,
        agent: &Agent,
        sandbox: &Sandbox,
    ) -> Result<Option<RestartStopEvidence>, SandboxStoreError>;
}

// formal: blocked — Await the fenced Stop read after qualifying the original parents and apply the exact missing Stop refusal. | RestartStopReader | close_parent_authority and restart_stop_evidence | retained_control::restart_observation_refuses_before_read_and_preserves_store_error
pub async fn prove_closed(
    store: &dyn RestartStopReader,
    agent: &Agent,
    sandbox: &Sandbox,
    workspace: &Workspace,
    worktree: &Worktree,
) -> Result<AgentRestartSource, AgentServiceError> {
    if !parents_permit_close_proof(agent, sandbox, workspace, worktree, false) {
        return Err(AgentServiceError::ControlConflict);
    }
    let active_turn = agent.conversation.active_turn.is_some();
    let owner_first_message = agent.owner_restart_first_message_turn().is_some();
    let observed = store
        .read_stop(agent, sandbox)
        .await
        .map_err(|error| match error {
            SandboxStoreError::Conflict => AgentServiceError::ControlConflict,
            other => AgentServiceError::Unavailable(other.to_string()),
        })?;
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
