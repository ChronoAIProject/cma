use super::super::lifecycle_failure::{LifecycleAttempt, LifecycleTaskFailure, Origin};
use super::*;
use cma_sandbox_ops::agent_worker::ownership_pacing_rules::{
    allows_background_ownership_delay, ownership_finish_plan, OwnershipFinishPlan,
    OwnershipObservation,
};
use layer2_core::sandbox::AgentStatus;

impl AgentWorker {
    pub(in crate::sandbox) async fn finish_ownership_attempt(
        &self,
        id: &AgentId,
        coordinator: &layer2_core::agent_ownership::OwnershipCoordinator,
        authority: &Arc<layer2_core::agent_ownership::Authority>,
        attempt: &LifecycleAttempt,
    ) -> Result<(), LifecycleTaskFailure> {
        let agent = self
            .dependencies
            .store
            .get_agent(id)
            .await
            .map_err(|error| attempt.store(Origin::PostWorkRead, error))?;
        let observation = match agent.as_ref().map(|agent| agent.status) {
            None => OwnershipObservation::Missing,
            Some(AgentStatus::Stopped) => OwnershipObservation::Stopped,
            Some(AgentStatus::Deleted) => OwnershipObservation::Deleted,
            Some(AgentStatus::Failed) => OwnershipObservation::Failed,
            Some(_) => OwnershipObservation::InProgress,
        };
        let Some(plan) = ownership_finish_plan(observation) else {
            return Ok(());
        };
        self.dependencies.registry.detach_owner(&authority.token);
        match plan {
            OwnershipFinishPlan::DetachThenHandoff => {
                coordinator
                    .handoff(
                        authority,
                        authority.revoke_transports_with_pauses(coordinator.pause_lookup()),
                    )
                    .await
            }
            OwnershipFinishPlan::DetachThenBackgroundHandoff => {
                // A deferred handoff keeps custody while background work establishes finality.
                coordinator.handoff_background(authority).await.map(|_| ())
            }
        }
        .map_err(|error| attempt.ownership(Origin::Handoff, error))
    }

    pub(super) async fn defer_ownership_retry(&self, id: &AgentId) -> bool {
        let Some(coordinator) = &self.config.ownership else {
            return false;
        };
        if !coordinator.background_cleanup_deferred(id).await {
            return false;
        }
        // User Stop/Delete and all control operations retain their ordinary fenced
        // path. An unavailable read never silently delays a possible control.
        let agent = match tokio::time::timeout(
            Duration::from_millis(layer2_core::agent_ownership::STORE_DEADLINE_MS),
            self.dependencies.store.get_agent(id),
        )
        .await
        {
            Ok(Ok(agent)) => agent,
            Ok(Err(_)) | Err(_) => {
                tracing::debug!(
                    "Ownership pacing observation unavailable; retain ordinary lifecycle admission"
                );
                return false;
            }
        };
        agent.is_some_and(|agent| {
            allows_background_ownership_delay(
                matches!(
                    agent.status,
                    AgentStatus::Starting
                        | AgentStatus::Ready
                        | AgentStatus::Working
                        | AgentStatus::WaitingApproval
                ),
                agent.requested_stop_reason.is_some(),
                agent.deleted_at.is_some(),
            )
        })
    }
}
