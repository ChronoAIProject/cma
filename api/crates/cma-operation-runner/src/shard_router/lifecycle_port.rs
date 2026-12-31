use super::*;
use crate::agent_ownership::heartbeat_diagnostics::heartbeat_diagnostic_millis;
use crate::shard_lifecycle::{
    lifecycle_generations_match, lifecycle_scope_is_live, run_membership_updates,
    ShardLifecyclePort,
};
use tokio::sync::Notify;

impl DispatchRouting {
    /// Pair the elected shards with live incarnations from the same confirmed
    /// generation. Draining members retain custody until durable expiry.
    // formal: core — Observe the same generation and sample both strict deadlines before retaining live incarnations. | shard_lifecycle::lifecycle_generations_match
    pub fn lifecycle_scope(&self) -> Option<(Arc<ShardView>, Vec<String>)> {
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
    pub async fn run_membership_updates(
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

    // formal: no decision — Read the published view at the supplied timestamp.
    fn snapshot(&self, now: Instant) -> Option<Arc<ShardView>> {
        ShardRouter::snapshot(self, now)
    }

    // formal: core — Trace the revised view and its remaining milliseconds. | agent_ownership::heartbeat_diagnostics::heartbeat_diagnostic_millis
    fn report_revision(&self, current: Option<&Arc<ShardView>>, now: Instant) {
        let mut valid_for_ms = None;
        if let Some(view) = current {
            let remaining = view.valid_until().duration_since(now);
            valid_for_ms = Some(heartbeat_diagnostic_millis(remaining.as_millis()));
        }
        tracing::debug!(
            assigned = current.map_or(0, |view| view.my_assigned_buckets().len()),
            sample_sequence = current.map(|view| view.sample_sequence()),
            placement_revision = current.map(|view| view.placement_revision()),
            member_rank = current.and_then(|view| view.local_rank),
            valid_for_ms,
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

    // formal: core — Drain the same router. | shard_lifecycle::shard_revision_notice
    fn drain(&self) {
        ShardRouter::drain(self);
    }
}
