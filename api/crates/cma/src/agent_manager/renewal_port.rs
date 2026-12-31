//! Application effects for the ownership renewal supervisor.

use super::*;
use cma_operation_runner::manager_renewal::{finish, run_observed, watch_membership_changes};
use cma_operation_runner::receiver_maintenance::observe_renewal_failure_expiry;
use layer2_core::agent_ownership::{HEARTBEAT_INTERVAL_MS, MEMBER_LEASE_MS, OwnershipError};

#[cfg(test)]
use cma_operation_runner::manager_renewal::RenewalFailure;
#[cfg(test)]
use layer2_core::agent_ownership::{Authority, MembershipUpdate};
#[cfg(test)]
use std::future::Future;

// formal: core — Activate the Runner with the retained coordinator, optional stream and existing dependency-gate observations. | manager_renewal::renewal_failure_effects
pub(super) fn spawn(manager: &Arc<AgentManager>) -> tokio::task::JoinHandle<Result<(), ()>> {
    tracing::info!(
        parent: None,
        member_lease_ms = MEMBER_LEASE_MS,
        heartbeat_interval_ms = HEARTBEAT_INTERVAL_MS,
        "Agent Manager membership timing"
    );
    let weak = Arc::downgrade(manager);
    let dependency = crate::startup::Dependency::current();
    let coordinator = manager.coordinator.clone();
    let ownership = manager.ownership.clone();
    // Start at activation, when membership is first registered.
    tokio::spawn(async move {
        let watcher = ownership.map(|ownership| {
            tokio::spawn(watch_membership_changes(coordinator.clone(), move || {
                let ownership = ownership.clone();
                async move { ownership.watch_membership_transitions().await }
            }))
        });
        let work_manager = weak.clone();
        let result = run_observed(
            coordinator.clone(),
            move |candidates| {
                let weak = work_manager.clone();
                async move {
                    let manager = weak.upgrade().ok_or(OwnershipError::Stale)?;
                    manager.maintain_receivers(candidates).await
                }
            },
            |started| {
                if let Some(manager) = weak.upgrade() {
                    manager.confirm_ownership(started);
                    if let Some(dependency) = &dependency {
                        dependency.refresh_ownership_gate();
                    }
                }
            },
        )
        .await;
        if let Some(watcher) = watcher {
            watcher.abort();
        }
        let failed = result.is_err();
        if let (Some(manager), Err(failure)) = (weak.upgrade(), &result) {
            let expired = observe_renewal_failure_expiry(failure.phase, &failure.error, || {
                coordinator.membership_expired()
            });
            manager.state.failed_by_expiry.store(expired, Ordering::Release);
        }
        finish(&coordinator, result).await;
        if failed {
            Err(())
        } else {
            Ok(())
        }
    })
}

#[cfg(test)]
async fn run<F, Work>(coordinator: Arc<OwnershipCoordinator>, work: F) -> Result<(), RenewalFailure>
where
    F: FnMut(Vec<Arc<Authority>>) -> Work,
    Work: Future<Output = Result<(), OwnershipError>>,
{
    run_observed(coordinator, work, |_| {}).await
}

#[cfg(test)]
#[path = "renewal/tests.rs"]
mod tests;
