//! Process-local pacing for repeated stale acquisition of the same pending work.
use super::*;
pub(super) use cma_sandbox_ops::agent_worker::acquisition_backoff::Backoff;
use layer2_core::agent_ownership::{
    AgentPlacementTarget, Authority, OwnershipCoordinator, OwnershipError, STORE_DEADLINE_MS,
};
use layer2_core::sandbox::store::PendingAgentWork;
use tokio::time::Instant;

impl AgentWorker {
    pub(super) async fn acquire_pending_work(
        &self,
        coordinator: &OwnershipCoordinator,
        target: &AgentPlacementTarget,
    ) -> Result<Option<Arc<Authority>>, OwnershipError> {
        let id = &target.agent_id;
        let before = if self.acquisition_backoff.tracking(id, Instant::now()) {
            self.pending_work_for_acquisition(id).await
        } else {
            None
        };
        if before
            .as_ref()
            .is_some_and(|work| self.acquisition_backoff.waiting(id, work, Instant::now()))
        {
            return Ok(None);
        }
        let result = coordinator.acquire_target(target).await;
        match &result {
            Ok(Some(_)) => self.acquisition_backoff.clear(id),
            Err(OwnershipError::Stale) => {
                let sampled_before = before.is_some();
                let work = match before {
                    Some(work) => Some(work),
                    None => self.pending_work_for_acquisition(id).await,
                };
                if let Some(work) = work {
                    self.acquisition_backoff
                        .stale(id, work, sampled_before, Instant::now());
                }
            }
            _ => {}
        }
        result
    }

    async fn pending_work_for_acquisition(&self, id: &AgentId) -> Option<PendingAgentWork> {
        match tokio::time::timeout(
            Duration::from_millis(STORE_DEADLINE_MS),
            self.dependencies.store.get_agent(id),
        )
        .await
        {
            Ok(Ok(agent)) => agent.as_ref().and_then(PendingAgentWork::from_agent),
            Ok(Err(_)) | Err(_) => {
                tracing::debug!("Could not verify pending Agent work for acquisition backoff");
                None
            }
        }
    }
}
