//! Event-driven `PoolOp 6` prepared-buffer worker (`NativePreparedWorkerV2`).
//!
//! Wakes on `WorkKind::PreparedBuffer` handoffs and relevant pool reflector changes,
//! with a 60-second safety tick that emits zero mutations when idle.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use layer2_core::{warm_pool::WarmPoolLane, OutboxStatus, SandboxId};
use layer3_adapter::agent_sandbox::V2ClaimFence;
use tokio::{
    sync::watch,
    task::{JoinHandle, JoinSet},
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
    store::{
        outbox_debts::GuardOutcome,
        warm_pools_v2::{
            adapter_contract::{ClaimAuthority, NativePoolControlV2Port, V2ClaimRequest},
            ClaimGuardReceipt, LaneReleaseDoc, PreparedRefillGuardInput, WarmPoolV2Store,
        },
    },
    telemetry::evidence::Stamp,
    warm_pools_v2::metrics::{prepared_pass, prepared_read, PreparedPassCause},
};

/// Low-frequency safety tick replacing the legacy 2-second polling loop.
pub(crate) const SAFETY_TICK_INTERVAL: Duration = Duration::from_secs(60);
const DEFAULT_MAX_REFILLS_PER_PASS: usize = 4;

#[derive(Debug)]
enum RefillOutcome {
    Refilled,
    Aborted,
    Stopped,
}

struct WatchSnap {
    mask: u8,
    watch_all: bool,
    lanes: Vec<(
        WarmPoolLane,
        String,
        Option<String>,
        Option<PreparedPoolIdentity>,
    )>,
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
    watch_snap: Mutex<Option<WatchSnap>>,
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
            watch_snap: Mutex::new(None),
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

    fn with_owned<T>(&self, f: impl FnOnce(&[u16]) -> T) -> Option<T> {
        self.routing
            .snapshot(Instant::now())?
            .work_scope()
            .map(|s| f(s.buckets))
    }

    fn can_mutate_lane(&self, lane: WarmPoolLane) -> bool {
        !self.is_stopping()
            && self
                .with_owned(|b| b.contains(&lane.shard_id()))
                .unwrap_or(false)
    }

    /// Spawn the event-driven prepared-buffer loop on the current Tokio runtime.
    pub(crate) fn spawn(mut self, mut shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        self.shutdown = Some(shutdown.clone());
        tokio::spawn(async move {
            let worker = Arc::new(self);
            let wake = worker.wake.lane_notify(WorkKind::PreparedBuffer);
            let mut watch_rx = worker.adapter.watch_changed();
            let mut watch_open = true;
            let mut tick = tokio::time::interval_at(
                Instant::now() + SAFETY_TICK_INTERVAL,
                SAFETY_TICK_INTERVAL,
            );
            tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
            let mut in_flight = JoinSet::new();
            let mut pending = Some(PreparedPassCause::Startup);

            loop {
                if *shutdown.borrow() {
                    break;
                }
                if in_flight.is_empty() {
                    if let Some(cause) = pending.take() {
                        if let Some((c, b)) = worker
                            .with_owned(|b| (worker.pick_up(Trigger::Pass(cause), b), b.to_vec()))
                        {
                            let w = Arc::clone(&worker);
                            in_flight.spawn(async move { w.reconcile_once(c, &b, now_ms()).await });
                        }
                    }
                }
                tokio::select! {
                    biased;
                    _ = shutdown.changed() => break,
                    _ = wake.notified() => {
                        if let Some(c) = worker.with_owned(|b| worker.pick_up(Trigger::Handoff, b)) {
                            pending = Some(merge_cause(pending, c));
                        }
                    }
                    Some(done) = in_flight.join_next(), if !in_flight.is_empty() => match done {
                        Ok(Ok(s)) if s.has_activity() => tracing::debug!(
                            drained = s.drained_for_cutover,
                            drained_surplus = s.drained_for_surplus,
                            refilled = s.refilled,
                            aborted = s.aborted,
                            skipped_no_pool = s.skipped_no_pool,
                            "prepared buffer v2 reconcile pass completed"
                        ),
                        Ok(Ok(_)) => {}
                        Ok(Err(error)) => {
                            worker.set_watch_snap(None);
                            tracing::warn!(%error, "prepared buffer v2 reconcile deferred");
                        }
                        Err(error) => {
                            worker.set_watch_snap(None);
                            tracing::warn!(%error, "prepared buffer v2 reconcile task failed");
                        }
                    },
                    changed = watch_rx.changed(), if watch_open => if changed.is_err() {
                        watch_open = false;
                    } else if worker.reflector_change_matters() {
                        pending = Some(merge_cause(pending, PreparedPassCause::Reflector));
                    },
                    _ = tick.tick() => {
                        pending = Some(merge_cause(pending, PreparedPassCause::SafetyTick));
                    }
                }
            }
            while in_flight.join_next().await.is_some() {}
        })
    }

