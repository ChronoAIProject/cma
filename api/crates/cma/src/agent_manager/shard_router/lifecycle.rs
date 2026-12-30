use super::*;
use tokio::{sync::Notify, time::sleep_until};

impl DispatchRouting {
    /// Pair the elected shards with live incarnations from the same confirmed
    /// generation. Draining members retain custody until durable expiry.
    pub(crate) fn lifecycle_scope(&self) -> Option<(Arc<ShardView>, Vec<String>)> {
        let DispatchMembership::Coordinator { updates, .. } = &self.source else {
            return None;
        };
        let view = self.snapshot(Instant::now())?;
        let membership = updates.borrow();
        let MembershipUpdate::Confirmed(sample) = &*membership else {
            return None;
        };
        if sample.routing_generation != view.routing_generation
            || Instant::now() >= sample.valid_until.min(view.valid_until)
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
    // formal: blocked — Tokio watches, notifications and clock waits execute the runner's lifecycle cursor decision. | lifecycle_wake_advances_once_per_confirmed_local_generation
    pub(crate) async fn run_membership_updates(
        &self,
        coordinator: &OwnershipCoordinator,
        lanes: &[Arc<Notify>],
        lifecycle: Option<&Notify>,
        mut shutdown: watch::Receiver<bool>,
    ) {
        let mut updates = coordinator.subscribe_membership();
        let mut lifecycle_generation = None;
        loop {
            if *shutdown.borrow() {
                break;
            }
            let update = updates.borrow_and_update().clone();
            let now = Instant::now();
            let change = self.replace_membership(&update, now);
            let current = self.snapshot(now);
            match change {
                Ok(change) if change.revised => {
                    tracing::debug!(
                        assigned = current
                            .as_ref()
                            .map_or(0, |view| view.my_assigned_buckets().len()),
                        sample_sequence = current.as_ref().map(|view| view.sample_sequence()),
                        placement_revision = current.as_ref().map(|view| view.placement_revision()),
                        member_rank = current.as_ref().and_then(|view| view.local_rank),
                        valid_for_ms = current.as_ref().map(|view| view
                            .valid_until()
                            .duration_since(now)
                            .as_millis()
                            as u64),
                        "shard placement revised",
                    );
                    if change.wake_local_lanes && coordinator.is_ready() {
                        for lane in lanes {
                            lane.notify_one();
                        }
                    }
                }
                Ok(_) => {}
                Err(error) => tracing::warn!(%error, "shard membership publication refused"),
            }

            // Receiver qualification can publish this placement before the
            // membership consumer runs. Lifecycle delivery has its own cursor.
            if let (Some(wake), Some(view)) = (lifecycle, &current) {
                if let Some(generation) = routing::lifecycle_wake_generation(
                    coordinator.is_ready(),
                    !view.my_assigned_buckets().is_empty(),
                    lifecycle_generation,
                    view.routing_generation,
                ) {
                    lifecycle_generation = Some(generation);
                    wake.notify_one();
                }
            }

            let deadline = match update {
                MembershipUpdate::Confirmed(sample) => Some(sample.valid_until),
                MembershipUpdate::Unavailable { .. } => None,
            };
            let deadline = current.map(|view| view.valid_until()).or(deadline);
            tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
                changed = updates.changed() => {
                    if changed.is_err() {
                        break;
                    }
                }
                () = wait_for_expiry(deadline) => {
                    metrics::counter!("cma_shard_membership_refresh_total", "outcome" => "requested_on_expiry").increment(1);
                    coordinator.expire_membership_view();
                    coordinator.request_membership_refresh();
                }
            }
        }
        self.drain();
    }
}

async fn wait_for_expiry(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}
