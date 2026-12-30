use super::*;
use cma_sandbox_ops::workspace_worker::observation_rules::{
    workspace_observation_claim_matches, workspace_observation_write, WorkspaceObservationWrite,
};
pub(super) use cma_sandbox_ops::workspace_worker::observations::INSPECTION_FAILURE;
use cma_sandbox_ops::workspace_worker::observations::{
    observe_prepare_rpc, rpc_failure_observation, INVALID_RECEIPT,
};
use layer2_core::sandbox::store::{ClaimedWork, WorkAuthority};
use layer2_core::sandbox::WorkspacePrepareObservation;
use layer3_adapter::workspace_prepare_observation::Observation;
pub(super) use layer3_adapter::workspace_prepare_observation::Stage;

impl WorkerFailure {
    pub(super) fn invalid_prepare_receipt() -> Self {
        Self::invalid_receipt().observed(INVALID_RECEIPT)
    }

    pub(super) fn observed(mut self, observation: Observation) -> Self {
        self.observation = Some(observation);
        self
    }

    pub(super) fn observed_rpc(self, observation: Option<Observation>, stage: Stage) -> Self {
        self.observed(rpc_failure_observation(observation, stage))
    }
}

impl WorkspaceWorker {
    pub(super) async fn observe_prepare_rpc<T>(
        &self,
        call: impl Future<Output = T>,
    ) -> (T, Option<Observation>) {
        observe_prepare_rpc(self.config.prepare_observations, call).await
    }

    pub(super) fn record_prepare_failure(
        &self,
        workspace: &mut Workspace,
        failure: &WorkerFailure,
    ) {
        let Some(observation) = failure.observation else {
            return;
        };
        let terminal = match workspace_observation_write(
            self.config.prepare_observations,
            failure.retryable,
        ) {
            WorkspaceObservationWrite::Disabled => return,
            WorkspaceObservationWrite::FirstFailure => false,
            WorkspaceObservationWrite::TerminalFailure => true,
        };
        // The settlement transaction fences both this claim and its captured parent.
        let Ok(authorities) = WorkAuthority::current() else {
            return;
        };
        let Some(parent) = authorities.iter().find_map(|authority| {
            let claim = match authority.claimed() {
                ClaimedWork::Workspace(row) => Some(row.id.as_str()),
                _ => None,
            };
            if workspace_observation_claim_matches(claim, workspace.id.as_str()) {
                authority.parent()
            } else {
                None
            }
        }) else {
            return;
        };
        let sample = WorkspacePrepareObservation::new(
            observation,
            workspace.work.attempts,
            parent.runtime.as_ref(),
        );
        workspace.record_prepare_observation(sample, terminal);
    }
}
