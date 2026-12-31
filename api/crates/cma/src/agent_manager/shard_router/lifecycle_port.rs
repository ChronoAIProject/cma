use super::*;
use cma_operation_runner::shard_lifecycle::{
    ShardLifecyclePort, lifecycle_generations_match, lifecycle_scope_is_live,
    run_membership_updates,
};
use tokio::sync::Notify;

impl DispatchRouting {
    /// Pair the elected shards with live incarnations from the same confirmed
    /// generation. Draining members retain custody until durable expiry.
    // formal: core — Observe the same generation and sample both strict deadlines before retaining live incarnations. | shard_lifecycle::lifecycle_scope_windows
    pub(crate) fn lifecycle_scope(&self) -> Option<(Arc<ShardView>, Vec<String>)> {
        let DispatchMembership::Coordinator { updates, .. } = &self.source else {
            return None;
        };
        let view = self.snapshot(Instant::now())?;
        let membership = updates.borrow();
        let MembershipUpdate::Confirmed(sample) = &*membership else {
            return None;
        };
        if !lifecycle_generations_match(sample.routing_generation, view.routing_generation)
            || !lifecycle_scope_is_live(sample.valid_until, view.valid_until, Instant::now())
        {
            return None;
        }
        let live = sample
            .membership
            .members
            .iter()
            .filter(|member| member.is_live(sample.membership.now_ms))
            .map(|member| member.instance_id.clone())
            .collect();
        Some((view, live))
    }
}

impl ShardRouter {
    // formal: core — Supply the same router and notification ports to the membership driver. | routing::lifecycle_wake_generation
    pub(crate) async fn run_membership_updates(
        &self,
        coordinator: &OwnershipCoordinator,
        lanes: &[Arc<Notify>],
        lifecycle: Option<&Notify>,
        shutdown: watch::Receiver<bool>,
    ) {
        run_membership_updates(self, coordinator, lanes, lifecycle, shutdown).await
    }
}

impl ShardLifecyclePort for ShardRouter {
    type View = Arc<ShardView>;

    // formal: core — Delegate publication with the supplied timestamp. | routing::membership_publication
    fn replace_membership(
        &self,
        update: &MembershipUpdate,
        now: Instant,
    ) -> Result<PlacementChange, OwnershipError> {
        ShardRouter::replace_membership(self, update, now)
    }

    // formal: core — Read the published view while the router holds its lock. | routing::snapshot_publication
    fn snapshot(&self, now: Instant) -> Option<Arc<ShardView>> {
        ShardRouter::snapshot(self, now)
    }

    // formal: blocked — Publish the same tracing fields for the confirmed revision. | lifecycle_wake_advances_once_per_confirmed_local_generation
    fn report_revision(&self, current: Option<&Arc<ShardView>>, now: Instant) {
        tracing::debug!(
            assigned = current.map_or(0, |view| view.my_assigned_buckets().len()),
            sample_sequence = current.map(|view| view.sample_sequence()),
            placement_revision = current.map(|view| view.placement_revision()),
            member_rank = current.and_then(|view| view.local_rank),
            valid_for_ms = current.map(|view| view.valid_until().duration_since(now).as_millis() as u64),
            "shard placement revised",
        );
    }

    // formal: no decision — Observe whether the current local assignment has buckets.
    fn assigned(&self, current: &Arc<ShardView>) -> bool {
        !current.my_assigned_buckets().is_empty()
    }

    // formal: no decision — Return the current view generation.
    fn generation(&self, current: &Arc<ShardView>) -> u64 {
        current.routing_generation
    }

    // formal: no decision — Return the current view expiry.
    fn valid_until(&self, current: &Arc<ShardView>) -> Instant {
        current.valid_until()
    }

    // formal: blocked — Withdraw the published view under its lock. | lifecycle_wake_advances_once_per_confirmed_local_generation
    fn drain(&self) {
        ShardRouter::drain(self);
    }
}
