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

use layer2_core::{sandbox::WarmSandboxState, warm_pool::WarmPoolLane, OutboxStatus, SandboxId};
use tokio::{
    sync::watch,
    task::JoinHandle,
    time::{Instant, MissedTickBehavior},
};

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
        ClaimGuardReceipt, PreparedRefillGuardInput, WarmPoolV2Store,
    },
    telemetry::evidence::Stamp,
    warm_pools_v2::metrics::{prepared_pass, prepared_read, PreparedPassCause},
};

/// Low-frequency safety tick replacing the legacy 2-second polling loop.
pub(crate) const SAFETY_TICK_INTERVAL: Duration = Duration::from_secs(30);
const DEFAULT_MAX_REFILLS_PER_PASS: usize = 4;

/// What woke the worker for its next pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Trigger {
    /// The PreparedBuffer hand-off: receipts, a cutover or a relayed Poke.
    Handoff,
    /// Any other cause, named as it is.
    Pass(PreparedPassCause),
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
        }
    }

    /// Spawn the event-driven prepared-buffer loop on the current Tokio runtime.
    pub(crate) fn spawn(self, mut shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        tokio::spawn(async move {
            let worker = Arc::new(self);
            let prepared_wake = worker.wake.lane_notify(WorkKind::PreparedBuffer);
            let mut watch_rx = worker.adapter.watch_changed();
            let mut safety_tick = tokio::time::interval(SAFETY_TICK_INTERVAL);
            safety_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
            let mut trigger = Trigger::Pass(PreparedPassCause::Startup);

            loop {
                if *shutdown.borrow() {
                    break;
                }
                if let Some(view) = worker.routing.snapshot(Instant::now()) {
                    if let Some(scope) = view.work_scope() {
                        // Receipts are credited only against the lanes this pass owns.
                        let cause = worker.pick_up(trigger, scope.buckets);
                        match worker.reconcile_once(cause, scope.buckets, now_ms()).await {
                            Ok(summary)
                                if summary.drained_for_cutover > 0
                                    || summary.drained_for_surplus > 0
                                    || summary.refilled > 0
                                    || summary.aborted > 0
                                    || summary.skipped_no_pool > 0 =>
                            {
                                tracing::debug!(
                                    drained = summary.drained_for_cutover,
                                    drained_surplus = summary.drained_for_surplus,
                                    refilled = summary.refilled,
                                    aborted = summary.aborted,
                                    skipped_no_pool = summary.skipped_no_pool,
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
                trigger = tokio::select! {
                    biased;
                    _ = shutdown.changed() => break,
                    _ = prepared_wake.notified() => Trigger::Handoff,
                    changed = watch_rx.changed() => {
                        if changed.is_err() {
                            // Reflector closed; fall back to safety tick until shutdown.
                            safety_tick.tick().await;
                            Trigger::Pass(PreparedPassCause::SafetyTick)
                        } else {
                            Trigger::Pass(PreparedPassCause::Reflector)
                        }
                    }
                    _ = safety_tick.tick() => Trigger::Pass(PreparedPassCause::SafetyTick),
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
        prepared_pass(cause);
        let lanes = self
            .store
            .list_owned_lane_releases(owned_shards)
            .await
            .map_err(|error| error.to_string())?;
        let mut summary = PreparedReconcileSummary::default();

        for lane_doc in lanes {
            let lane = lane_doc.release.lane;
            let desired = self.targets.for_lane(lane);
            let Some(active_image) = lane_doc.release.active_image.as_deref() else {
                continue;
            };
            let release_seq = lane_doc.release.release_seq;
            let active_pool_id = lane_doc.release.active_default_pool_id.as_deref();
            let cached_selected = active_pool_id
                .and_then(|pool_id| self.adapter.get_cached(pool_id))
                .filter(|pool| pool.image == active_image);
            // Only the reservation query counts; the lane-release read does not.
            prepared_read(cause);
            let slots = self.buffer.list_lane_slots(lane).await?;

            let identity = if let Some(pool) = cached_selected.as_ref() {
                PreparedPoolIdentity {
                    release_seq,
                    pool_id: Some(pool.pool_id.clone()),
                    template_name: Some(pool.template_name.clone()),
                    pool_uid: pool.pool_uid.clone(),
                    template_uid: pool.template_uid.clone(),
                }
            } else if let Some(pid) = active_pool_id {
                if slots.is_empty() {
                    PreparedPoolIdentity {
                        release_seq,
                        pool_id: Some(pid.to_owned()),
                        ..Default::default()
                    }
                } else {
                    let Some(resolved) = self
                        .buffer
                        .resolve_pool_identity(lane, active_image, release_seq, pid)
                        .await?
                    else {
                        continue;
                    };
                    resolved
                }
            } else {
                PreparedPoolIdentity {
                    release_seq,
                    ..Default::default()
                }
            };

            let mut old_image_slots = Vec::new();
            let mut gen_mismatched_live = 0_usize;
            let mut matching_live = 0_usize;
            let mut due_work = false;
            for slot in &slots {
                if slot.state == WarmSandboxState::Retiring {
                    due_work = true;
                    continue;
                }
                if !matches!(
                    slot.state,
                    WarmSandboxState::Preparing
                        | WarmSandboxState::Bootstrapping
                        | WarmSandboxState::Ready
                ) {
                    continue;
                }
                if slot.image != active_image {
                    old_image_slots.push(slot.sandbox_id.clone());
                    due_work = true;
                } else if !slot.matches_target(active_image, &identity) {
                    gen_mismatched_live += 1;
                    due_work |= slot.state != WarmSandboxState::Ready;
                } else {
                    matching_live += 1;
                    due_work |= slot.state != WarmSandboxState::Ready;
                }
            }

            let has_old_image = !old_image_slots.is_empty();
            let has_gen_mismatch = gen_mismatched_live > 0;
            let has_surplus = matching_live > desired;
            let needs_refill = matching_live < desired;
            // Sync the durable target before any retirement or refill mutation.
            if has_old_image
                || has_gen_mismatch
                || has_surplus
                || due_work
                || needs_refill
                || matches!(
                    cause,
                    PreparedPassCause::Startup | PreparedPassCause::Cutover
                )
            {
                self.buffer
                    .sync_target(lane, active_image, desired)
                    .await?;
            }
            for sandbox_id in &old_image_slots {
                if self
                    .buffer
                    .mark_old_image_slot_retiring(lane, active_image, &identity, sandbox_id)
                    .await?
                {
                    summary.drained_for_cutover += 1;
                    due_work = true;
                }
            }
            if has_gen_mismatch {
                let retired = self
                    .buffer
                    .mark_generation_mismatched_slots_retiring(
                        lane,
                        active_image,
                        &identity,
                        desired,
                    )
                    .await?;
                summary.drained_for_cutover += retired;
                gen_mismatched_live = gen_mismatched_live.saturating_sub(retired);
                due_work |= retired > 0;
            }
            if has_surplus {
                let retired = self
                    .buffer
                    .mark_excess_slots_retiring(lane, active_image, &identity, desired)
                    .await?;
                summary.drained_for_surplus += retired;
                due_work |= retired > 0 || desired == 0;
                matching_live = matching_live.saturating_sub(retired);
            }
            if due_work
                || needs_refill
                || matches!(
                    cause,
                    PreparedPassCause::Startup | PreparedPassCause::Cutover
                )
            {
                let progressed = self
                    .buffer
                    .advance_lane(lane, active_image, desired)
                    .await?;
                if progressed && (matching_live > desired || gen_mismatched_live > 0) {
                    self.wake.lane_notify(WorkKind::PreparedBuffer).notify_one();
                }
            }
            if !needs_refill {
                continue;
            }
            let deficit = (desired - matching_live).min(self.max_refills_per_pass);
            // When the lane pins an active_default_pool_id, defer refill on cache miss
            // rather than falling back to another same-image pool.
            let refill_pool = if active_pool_id.is_some() {
                cached_selected
            } else {
                self.adapter.select_cached(active_image, Some(lane))
            };
            let Some(pool) = refill_pool else {
                summary.skipped_no_pool += deficit;
                continue;
            };

            for _ in 0..deficit {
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
                    Ok(true) => summary.refilled += 1,
                    Ok(false) => summary.aborted += 1,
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
        }

        Ok(summary)
    }

    async fn refill_one_slot(
        &self,
        lane: WarmPoolLane,
        active_image: &str,
        pool_id: &str,
        template_name: &str,
        now_ms: i64,
    ) -> Result<bool, String> {
        let sandbox_id = SandboxId::generate();
        let home_request = self
            .buffer
            .reserve_home_request(lane, active_image, &sandbox_id)
            .await?;
        home_request.validate().map_err(|error| error.to_string())?;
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
                return Ok(false);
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
                Ok(true)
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
