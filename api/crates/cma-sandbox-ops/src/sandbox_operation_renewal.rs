//! Keep each Sandbox operation attached to its original renewed custody.
use cma_operation_runner::fenced_timeout::{phase_b_budget_ms, wall_budget_open, OperationContext};
use layer2_core::agent_ownership::{
    LifecycleLeaseClaim, LifecycleResource, OwnershipCoordinator, TrackedLifecycleLease,
};
use layer2_core::sandbox::SandboxStatus;
use std::sync::Arc;
use std::time::Duration;

use crate::sandbox_operation_renewal_rules::matching_watch_lease;

// formal: blocked — Register the original Sandbox coordinates through OwnershipCoordinator and return its watch. | layer2_core::agent_ownership::OwnershipCoordinator | sandbox_operation_renewal::renewal_keeps_exact_confirmed_expiry_and_clock_order
pub fn track(
    renewal: &OwnershipCoordinator,
    ctx: &OperationContext,
    status: SandboxStatus,
) -> Option<Arc<TrackedLifecycleLease>> {
    renewal
        .track_lifecycle_lease(LifecycleLeaseClaim {
            resource: LifecycleResource::Sandbox,
            resource_id: ctx.resource_id().to_owned(),
            status: status.as_str().to_owned(),
            lease: ctx.lease.clone(),
        })
        .ok()
}

// formal: blocked — The ownership watch supplies the confirmed lease. Check its exact identity before observing the clock. | tokio::sync::watch | matching_watch_lease and wall_budget_open | sandbox_operation_renewal::renewal_keeps_exact_confirmed_expiry_and_clock_order
pub fn current(
    renewal: Option<&OwnershipCoordinator>,
    original: &OperationContext,
    tracked: Option<&TrackedLifecycleLease>,
    now_ms: &(dyn Fn() -> i64 + Send + Sync),
) -> Option<OperationContext> {
    let Some(renewal) = renewal else {
        return Some(original.clone());
    };
    if !renewal.is_ready() {
        return None;
    }
    let confirmed = tracked?.subscribe().borrow().clone()?;
    let lease = matching_watch_lease(&original.lease, &confirmed.lease)?;
    if !wall_budget_open(now_ms(), lease.lease_until_ms) {
        return None;
    }
    let mut current = original.clone();
    current.lease = lease;
    Some(current)
}

// formal: blocked — Await watch withdrawal or the expiry selected by phase_b_budget_ms. | tokio::sync::watch and tokio::time::sleep | phase_b_budget_ms | sandbox_operation_renewal::renewal_keeps_exact_confirmed_expiry_and_clock_order
pub async fn wait_for_custody_loss(
    registration: Option<&TrackedLifecycleLease>,
    now_ms: &(dyn Fn() -> i64 + Send + Sync),
) {
    let Some(registration) = registration else {
        return std::future::pending().await;
    };
    let mut watch = registration.subscribe();
    loop {
        let Some(until) = watch
            .borrow_and_update()
            .as_ref()
            .map(|claim| claim.lease.lease_until_ms)
        else {
            return;
        };
        let Some(remaining) = phase_b_budget_ms(now_ms(), until) else {
            return;
        };
        tokio::select! {
            changed = watch.changed() => {
                if changed.is_err() {
                    return;
                }
            }
            () = tokio::time::sleep(Duration::from_millis(remaining)) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::agent_ownership::{
        test_support::MemoryOwnershipStore, Member, OwnershipError, PROTOCOL_VERSION,
    };
    use layer2_core::sandbox::lifecycle::ActiveOpLease;
    use layer2_core::sandbox::lifecycle::MajorOpKind;

    #[tokio::test(start_paused = true)]
    async fn diagnostic_renewal_conflict_keeps_execution_origin_and_stale_worker_fenced() {
        let coordinator = OwnershipCoordinator::register(
            Arc::new(MemoryOwnershipStore::default()),
            Member {
                instance_id: "renewal-member".into(),
                protocol: PROTOCOL_VERSION,
                relay_address: "http://fixture.invalid".into(),
                expires_at_ms: 0,
                draining: false,
                owned_agents: 0,
                max_owned_agents: 1,
            },
        )
        .await
        .unwrap();
        let lease = ActiveOpLease::successor(
            None,
            "renewal-revive".into(),
            MajorOpKind::ReviveSandbox,
            "renewal-member".into(),
            1_000,
        )
        .unwrap();
        let claim = LifecycleLeaseClaim {
            resource: LifecycleResource::Sandbox,
            resource_id: "renewal-sandbox".into(),
            status: "reviving".into(),
            lease,
        };
        let registration = coordinator.track_lifecycle_lease(claim.clone()).unwrap();
        let lost = wait_for_custody_loss(Some(&registration), &|| 1_000);
        tokio::pin!(lost);
        assert!(futures_util::poll!(&mut lost).is_pending());

        let mut successor = claim.clone();
        successor.lease = claim
            .lease
            .reacquire_expired(claim.lease.lease_until_ms)
            .unwrap();
        let current = coordinator
            .track_lifecycle_lease(successor.clone())
            .unwrap();
        lost.await;
        assert!(registration.subscribe().borrow().is_none());
        assert!(matches!(
            coordinator.track_lifecycle_lease(claim.clone()),
            Err(OwnershipError::Stale)
        ));
        assert_eq!(*current.subscribe().borrow(), Some(successor.clone()));
        assert_eq!(successor.lease.deadline_at_ms, claim.lease.deadline_at_ms);
        assert_eq!(
            successor.lease.effect_keys(claim.resource_id.clone()),
            claim.lease.effect_keys(claim.resource_id),
        );
    }
}
