//! Event-driven `PoolOp 6` prepared-buffer worker (`NativePreparedWorkerV2`).
//!
//! Replaces the legacy 2-second polling ticker and 30-minute age-based
//! forced self-destruct loop with pure event-driven reconciliation:
//! - Wakes immediately on `WorkKind::PreparedBuffer` consumption/cutover pokes
//!   and Layer-3 pool reflector `watch_changed()` notifications.
//! - Retains a 30-second safety tick that performs zero mutations when idle.
//! - Drains `Ready` / `Preparing` / `Bootstrapping` slots immediately when the
//!   lane's `active_image` cuts over, never because of wall-clock age.
//! - Refills deficits through `PoolOp 2` using `SYSTEM_WARM_POOL_OWNER_ID`.

use std::{sync::Arc, time::Duration};

use layer2_core::{warm_pool::WarmPoolLane, OutboxStatus, SandboxId};
use tokio::{
    sync::watch,
    task::JoinHandle,
    time::{Instant, MissedTickBehavior},
};

use super::worker_v2_port::{LaneSlotCounts, Trigger};
pub(crate) use super::worker_v2_port::{
    PreparedBufferPort, PreparedBufferTargets, PreparedPoolIdentity, PreparedReconcileSummary,
    PreparedSlotAdoption, PreparedSlotSummary,
};
use crate::{
    agent_manager::{
        relay::{PreparedPickup, WakeAfterCommit, WorkKind},
        shard_router::DispatchRouting,
    },
    store::outbox_debts::GuardOutcome,
    store::warm_pools_v2::{
        adapter_contract::{ClaimAuthority, NativePoolControlV2Port, V2ClaimRequest},
        ClaimGuardReceipt, LaneReleaseDoc, PreparedRefillGuardInput, WarmPoolV2Store,
    },
    telemetry::evidence::Stamp,
    warm_pools_v2::metrics::{prepared_pass, prepared_read, PreparedPassCause},
};

/// Low-frequency safety tick replacing the legacy 2-second polling loop.
pub(crate) const SAFETY_TICK_INTERVAL: Duration = Duration::from_secs(30);
const DEFAULT_MAX_REFILLS_PER_PASS: usize = 4;

#[derive(Debug)]
enum RefillOutcome {
    Refilled,
    Aborted,
    Stopped,
}

/// Event-driven `PoolOp 6` prepared-buffer worker.
pub(crate) struct NativePreparedWorkerV2 {
    store: Arc<dyn WarmPoolV2Store>,
    adapter: Arc<dyn NativePoolControlV2Port>,
    buffer: Arc<dyn PreparedBufferPort>,
    routing: DispatchRouting,
    wake: WakeAfterCommit,
    targets: PreparedBufferTargets,
    max_refills_per_pass: usize,
    shutdown: Option<watch::Receiver<bool>>,
}