    fn pick_up(&self, trigger: Trigger, owned: &[u16]) -> PreparedPassCause {
        let pickup: PreparedPickup = self.wake.prepared_pickup(owned);
        let at = Stamp::now();
        for consumption in &pickup.consumptions {
            consumption.log_pickup(at);
        }
        match trigger {
            Trigger::Pass(_) if !pickup.consumptions.is_empty() => PreparedPassCause::Consumption,
            Trigger::Pass(cause) => cause,
            Trigger::Handoff if !pickup.consumptions.is_empty() => PreparedPassCause::Consumption,
            Trigger::Handoff if pickup.cutover => PreparedPassCause::Cutover,
            Trigger::Handoff => PreparedPassCause::Relay,
        }
    }

    fn cached_id(
        &self,
        lane: WarmPoolLane,
        img: &str,
        pid: Option<&str>,
    ) -> Option<PreparedPoolIdentity> {
        let pool = match pid {
            Some(p) => self.adapter.get_cached(p).filter(|c| c.image == img),
            None => self.adapter.select_cached(img, Some(lane)),
        }?;
        Some(PreparedPoolIdentity::from_cached(0, &pool))
    }

    fn set_watch_snap(&self, snap: Option<WatchSnap>) {
        if let Ok(mut guard) = self.watch_snap.lock() {
            *guard = snap;
        }
    }

    fn reflector_change_matters(&self) -> bool {
        let Some(mask) = self.with_owned(owned_lane_mask).filter(|&m| m != 0) else {
            return false;
        };
        let guard = self.watch_snap.lock().ok();
        guard.as_deref().and_then(Option::as_ref).is_none_or(|s| {
            s.mask != mask
                || s.watch_all
                || s.lanes
                    .iter()
                    .any(|(lane, img, pid, id)| self.cached_id(*lane, img, pid.as_deref()) != *id)
        })
    }

    /// Execute one idempotent reconciliation pass over the caller's owned shard buckets.
    pub(crate) async fn reconcile_once(
        &self,
        cause: PreparedPassCause,
        owned_shards: &[u16],
        now_ms: i64,
    ) -> Result<PreparedReconcileSummary, String> {
        let mask = owned_lane_mask(owned_shards);
        let mut summary = PreparedReconcileSummary::default();
        if self.is_stopping() || mask == 0 {
            self.set_watch_snap(Some(WatchSnap {
                mask,
                watch_all: false,
                lanes: Vec::new(),
            }));
            return Ok(summary);
        }
        let lane_docs = self
            .store
            .list_owned_lane_releases(owned_shards)
            .await
            .map_err(|e| e.to_string())?;
        if lane_docs.is_empty() {
            self.set_watch_snap(Some(WatchSnap {
                mask,
                watch_all: false,
                lanes: Vec::new(),
            }));
            return Ok(summary);
        }
        prepared_pass(cause);
        let mut lanes = Vec::with_capacity(lane_docs.len());
        for lane_doc in lane_docs {
            let r = &lane_doc.release;
            if let Some(img) = r.active_image.as_deref() {
                let pid = r.active_default_pool_id.as_deref();
                let id = self.cached_id(r.lane, img, pid);
                lanes.push((r.lane, img.to_owned(), r.active_default_pool_id.clone(), id));
            }
            self.reconcile_lane(cause, lane_doc, now_ms, &mut summary)
                .await?;
        }
        let watch_all = summary.skipped_no_pool > 0 || summary.aborted > 0;
        self.set_watch_snap(Some(WatchSnap {
            mask,
            watch_all,
            lanes,
        }));
        Ok(summary)
    }

