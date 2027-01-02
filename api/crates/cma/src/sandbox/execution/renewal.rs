use super::*;
use cma_operation_runner::fenced_timeout::sandbox_dispatch_rules::{
    dispatch_current_lease, dispatch_current_scope, dispatch_custody_wait, dispatch_tracker,
    AuthorityDecision, CustodyWait, CustodyWaitObservation, DispatchCurrentScope,
};
use layer2_core::agent_ownership::{LifecycleLeaseClaim, LifecycleResource};
use std::time::Duration;

impl<E: SandboxOperationEffects> SandboxOperationDispatcher<'_, E> {
    pub(super) fn track(
        &self,
        ctx: &OperationContext,
        status: OperationStatus,
    ) -> Option<Arc<TrackedLifecycleLease>> {
        self.renewal?
            .0
            .track_lifecycle_lease(LifecycleLeaseClaim {
                resource: LifecycleResource::Sandbox,
                resource_id: ctx.resource_id().to_owned(),
                status: status.as_str().to_owned(),
                lease: ctx.lease.clone(),
            })
            .ok()
    }

    // formal: blocked — Read the actual renewal tracker and sample the clock only after matching its exact lease identity; the tracked_image forward and rollback tests exercise both terminal rereads. | Tracker and wall clock | The existing watch supplies the exact observed lease before the clock sample. | sandbox::worker::execution::tests::tracked_image_dispatch_refuses_ties_late_receipts_and_terminal_expiry
    pub(super) fn current(
        &self,
        original: &OperationContext,
        tracked: &Option<Arc<TrackedLifecycleLease>>,
    ) -> Option<OperationContext> {
        match dispatch_current_scope(self.renewal.is_some(), None) {
            DispatchCurrentScope::Original => return Some(original.clone()),
            DispatchCurrentScope::ReadReady => {}
            DispatchCurrentScope::Refuse | DispatchCurrentScope::ReadTracker => return None,
        }
        let (renewal, _) = self.renewal?;
        if dispatch_current_scope(true, Some(renewal.is_ready()))
            != DispatchCurrentScope::ReadTracker
        {
            return None;
        }
        let tracked = match dispatch_tracker(true, tracked.as_ref()) {
            Ok(Some(tracked)) => tracked,
            Ok(None) | Err(_) => return None,
        };
        let confirmed = match dispatch_tracker(true, tracked.subscribe().borrow().clone()) {
            Ok(Some(confirmed)) => confirmed,
            Ok(None) | Err(_) => return None,
        };
        if dispatch_current_lease(&original.lease, &confirmed.lease, None)
            != AuthorityDecision::Observe
        {
            return None;
        }
        if dispatch_current_lease(&original.lease, &confirmed.lease, Some((self.now_ms)()))
            != AuthorityDecision::Authorize
        {
            return None;
        }
        let mut current = original.clone();
        current.lease.lease_until_ms = confirmed.lease.lease_until_ms;
        Some(current)
    }
}

// formal: blocked — Apply the checked custody wait plan to the actual tracker, clock and watch observations. | Tokio watch and timer | The real watch changes and timer completion feed the checked next observation. | diagnostic_renewal_conflict_keeps_execution_origin_and_stale_worker_fenced
pub(super) async fn wait_for_custody_loss(
    registration: Option<&TrackedLifecycleLease>,
    now_ms: &(dyn Fn() -> i64 + Send + Sync),
) {
    if dispatch_custody_wait(CustodyWaitObservation::Registration {
        present: registration.is_some(),
    }) == CustodyWait::Pending
    {
        return std::future::pending().await;
    }
    let registration = registration.expect("a registration is required to read its lease watch");
    let mut watch = registration.subscribe();
    loop {
        let observed = watch
            .borrow_and_update()
            .as_ref()
            .map(|claim| claim.lease.lease_until_ms);
        let until = match dispatch_custody_wait(CustodyWaitObservation::Lease(observed)) {
            CustodyWait::SampleClock(until) => until,
            _ => return,
        };
        let remaining = match dispatch_custody_wait(CustodyWaitObservation::Clock {
            until_ms: until,
            now_ms: now_ms(),
        }) {
            CustodyWait::Sleep(remaining) => remaining,
            _ => return,
        };
        tokio::select! {
            changed = watch.changed() => {
                if dispatch_custody_wait(CustodyWaitObservation::Watch { changed: changed.is_ok() }) == CustodyWait::Lost {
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
