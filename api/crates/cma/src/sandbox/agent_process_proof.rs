//! Qualify the recorded Stop of the retained Agent before accepting Restart.

use std::sync::Arc;

use crate::store::MongoSandboxStore;
use cma_sandbox_ops::retained_control_rules::{missing_restart_stop, MissingRestartStop};
use layer2_core::sandbox::store::{AgentRestartSource, SandboxStoreError};
use layer2_core::sandbox::{
    Agent, AgentRestartObservation, AgentServiceError, Sandbox, Workspace, Worktree,
};

pub(crate) use super::live_agent_stopper::DurableAgentControlReceipt;
pub(crate) use cma_sandbox_ops::agent_process_proof::stop_matches_runtime;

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
    let settle_stop = match purpose {
        #[cfg(test)]
        CloseProofPurpose::SettleStop => true,
        CloseProofPurpose::AdmitRestart => false,
    };
    cma_sandbox_ops::agent_process_proof::parents_permit_close_proof(
        agent,
        sandbox,
        workspace,
        worktree,
        settle_stop,
    )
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
        let missing_stop = missing_restart_stop(
            agent.conversation.active_turn.is_some(),
            agent.owner_restart_first_message_turn().is_some(),
        );
        let (acknowledgement, qualified_runtime) = self
            .store
            .read_restart_stop(agent, sandbox)
            .await
            .map_err(|error| match error {
                SandboxStoreError::Conflict => AgentServiceError::ControlConflict,
                other => AgentServiceError::Unavailable(other.to_string()),
            })?
            .ok_or(match missing_stop {
                MissingRestartStop::TurnUnsettled => AgentServiceError::RestartTurnUnsettled,
                MissingRestartStop::ControlConflict => AgentServiceError::ControlConflict,
            })?;
        Ok(AgentRestartSource {
            qualified_runtime,
            conversation_id: acknowledgement.conversation_id,
            stop: acknowledgement.stop,
            worktree_revision: worktree.revision,
            workspace_revision: workspace.revision,
            sandbox_revision: sandbox.revision,
        })
    }
}
