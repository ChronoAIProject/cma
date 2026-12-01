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
