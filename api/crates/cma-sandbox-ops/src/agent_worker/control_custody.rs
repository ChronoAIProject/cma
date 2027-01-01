//! Use the original Agent control registration and the same live lease watch.

use std::{sync::Arc, time::Duration};

use cma_operation_runner::fenced_timeout::{phase_b_budget_ms, restart_agent_rules::CustodyLoss};
use cma_sandbox_domain::{lease::ActiveOpLease, status::AgentStatus};
use layer2_core::{
    agent_ownership::{
        LifecycleLeaseClaim, LifecycleResource, OwnershipCoordinator, TrackedLifecycleLease,
    },
    sandbox::store::SandboxStoreError,
    AgentId,
};

use super::control_custody_rules::{live_control_lease, AgentControlWatch};

#[expect(
    clippy::result_unit_err,
    reason = "A refused watch registration keeps the original stale-fence disposition"
)]
// formal: blocked — Register the exact Agent coordinates and same lease through OwnershipCoordinator and its Tokio watch. | control_custody::agent_control_watch_keeps_original_custody_and_expiry
pub fn track_control_lease(
    coordinator: Option<&OwnershipCoordinator>,
    agent: &AgentId,
    status: AgentStatus,
    lease: &ActiveOpLease,
) -> Result<Option<Arc<TrackedLifecycleLease>>, ()> {
    let Some(coordinator) = coordinator else {
        return Ok(None);
    };
    coordinator
        .track_lifecycle_lease(LifecycleLeaseClaim {
            resource: LifecycleResource::Agent,
            resource_id: agent.as_str().to_owned(),
            status: status.as_str().to_owned(),
            lease: lease.clone(),
        })
        .map(Some)
        .map_err(|_| ())
}

// formal: blocked — Read one exact watch confirmation before resolving the original numbered lease. | Tokio watch | live_control_lease | control_custody::agent_control_watch_keeps_original_custody_and_expiry
pub fn confirmed_control_lease(
    tracked: Option<&TrackedLifecycleLease>,
    original: &ActiveOpLease,
) -> Result<ActiveOpLease, SandboxStoreError> {
    let current = match tracked {
        None => live_control_lease(original, AgentControlWatch::Untracked),
        Some(tracked) => {
            let watch = tracked.subscribe();
            let claim = watch.borrow();
            live_control_lease(
                original,
                AgentControlWatch::Tracked(claim.as_ref().map(|claim| &claim.lease)),
            )
        }
    };
    current.ok_or(SandboxStoreError::Conflict)
}

// formal: blocked — Wait until the original untracked expiry, or the live watch expiry or withdrawal. | Tokio watch, timer, and caller clock | phase_b_budget_ms | control_custody::agent_control_watch_keeps_original_custody_and_expiry
pub async fn wait_for_control_custody_loss(
    tracked: Option<&TrackedLifecycleLease>,
    lease: &ActiveOpLease,
    clock: &(dyn Fn() -> i64 + Sync),
) -> CustodyLoss {
    let Some(tracked) = tracked else {
        if let Some(remaining) = phase_b_budget_ms(clock(), lease.lease_until_ms) {
            tokio::time::sleep(Duration::from_millis(remaining)).await;
        }
        return CustodyLoss::Expired;
    };
    let mut watch = tracked.subscribe();
    loop {
        let Some(expires_at) = watch
            .borrow_and_update()
            .as_ref()
            .map(|claim| claim.lease.lease_until_ms)
        else {
            return CustodyLoss::Withdrawn;
        };
        let Some(remaining) = phase_b_budget_ms(clock(), expires_at) else {
            return CustodyLoss::Expired;
        };
        tokio::select! {
            changed = watch.changed() => {
                if changed.is_err() {
                    return CustodyLoss::Withdrawn;
                }
            }
            () = tokio::time::sleep(Duration::from_millis(remaining)) => {}
        }
    }
}
