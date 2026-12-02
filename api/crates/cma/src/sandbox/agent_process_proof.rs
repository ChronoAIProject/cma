//! Qualify the recorded Stop of the retained Agent before accepting Restart.

use std::sync::Arc;

use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::{AgentRestartSource, AgentStopReceipt, SandboxStoreError};
use layer2_core::sandbox::{
    Agent, AgentRestartObservation, AgentServiceError, Sandbox, SandboxStatus, Workspace,
    WorkspaceStatus, Worktree,
};

pub(crate) use super::live_agent_stopper::DurableAgentControlReceipt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CloseProofPurpose {
    #[cfg(test)]
    SettleStop,
    AdmitRestart,
}

pub(super) fn parents_permit_close_proof(
    agent: &Agent,
    sandbox: &Sandbox,
    workspace: &Workspace,
    worktree: &Worktree,
    purpose: CloseProofPurpose,
) -> bool {
    let workspace_allowed = match purpose {
        #[cfg(test)]
        CloseProofPurpose::SettleStop => matches!(
            workspace.status,
            WorkspaceStatus::Ready | WorkspaceStatus::Removing
        ),
        CloseProofPurpose::AdmitRestart => workspace.status == WorkspaceStatus::Ready,
    };
    sandbox.id == agent.sandbox_id
        && sandbox.owner == agent.owner
        && sandbox.status == SandboxStatus::Active
        && sandbox.in_flight_operation().is_none()
        && sandbox.runtime.is_some()
        && workspace_allowed
        && workspace.id == agent.workspace_id
        && workspace.sandbox_id == sandbox.id
        && workspace.owner == agent.owner
        && agent.validate_prerequisites(worktree).is_ok()
}

pub(crate) fn stop_matches_runtime(stop: &AgentStopReceipt, sandbox: &Sandbox) -> bool {
    sandbox.id == stop.runtime.sandbox_id
        && sandbox.runtime.as_ref().is_some_and(|binding| {
            binding.provision_generation == Some(stop.runtime.generation)
                && binding.boot_id.as_deref() == Some(stop.runtime.boot_id.as_str())
        })
        && sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .and_then(|attachment| attachment.identity().ok())
            .as_deref()
            == Some(stop.runtime.home_identity.as_str())
}

pub(crate) struct RestartObservation {
    pub store: Arc<MongoSandboxStore>,
}

#[async_trait::async_trait]
impl AgentRestartObservation for RestartObservation {
    async fn prove_closed(
        &self,
        agent: &Agent,
        sandbox: &Sandbox,
        workspace: &Workspace,
        worktree: &Worktree,
    ) -> Result<AgentRestartSource, AgentServiceError> {
        if !parents_permit_close_proof(
            agent,
            sandbox,
            workspace,
            worktree,
            CloseProofPurpose::AdmitRestart,
        ) {
            return Err(AgentServiceError::ControlConflict);
        }
        let unsettled_turn = agent.conversation.active_turn.is_some()
            || agent.owner_restart_first_message_turn().is_some();
        let acknowledgement = self
            .store
            .read_owner_stop_acknowledgement(agent)
            .await
            .map_err(|error| match error {
                SandboxStoreError::Conflict => AgentServiceError::ControlConflict,
                other => AgentServiceError::Unavailable(other.to_string()),
            })?
            .ok_or(if unsettled_turn {
                AgentServiceError::RestartTurnUnsettled
            } else {
                AgentServiceError::ControlConflict
            })?;
        if !stop_matches_runtime(&acknowledgement.stop, sandbox) {
            return Err(AgentServiceError::ControlConflict);
        }
        Ok(AgentRestartSource {
            conversation_id: acknowledgement.conversation_id,
            stop: acknowledgement.stop,
            worktree_revision: worktree.revision,
            workspace_revision: workspace.revision,
            sandbox_revision: sandbox.revision,
        })
    }
}
