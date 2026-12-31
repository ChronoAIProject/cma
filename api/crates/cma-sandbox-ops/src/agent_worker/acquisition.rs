//! Ownership coordinator calls around process-local backoff.
use layer2_core::agent_ownership::{
    AgentPlacementTarget, Authority, OwnershipCoordinator, OwnershipError, STORE_DEADLINE_MS,
};
use layer2_core::sandbox::store::{AgentStore, PendingAgentWork};
use layer2_core::AgentId;
use std::{sync::Arc, time::Duration};
use tokio::time::Instant;

use super::acquisition_backoff::Backoff;
use super::acquisition_rules::{acquisition_backoff_update, AcquisitionBackoffUpdate};

// formal: blocked — Observe the process-local backoff, await the original coordinator, then apply acquisition_backoff_update. | OwnershipCoordinator and tokio::time::Instant | acquisition_backoff_update | ownership_acquisition::acquisition_samples_once_per_stale_attempt_and_clears_on_grant
pub async fn acquire_pending_work<S: AgentStore + ?Sized>(
    backoff: &Backoff,
    store: &S,
    coordinator: &OwnershipCoordinator,
    target: &AgentPlacementTarget,
) -> Result<Option<Arc<Authority>>, OwnershipError> {
    let id = &target.agent_id;
    let before = if backoff.tracking(id, Instant::now()) {
        pending_work_for_acquisition(store, id).await
    } else {
        None
    };
    if before
        .as_ref()
        .is_some_and(|work| backoff.waiting(id, work, Instant::now()))
    {
        return Ok(None);
    }
    let result = coordinator.acquire_target(target).await;
    match acquisition_backoff_update(&result, before) {
        AcquisitionBackoffUpdate::Clear => backoff.clear(id),
        AcquisitionBackoffUpdate::RecordObserved(work) => {
            backoff.stale(id, work, true, Instant::now());
        }
        AcquisitionBackoffUpdate::ReadAfterStale => {
            if let Some(work) = pending_work_for_acquisition(store, id).await {
                backoff.stale(id, work, false, Instant::now());
            }
        }
        AcquisitionBackoffUpdate::Keep => {}
    }
    result
}

// formal: blocked — Await the original Agent read under the Store deadline and keep its pending-work projection. | AgentStore and tokio::time::timeout | ownership_acquisition::acquisition_samples_once_per_stale_attempt_and_clears_on_grant
async fn pending_work_for_acquisition<S: AgentStore + ?Sized>(
    store: &S,
    id: &AgentId,
) -> Option<PendingAgentWork> {
    match tokio::time::timeout(
        Duration::from_millis(STORE_DEADLINE_MS),
        store.get_agent(id),
    )
    .await
    {
        Ok(Ok(agent)) => agent.as_ref().and_then(PendingAgentWork::from_agent),
        Ok(Err(_)) | Err(_) => {
            tracing::debug!(
                target: "cma::sandbox::agent_worker::acquisition_backoff",
                "Could not verify pending Agent work for acquisition backoff"
            );
            None
        }
    }
}