    async fn reconcile_lane(
        &self,
        cause: PreparedPassCause,
        lane_doc: LaneReleaseDoc,
        now_ms: i64,
        summary: &mut PreparedReconcileSummary,
    ) -> Result<(), String> {
        let rel = &lane_doc.release;
        let lane = rel.lane;
        if !self.can_mutate_lane(lane) {
            return Ok(());
        }
        let desired = self.targets.for_lane(lane);
        let Some(img) = rel.active_image.as_deref() else {
            return Ok(());
        };
        let (seq, pid) = (rel.release_seq, rel.active_default_pool_id.as_deref());
        let cached = pid
            .and_then(|p| self.adapter.get_cached(p))
            .filter(|p| p.image == img);
        let buf = &self.buffer;
        // Only the reservation query counts; the lane-release read does not.
        prepared_read(cause);
        let slots = buf.list_lane_slots(lane).await?;
        let id = match (cached.as_ref(), pid) {
            (Some(pool), _) => PreparedPoolIdentity::from_cached(seq, pool),
            (None, Some(p)) if !slots.is_empty() => {
                match buf.resolve_pool_identity(lane, img, seq, p).await? {
                    Some(id) => id,
                    None => return Ok(()),
                }
            }
            (None, p) => PreparedPoolIdentity {
                release_seq: seq,
                pool_id: p.map(str::to_owned),
                ..Default::default()
            },
        };
        if !self.can_mutate_lane(lane) {
            return Ok(());
        }

        let mut counts = LaneSlotCounts::classify(&slots, img, &id);
        let force_sync = matches!(
            cause,
            PreparedPassCause::Startup | PreparedPassCause::Cutover
        );
        let needs_refill = counts.matching_live < desired;
        let accepted = buf.accepts_release(lane, img);
        if accepted {
            // Sync the durable target before any retirement or refill mutation.
            if !counts.old_image_slots.is_empty()
                || counts.gen_mismatched_live > 0
                || counts.matching_live > desired
                || counts.due_work
                || needs_refill
                || force_sync
            {
                buf.sync_target(lane, img, desired).await?;
            }
            for sid in &counts.old_image_slots {
                if !self.can_mutate_lane(lane) {
                    return Ok(());
                }
                if buf
                    .mark_old_image_slot_retiring(lane, img, &id, sid)
                    .await?
                {
                    summary.drained_for_cutover += 1;
                    counts.retiring_slots += 1;
                    counts.due_work = true;
                    self.wake.outbox_committed(sid.as_str());
                }
            }
            if counts.gen_mismatched_live > 0 && self.can_mutate_lane(lane) {
                let n = buf
                    .mark_generation_mismatched_slots_retiring(lane, img, &id, desired)
                    .await?;
                summary.drained_for_cutover += n;
                counts.gen_mismatched_live = counts.gen_mismatched_live.saturating_sub(n);
                counts.retiring_slots += n;
                counts.due_work |= n > 0;
                if n > 0 {
                    self.wake.lane_notify(WorkKind::Outbox).notify_one();
                }
            }
            if counts.matching_live > desired && self.can_mutate_lane(lane) {
                let n = buf
                    .mark_excess_slots_retiring(lane, img, &id, desired)
                    .await?;
                summary.drained_for_surplus += n;
                counts.retiring_slots += n;
                counts.due_work |= n > 0 || desired == 0;
                counts.matching_live = counts.matching_live.saturating_sub(n);
                if n > 0 {
                    self.wake.lane_notify(WorkKind::Outbox).notify_one();
                }
            }
        }
        if (counts.due_work || (accepted && (needs_refill || force_sync)))
            && self.can_mutate_lane(lane)
            && buf.advance_lane(lane, img, desired).await?
            && counts.needs_follow_up(desired)
        {
            self.wake.lane_notify(WorkKind::PreparedBuffer).notify_one();
        }
        if !accepted || !needs_refill || !self.can_mutate_lane(lane) {
            return Ok(());
        }
        let deficit = (desired - counts.matching_live).min(self.max_refills_per_pass);
        // Defer refill on cache miss when the lane pins active_default_pool_id.
        let pool = if pid.is_some() {
            cached
        } else {
            self.adapter.select_cached(img, Some(lane))
        };
        let Some(pool) = pool else {
            summary.skipped_no_pool += deficit;
            return Ok(());
        };
        for _ in 0..deficit {
            if !self.can_mutate_lane(lane) || !buf.accepts_release(lane, img) {
                break;
            }
            match self
                .refill_one_slot(lane, img, &pool.pool_id, &pool.template_name, now_ms)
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
        img: &str,
        pool_id: &str,
        template_name: &str,
        now_ms: i64,
    ) -> Result<RefillOutcome, String> {
        if !self.can_mutate_lane(lane) {
            return Ok(RefillOutcome::Stopped);
        }
        let sid = SandboxId::generate();
        let home_req = self.buffer.reserve_home_request(lane, img, &sid).await?;
        home_req.validate().map_err(|e| e.to_string())?;
        if !self.can_mutate_lane(lane) {
            return Ok(RefillOutcome::Stopped);
        }
        let guard = PreparedRefillGuardInput {
            sandbox_id: sid.clone(),
            op_id: format!("prepared-refill:{}", sid.as_str()),
            op_fence: 1,
            generation: 1,
            pool_id: pool_id.to_owned(),
            now_ms,
        };
        let r = self
            .store
            .tx_select_pool_for_prepared_refill(&guard)
            .await
            .map_err(|e| e.to_string())?;
        if !self.can_mutate_lane(lane) {
            self.activate_cleanup(&r, &sid, None, now_ms).await?;
            return Ok(RefillOutcome::Aborted);
        }
        let fence = V2ClaimFence {
            op_id: r.op_id.clone(),
            op_fence: r.op_fence,
            claim_key: r.claim_key.clone(),
            claim_name: r.claim_name.clone(),
        };
        let claim_req = V2ClaimRequest {
            sandbox_id: sid.as_str().to_owned(),
            pool_id: r.pool_id.clone(),
            template_name: template_name.to_owned(),
            authority: ClaimAuthority {
                pool_id: r.pool_id.clone(),
                sandbox_id: sid.as_str().to_owned(),
                fence,
            },
            home_volume_request: home_req,
            runtime_generation: 1,
        };
        let authority = match self.adapter.claim_and_adopt_once(&claim_req).await {
            Ok(authority) => authority,
            Err(error) => {
                tracing::warn!(
                    sandbox_id = sid.as_str(),
                    pool_id = %r.pool_id,
                    op_fence = r.op_fence,
                    %error,
                    "prepared buffer v2 claim/adopt aborted; activating PoolClaimCleanup"
                );
                self.activate_cleanup(&r, &sid, None, now_ms).await?;
                return Ok(RefillOutcome::Aborted);
            }
        };
        let slot = PreparedSlotAdoption {
            lane,
            sandbox_id: &sid,
            image: img,
            authority: &authority,
            claim: &r,
            now_ms,
        };
        match self
            .buffer
            .commit_claimed_slot(self.store.as_ref(), slot)
            .await
        {
            Ok(decremented_pool_id) => {
                if let Some(pid) = decremented_pool_id {
                    self.wake.warm_pool_committed(&pid);
                }
                self.wake.lane_notify(WorkKind::PreparedBuffer).notify_one();
                Ok(RefillOutcome::Refilled)
            }
            Err(error) => {
                self.activate_cleanup(&r, &sid, Some(&authority.sandbox_name), now_ms)
                    .await?;
                Err(error.to_string())
            }
        }
    }

    async fn activate_cleanup(
        &self,
        receipt: &ClaimGuardReceipt,
        sid: &SandboxId,
        member: Option<&str>,
        now_ms: i64,
    ) -> Result<(), String> {
        let out = self
            .store
            .tx_activate_pool_claim_cleanup_on_abort(&receipt.debt_key, member, now_ms)
            .await
            .map_err(|e| e.to_string())?;
        match out {
            GuardOutcome::Applied(OutboxStatus::Pending)
            | GuardOutcome::Existing(OutboxStatus::Pending) => {
                self.wake.outbox_committed(sid.as_str());
                Ok(())
            }
            _ => Err("prepared claim cleanup is not pending".into()),
        }
    }
}

fn owned_lane_mask(buckets: &[u16]) -> u8 {
    u8::from(buckets.contains(&WarmPoolLane::Agent.shard_id()))
        | (u8::from(buckets.contains(&WarmPoolLane::Machine.shard_id())) << 1)
}

fn merge_cause(prev: Option<PreparedPassCause>, next: PreparedPassCause) -> PreparedPassCause {
    use PreparedPassCause as C;
    let rank = |c| match c {
        C::Consumption => 5_u8,
        C::Cutover => 4,
        C::Startup => 3,
        C::Relay => 2,
        C::Reflector => 1,
        C::SafetyTick => 0,
    };
    prev.filter(|&p| rank(p) >= rank(next)).unwrap_or(next)
}

fn now_ms() -> i64 {
    mongodb::bson::DateTime::now().timestamp_millis()
}

#[cfg(test)]
#[path = "worker_v2_tests.rs"]
pub(crate) mod tests;