impl NativePreparedWorkerV2 {
    pub(crate) fn new(
        store: Arc<dyn WarmPoolV2Store>,
        adapter: Arc<dyn NativePoolControlV2Port>,
        buffer: Arc<dyn PreparedBufferPort>,
        routing: DispatchRouting,
        wake: WakeAfterCommit,
        targets: PreparedBufferTargets,
    ) -> Self {
        Self {
            store,
            adapter,
            buffer,
            routing,
            wake,
            targets,
            max_refills_per_pass: DEFAULT_MAX_REFILLS_PER_PASS,
            shutdown: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_shutdown(mut self, shutdown: watch::Receiver<bool>) -> Self {
        self.shutdown = Some(shutdown);
        self
    }

    fn is_stopping(&self) -> bool {
        self.shutdown.as_ref().is_some_and(|stop| *stop.borrow())
    }

    fn can_mutate_lane(&self, lane: WarmPoolLane) -> bool {
        !self.is_stopping()
            && self.routing.snapshot(Instant::now()).is_some_and(|view| {
                view.work_scope()
                    .is_some_and(|scope| scope.buckets.contains(&lane.shard_id()))
            })
    }

    /// Spawn the event-driven prepared-buffer loop on the current Tokio runtime.
    pub(crate) fn spawn(mut self, mut shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        self.shutdown = Some(shutdown.clone());
        tokio::spawn(async move {
            let worker = Arc::new(self);
            let prepared_wake = worker.wake.lane_notify(WorkKind::PreparedBuffer);
            let mut watch_rx = worker.adapter.watch_changed();
            let mut watch_open = true;
            let mut safety_tick = tokio::time::interval(SAFETY_TICK_INTERVAL);
            safety_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
            let mut trigger = Trigger::Pass(PreparedPassCause::Startup);

            'outer: loop {
                if *shutdown.borrow() {
                    break;
                }
                if let Some(view) = worker.routing.snapshot(Instant::now()) {
                    if let Some(scope) = view.work_scope() {
                        // Receipts are credited only against the lanes this pass owns.
                        let cause = worker.pick_up(trigger, scope.buckets);
                        match worker.reconcile_once(cause, scope.buckets, now_ms()).await {
                            Ok(s) if s.has_activity() => {
                                tracing::debug!(
                                    drained = s.drained_for_cutover,
                                    drained_surplus = s.drained_for_surplus,
                                    refilled = s.refilled,
                                    aborted = s.aborted,
                                    skipped_no_pool = s.skipped_no_pool,
                                    "prepared buffer v2 reconcile pass completed"
                                );
                            }
                            Ok(_) => {}
                            Err(error) => {
                                tracing::warn!(%error, "prepared buffer v2 reconcile deferred");
                            }
                        }
                    }
                }
                trigger = loop {
                    if *shutdown.borrow() {
                        break 'outer;
                    }
                    tokio::select! {
                        biased;
                        _ = shutdown.changed() => break 'outer,
                        _ = prepared_wake.notified() => break Trigger::Handoff,
                        changed = watch_rx.changed(), if watch_open => {
                            if changed.is_err() {
                                watch_open = false;
                            } else {
                                break Trigger::Pass(PreparedPassCause::Reflector);
                            }
                        }
                        _ = safety_tick.tick() => break Trigger::Pass(PreparedPassCause::SafetyTick),
                    }
                };
            }
        })
    }

    /// Take the receipts for the lanes this pass owns. Each consumption is
    /// picked up individually, however many wakes coalesced; receipts for
    /// other lanes go on to their owners. A hand-off wake names its pass by
    /// what it carried.
    fn pick_up(&self, trigger: Trigger, owned: &[u16]) -> PreparedPassCause {
        let pickup: PreparedPickup = self.wake.prepared_pickup(owned);
        let at = Stamp::now();
        for consumption in &pickup.consumptions {
            consumption.log_pickup(at);
        }
        match trigger {
            Trigger::Pass(cause) => cause,
            Trigger::Handoff if !pickup.consumptions.is_empty() => PreparedPassCause::Consumption,
            Trigger::Handoff if pickup.cutover => PreparedPassCause::Cutover,
            Trigger::Handoff => PreparedPassCause::Relay,
        }
    }

    /// Execute one idempotent reconciliation pass over the caller's owned shard buckets.
    pub(crate) async fn reconcile_once(
        &self,
        cause: PreparedPassCause,
        owned_shards: &[u16],
        now_ms: i64,
    ) -> Result<PreparedReconcileSummary, String> {
        if self.is_stopping() {
            return Ok(PreparedReconcileSummary::default());
        }
        prepared_pass(cause);
        let lanes = self
            .store
            .list_owned_lane_releases(owned_shards)
            .await
            .map_err(|error| error.to_string())?;
        let mut summary = PreparedReconcileSummary::default();
        for lane_doc in lanes {
            self.reconcile_lane(cause, lane_doc, now_ms, &mut summary)
                .await?;
        }
        Ok(summary)
    }

    async fn reconcile_lane(
        &self,
        cause: PreparedPassCause,
        lane_doc: LaneReleaseDoc,
        now_ms: i64,
        summary: &mut PreparedReconcileSummary,
    ) -> Result<(), String> {
        let lane = lane_doc.release.lane;
        if !self.can_mutate_lane(lane) {
            return Ok(());
        }
        let desired = self.targets.for_lane(lane);
        let Some(active_image) = lane_doc.release.active_image.as_deref() else {
            return Ok(());
        };
        let release_seq = lane_doc.release.release_seq;
        let active_pool_id = lane_doc.release.active_default_pool_id.as_deref();
        let cached_selected = active_pool_id
            .and_then(|pool_id| self.adapter.get_cached(pool_id))
            .filter(|pool| pool.image == active_image);
        // Only the reservation query counts; the lane-release read does not.
        prepared_read(cause);
        let slots = self.buffer.list_lane_slots(lane).await?;

        let identity = match (cached_selected.as_ref(), active_pool_id) {
            (Some(pool), _) => PreparedPoolIdentity::from_cached(release_seq, pool),
            (None, Some(pid)) if !slots.is_empty() => {
                let Some(resolved) = self
                    .buffer
                    .resolve_pool_identity(lane, active_image, release_seq, pid)
                    .await?
                else {
                    return Ok(());
                };
                resolved
            }
            (None, pid) => PreparedPoolIdentity {
                release_seq,
                pool_id: pid.map(str::to_owned),
                ..Default::default()
            },
        };
        if !self.can_mutate_lane(lane) {
            return Ok(());
        }

        let mut counts = LaneSlotCounts::classify(&slots, active_image, &identity);
        let force_sync = matches!(
            cause,
            PreparedPassCause::Startup | PreparedPassCause::Cutover
        );
        let needs_refill = counts.matching_live < desired;
        let release_accepted = self.buffer.accepts_release(lane, active_image);
        // Sync the durable target before any retirement or refill mutation.
        if release_accepted
            && (!counts.old_image_slots.is_empty()
                || counts.gen_mismatched_live > 0
                || counts.matching_live > desired
                || counts.due_work
                || needs_refill
                || force_sync)
        {
            self.buffer.sync_target(lane, active_image, desired).await?;
        }
        if release_accepted {
            for sandbox_id in &counts.old_image_slots {
                if !self.can_mutate_lane(lane) {
                    return Ok(());
                }
                if self
                    .buffer
                    .mark_old_image_slot_retiring(lane, active_image, &identity, sandbox_id)
                    .await?
                {
                    summary.drained_for_cutover += 1;
                    counts.retiring_slots += 1;
                    counts.due_work = true;
                    self.wake.outbox_committed(sandbox_id.as_str());
                }
            }
        }
        if release_accepted && counts.gen_mismatched_live > 0 && self.can_mutate_lane(lane) {
            let retired = self
                .buffer
                .mark_generation_mismatched_slots_retiring(lane, active_image, &identity, desired)
                .await?;
            summary.drained_for_cutover += retired;
            counts.gen_mismatched_live = counts.gen_mismatched_live.saturating_sub(retired);
            counts.retiring_slots += retired;
            counts.due_work |= retired > 0;
            if retired > 0 {
                self.wake.lane_notify(WorkKind::Outbox).notify_one();
            }
        }
        if release_accepted && counts.matching_live > desired && self.can_mutate_lane(lane) {
            let retired = self
                .buffer
                .mark_excess_slots_retiring(lane, active_image, &identity, desired)
                .await?;
            summary.drained_for_surplus += retired;
            counts.retiring_slots += retired;
            counts.due_work |= retired > 0 || desired == 0;
            counts.matching_live = counts.matching_live.saturating_sub(retired);
            if retired > 0 {
                self.wake.lane_notify(WorkKind::Outbox).notify_one();
            }
        }
        if (counts.due_work || (release_accepted && (needs_refill || force_sync)))
            && self.can_mutate_lane(lane)
        {
            let progressed = self
                .buffer
                .advance_lane(lane, active_image, desired)
                .await?;
            if progressed && counts.needs_follow_up(desired) {
                self.wake.lane_notify(WorkKind::PreparedBuffer).notify_one();
            }
        }
        if !release_accepted || !needs_refill || !self.can_mutate_lane(lane) {
            return Ok(());
        }
        let deficit = (desired - counts.matching_live).min(self.max_refills_per_pass);
        // When the lane pins an active_default_pool_id, defer refill on cache miss
        // rather than falling back to another same-image pool.
        let refill_pool = if active_pool_id.is_some() {
            cached_selected
        } else {
            self.adapter.select_cached(active_image, Some(lane))
        };
        let Some(pool) = refill_pool else {
            summary.skipped_no_pool += deficit;
            return Ok(());
        };

        for _ in 0..deficit {
            if !self.can_mutate_lane(lane) || !self.buffer.accepts_release(lane, active_image) {
                break;
            }
            match self
                .refill_one_slot(
                    lane,
                    active_image,
                    &pool.pool_id,
                    &pool.template_name,
                    now_ms,
                )
                .await
            {
                Ok(RefillOutcome::Refilled) => summary.refilled += 1,
                Ok(RefillOutcome::Aborted) => summary.aborted += 1,
                Ok(RefillOutcome::Stopped) => break,
                Err(error) => {
                    tracing::warn!(
                        lane = lane.as_str(),
                        pool_id = %pool.pool_id,
                        %error,
                        "prepared buffer v2 slot refill deferred"
                    );
                    summary.aborted += 1;
                    break;
                }
            }
        }
        Ok(())
    }

    async fn refill_one_slot(
        &self,
        lane: WarmPoolLane,
        active_image: &str,
        pool_id: &str,
        template_name: &str,
        now_ms: i64,
    ) -> Result<RefillOutcome, String> {
        if !self.can_mutate_lane(lane) {
            return Ok(RefillOutcome::Stopped);
        }
        let sandbox_id = SandboxId::generate();
        let home_request = self
            .buffer
            .reserve_home_request(lane, active_image, &sandbox_id)
            .await?;
        home_request.validate().map_err(|error| error.to_string())?;
        if !self.can_mutate_lane(lane) {
            return Ok(RefillOutcome::Stopped);
        }
        let op_id = format!("prepared-refill:{}", sandbox_id.as_str());
        let receipt = self
            .store
            .tx_select_pool_for_prepared_refill(&PreparedRefillGuardInput {
                sandbox_id: sandbox_id.clone(),
                op_id,
                op_fence: 1,
                generation: 1,
                pool_id: pool_id.to_owned(),
                now_ms,
            })
            .await
            .map_err(|error| error.to_string())?;
        if !self.can_mutate_lane(lane) {
            self.activate_cleanup(&receipt, &sandbox_id, None, now_ms)
                .await?;
            return Ok(RefillOutcome::Aborted);
        }

        let claim_req = V2ClaimRequest {
            sandbox_id: sandbox_id.as_str().to_owned(),
            pool_id: receipt.pool_id.clone(),
            template_name: template_name.to_owned(),
            authority: ClaimAuthority {
                pool_id: receipt.pool_id.clone(),
                sandbox_id: sandbox_id.as_str().to_owned(),
                fence: layer3_adapter::agent_sandbox::V2ClaimFence {
                    op_id: receipt.op_id.clone(),
                    op_fence: receipt.op_fence,
                    claim_key: receipt.claim_key.clone(),
                    claim_name: receipt.claim_name.clone(),
                },
            },
            home_volume_request: home_request,
            runtime_generation: 1,
        };

        let authority = match self.adapter.claim_and_adopt_once(&claim_req).await {
            Ok(authority) => authority,
            Err(error) => {
                tracing::warn!(
                    sandbox_id = sandbox_id.as_str(),
                    pool_id = %receipt.pool_id,
                    op_fence = receipt.op_fence,
                    %error,
                    "prepared buffer v2 claim/adopt aborted; activating PoolClaimCleanup"
                );
                self.activate_cleanup(&receipt, &sandbox_id, None, now_ms)
                    .await?;
                return Ok(RefillOutcome::Aborted);
            }
        };

        let slot = PreparedSlotAdoption {
            lane,
            sandbox_id: &sandbox_id,
            image: active_image,
            authority: &authority,
            claim: &receipt,
            now_ms,
        };
        match self
            .buffer
            .commit_claimed_slot(self.store.as_ref(), slot)
            .await
        {
            Ok(decremented_pool_id) => {
                if let Some(pool_id) = decremented_pool_id {
                    self.wake.warm_pool_committed(&pool_id);
                }
                self.wake.lane_notify(WorkKind::PreparedBuffer).notify_one();
                Ok(RefillOutcome::Refilled)
            }
            Err(error) => {
                self.activate_cleanup(&receipt, &sandbox_id, Some(&authority.sandbox_name), now_ms)
                    .await?;
                Err(error.to_string())
            }
        }
    }

    async fn activate_cleanup(
        &self,
        receipt: &ClaimGuardReceipt,
        sandbox_id: &SandboxId,
        member: Option<&str>,
        now_ms: i64,
    ) -> Result<(), String> {
        match self
            .store
            .tx_activate_pool_claim_cleanup_on_abort(&receipt.debt_key, member, now_ms)
            .await
            .map_err(|error| error.to_string())?
        {
            GuardOutcome::Applied(OutboxStatus::Pending)
            | GuardOutcome::Existing(OutboxStatus::Pending) => {
                self.wake.outbox_committed(sandbox_id.as_str());
                Ok(())
            }
            _ => Err("prepared claim cleanup is not pending".into()),
        }
    }
}

fn now_ms() -> i64 {
    mongodb::bson::DateTime::now().timestamp_millis()
}

#[cfg(test)]
#[path = "worker_v2_tests.rs"]
pub(crate) mod tests;
