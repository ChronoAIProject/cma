use super::*;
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

    pub(super) fn current(
        &self,
        original: &OperationContext,
        tracked: &Option<Arc<TrackedLifecycleLease>>,
    ) -> Option<OperationContext> {
        let Some((renewal, _)) = self.renewal else {
            return Some(original.clone());
        };
        if !renewal.is_ready() {
            return None;
        }
        let confirmed = tracked.as_ref()?.subscribe().borrow().clone()?;
        let mut current = original.clone();
        current.lease.lease_until_ms = confirmed.lease.lease_until_ms;
        (current.lease == confirmed.lease && current.lease.lease_until_ms > (self.now_ms)())
            .then_some(current)
    }
}

pub(super) async fn wait_for_custody_loss(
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
        let remaining = until.saturating_sub(now_ms());
        if remaining <= 0 {
            return;
        }
        tokio::select! {
            changed = watch.changed() => {
                if changed.is_err() {
                    return;
                }
            }
            () = tokio::time::sleep(Duration::from_millis(remaining as u64)) => {}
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
