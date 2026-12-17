use super::super::lifecycle_failure::{LifecycleAttempt, LifecycleTaskFailure, Origin};
use super::*;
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
        // A transitional lifecycle status retains custody until its durable
        // settlement. The settled Failed status needs background finality.
        if agent.as_ref().is_some_and(|agent| {
            !matches!(
                agent.status,
                AgentStatus::Stopped | AgentStatus::Deleted | AgentStatus::Failed
            )
        }) {
            return Ok(());
        }
        self.dependencies.registry.detach_owner(&authority.token);
        if agent
            .as_ref()
            .is_none_or(|agent| matches!(agent.status, AgentStatus::Stopped | AgentStatus::Deleted))
        {
            coordinator
                .handoff(
                    authority,
                    authority.revoke_transports_with_pauses(coordinator.pause_lookup()),
                )
                .await
        } else {
            // A deferred handoff keeps custody after terminal background work;
            // it never changes the work result or fabricates a release.
            coordinator.handoff_background(authority).await.map(|_| ())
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
            agent.requested_stop_reason.is_none()
                && agent.deleted_at.is_none()
                && matches!(
                    agent.status,
                    AgentStatus::Starting
                        | AgentStatus::Ready
                        | AgentStatus::Working
                        | AgentStatus::WaitingApproval
                )
        })
    }
}
