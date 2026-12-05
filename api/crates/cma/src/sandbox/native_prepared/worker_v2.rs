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

use layer2_core::{sandbox::WarmSandboxState, warm_pool::WarmPoolLane, SandboxId};
use layer3_adapter::{HomeVolumePolicy, HomeVolumeRequest};
use tokio::{
    sync::watch,
    task::JoinHandle,
    time::{Instant, MissedTickBehavior},
};

use crate::{
    agent_manager::{
        relay::{PreparedPickup, WakeAfterCommit, WorkKind},
        shard_router::DispatchRouting,
    },
    store::warm_pools_v2::{
        adapter_contract::{
            ClaimAuthority, DetachedHomeAuthority, NativePoolControlV2Port, V2ClaimRequest,
        },
        PreparedRefillGuardInput, WarmPoolV2Store,
    },
    telemetry::evidence::Stamp,
    warm_pools_v2::metrics::{prepared_pass, prepared_read, PreparedPassCause},
};

#[path = "worker.rs"]
mod reservations;
pub(crate) use reservations::PreparedReservationRunner;

/// Low-frequency safety tick replacing the legacy 2-second polling loop.
pub(crate) const SAFETY_TICK_INTERVAL: Duration = Duration::from_secs(30);
const DEFAULT_MAX_REFILLS_PER_PASS: usize = 4;

/// Summary of a single non-terminal prepared sandbox slot in a lane buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreparedSlotSummary {
    pub sandbox_id: SandboxId,
    pub state: WarmSandboxState,
    pub image: String,
}

/// Durable prepared-buffer storage port invoked by `NativePreparedWorkerV2`.
#[async_trait::async_trait]
pub(crate) trait PreparedBufferPort: Send + Sync {
    /// List active (`Preparing`, `Bootstrapping`, `Ready`) prepared slots for `lane`.
    async fn list_lane_slots(&self, lane: WarmPoolLane)
        -> Result<Vec<PreparedSlotSummary>, String>;

    /// Mark a stale-image slot `Retiring` immediately on lane release cutover.
    async fn mark_slot_retiring(&self, sandbox_id: &SandboxId, reason: &str) -> Result<(), String>;

    /// Record a freshly claimed and adopted prepared slot ready for bootstrap.
    async fn record_claimed_slot(
        &self,
        lane: WarmPoolLane,
        sandbox_id: &SandboxId,
        image: &str,
        authority: &DetachedHomeAuthority,
    ) -> Result<(), String>;
}

/// Desired steady-state prepared buffer counts per lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PreparedBufferTargets {
    pub agent: usize,
    pub machine: usize,
}

impl PreparedBufferTargets {
    pub(crate) const fn for_lane(self, lane: WarmPoolLane) -> usize {
        match lane {
            WarmPoolLane::Agent => self.agent,
            WarmPoolLane::Machine => self.machine,
        }
    }
}

/// Counters emitted by one `reconcile_once` pass for observability and unit verification.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PreparedReconcileSummary {
    pub drained_for_cutover: usize,
    pub refilled: usize,
    pub aborted: usize,
    pub skipped_no_pool: usize,
}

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
    home_policy: HomeVolumePolicy,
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
        home_policy: HomeVolumePolicy,
        targets: PreparedBufferTargets,
    ) -> Self {
        Self {
            store,
            adapter,
            buffer,
            routing,
            wake,
            home_policy,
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
                                    || summary.refilled > 0
                                    || summary.aborted > 0
                                    || summary.skipped_no_pool > 0 =>
                            {
                                tracing::debug!(
                                    drained = summary.drained_for_cutover,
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
            // Only the reservation query counts; the lane-release read does not.
            prepared_read(cause);
            let slots = self.buffer.list_lane_slots(lane).await?;

            // Immediate cutover drain: retire only slots whose image differs from active_image.
            // Healthy slots matching active_image are never retired by age (zero 30m self-destruct).
            let mut matching_live = 0_usize;
            for slot in &slots {
                if !matches!(
                    slot.state,
                    WarmSandboxState::Preparing
                        | WarmSandboxState::Bootstrapping
                        | WarmSandboxState::Ready
                ) {
                    continue;
                }
                if slot.image != active_image {
                    self.buffer
                        .mark_slot_retiring(&slot.sandbox_id, "lane_release_cutover")
                        .await?;
                    summary.drained_for_cutover += 1;
                } else {
                    matching_live += 1;
                }
            }

            if desired == 0 || matching_live >= desired {
                continue;
            }
            let deficit = (desired - matching_live).min(self.max_refills_per_pass);
            let cached_pool = lane_doc
                .release
                .active_default_pool_id
                .as_deref()
                .and_then(|pool_id| self.adapter.get_cached(pool_id))
                .or_else(|| self.adapter.select_cached(active_image, Some(lane)));
            let Some(pool) = cached_pool else {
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
        let sandbox_id = SandboxId(format!(
            "prep-{}-{}",
            lane.as_str(),
            uuid::Uuid::new_v4().simple()
        ));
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

        let home_request = HomeVolumeRequest {
            volume_id: format!("home-{}", sandbox_id.as_str()),
            sandbox_id: sandbox_id.as_str().to_owned(),
            policy: self.home_policy.clone(),
            scope: None,
        };
        home_request.validate().map_err(|error| error.to_string())?;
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
                    %error,
                    "prepared buffer v2 claim/adopt aborted; activating PoolClaimCleanup"
                );
                let _ = self
                    .store
                    .tx_activate_pool_claim_cleanup_on_abort(&receipt.debt_key, None, now_ms)
                    .await;
                self.wake.outbox_committed(sandbox_id.as_str());
                return Ok(false);
            }
        };

        if let Err(error) = self
            .buffer
            .record_claimed_slot(lane, &sandbox_id, active_image, &authority)
            .await
        {
            let _ = self
                .store
                .tx_activate_pool_claim_cleanup_on_abort(
                    &receipt.debt_key,
                    Some(authority.sandbox_name.as_str()),
                    now_ms,
                )
                .await;
            self.wake.outbox_committed(sandbox_id.as_str());
            return Err(error);
        }

        match self
            .store
            .tx_commit_prepared_adoption(&receipt.claim_key, &receipt.debt_key, now_ms)
            .await
        {
            Ok(decremented_pool_id) => {
                if let Some(pool_id) = decremented_pool_id {
                    self.wake.warm_pool_committed(&pool_id);
                }
                Ok(true)
            }
            Err(error) => {
                let _ = self
                    .store
                    .tx_activate_pool_claim_cleanup_on_abort(
                        &receipt.debt_key,
                        Some(authority.sandbox_name.as_str()),
                        now_ms,
                    )
                    .await;
                self.wake.outbox_committed(sandbox_id.as_str());
                Err(error.to_string())
            }
        }
    }
}

fn now_ms() -> i64 {
    mongodb::bson::DateTime::now().timestamp_millis()
}

#[cfg(test)]
#[path = "worker_v2_tests.rs"]
pub(crate) mod tests;
