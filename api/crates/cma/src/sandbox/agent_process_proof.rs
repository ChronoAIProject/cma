//! Bind retained Restart observation to the existing fenced MongoDB read.

use std::sync::Arc;

use crate::store::MongoSandboxStore;
use cma_sandbox_ops::retained_restart_observation::{self, RestartStopEvidence, RestartStopReader};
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
impl RestartStopReader for RestartObservation {
    // formal: core — Use the current MongoDB read and project the original Stop, conversation and qualified runtime. | cma_sandbox_ops::retained_restart_observation::prove_closed
    async fn read_stop(
        &self,
        agent: &Agent,
        sandbox: &Sandbox,
    ) -> Result<Option<RestartStopEvidence>, SandboxStoreError> {
        Ok(self.store.read_restart_stop(agent, sandbox).await?.map(
            |(acknowledgement, qualified_runtime)| RestartStopEvidence {
                conversation_id: acknowledgement.conversation_id,
                stop: acknowledgement.stop,
                qualified_runtime,
            },
        ))
    }
}

#[async_trait::async_trait]
impl AgentRestartObservation for RestartObservation {
    // formal: core — Use the shared Restart admission and original fenced Stop reader. | cma_sandbox_ops::retained_restart_observation::prove_closed
    async fn prove_closed(
        &self,
        agent: &Agent,
        sandbox: &Sandbox,
        workspace: &Workspace,
        worktree: &Worktree,
    ) -> Result<AgentRestartSource, AgentServiceError> {
        retained_restart_observation::prove_closed(self, agent, sandbox, workspace, worktree).await
    }
}
