//! Shard-filtered scheduling for the pool target reconciler.
//!
//! Each member reconciles only targets whose `pool_shard_id` bucket it owns.
//! Passes run on post-commit wakeups, provider cache changes, and a bounded
//! safety sweep; in-flight attempts are bounded in a `JoinSet` keyed by
//! `(pool_id, revision, status)` so slow targets never head-of-line block others.
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use cma_pools::target_step::{target_retry_at_ms, target_revisit_wait_ms};
#[cfg(test)]
use futures_util::{stream, StreamExt};
use layer2_core::warm_pool::{LaneRelease, PoolOpLease, WarmPoolLane, WarmPoolStatus};
use tokio::sync::{watch, Notify, Semaphore};
use tokio::task::{Id, JoinError, JoinSet};
use tokio::time::Instant;

use super::ports::{
    now_ms, OwnedShards, PoolStore, PoolTargetRecord, ShardOwnership, WarmPoolV2Error,
};
use super::reconciler::{PoolStep, PoolTargetReconciler};
use super::{metrics, ArmedWake};
use crate::agent_manager::shard_router::DispatchRouting;

/// Concurrent target reconciles one member keeps in flight at once.
pub(crate) const MAX_CONCURRENT_RECONCILES: usize = 8;
/// Concurrent in-flight attempts allowed for one pool across distinct
/// `(revision, status)` states so a superseding transition advances while a
/// stale attempt is held without letting one pool starve the shared semaphore.
const MAX_IN_FLIGHT_PER_TARGET: usize = 2;
/// Fallback sweep when no wakeup arrives.
pub(crate) const SAFETY_SWEEP: Duration = Duration::from_secs(60);
/// Bounded grace window to let in-flight reconciles settle their permits on stop.
const SHUTDOWN_DRAIN_BUDGET: Duration = PoolOpLease::LEASE_DURATION;

/// Outcome of one scheduling pass.
#[cfg(test)]
#[derive(Debug, Default)]
pub(crate) struct PassReport {
    pub(crate) steps: Vec<(String, Result<PoolStep, WarmPoolV2Error>)>,
    /// The earliest time an owned target asked to be revisited.
    pub(crate) next_due_ms: Option<i64>,
}

pub(crate) struct ReconcileScheduler {
    store: Arc<dyn PoolStore>,
    reconciler: Arc<PoolTargetReconciler>,
    shards: Arc<dyn ShardOwnership>,
}

impl ReconcileScheduler {
    pub(crate) fn new(
        store: Arc<dyn PoolStore>,
        reconciler: Arc<PoolTargetReconciler>,
        shards: Arc<dyn ShardOwnership>,
    ) -> Self {
        Self {
            store,
            reconciler,
            shards,
        }
    }

    async fn load_pass_inputs(
        &self,
    ) -> Result<Option<(OwnedShards, Vec<PoolTargetRecord>, Arc<[LaneRelease]>)>, WarmPoolV2Error>
    {
        let Some(owned) = self
            .shards
            .owned()
            .filter(|owned| !owned.buckets.is_empty())
        else {
            return Ok(None);
        };
        let targets = self.store.pool_targets(&owned.buckets).await?;
        let owned_targets: Vec<PoolTargetRecord> = targets
            .into_iter()
            .filter(|record| owned.owns(record.target.shard_id))
            .collect();
        if owned_targets.is_empty() {
            return Ok(Some((owned, owned_targets, Arc::from([]))));
        }
        let lane_buckets: Vec<u16> = WarmPoolLane::ALL
            .into_iter()
            .map(WarmPoolLane::shard_id)
            .collect();
        let lanes: Arc<[LaneRelease]> = self.store.lane_releases(&lane_buckets).await?.into();
        Ok(Some((owned, owned_targets, lanes)))
    }

    /// Reconcile every owned non-retired target once.
    #[cfg(test)]
    pub(crate) async fn pass(&self, now_ms: i64) -> Result<PassReport, WarmPoolV2Error> {
        let Some((owned, owned_targets, lanes)) = self.load_pass_inputs().await? else {
            return Ok(PassReport::default());
        };
        let outcomes: Vec<(String, Option<i64>, Result<PoolStep, WarmPoolV2Error>)> =
            stream::iter(owned_targets)
                .map(|record| {
                    let lanes = &lanes;
                    let owned: &OwnedShards = &owned;
                    async move {
                        let busy_until = record.target.op_lease.as_ref().map(|l| l.lease_until_ms);
                        let step = self
                            .reconciler
                            .reconcile(&record, lanes, &owned.member_id, now_ms)
                            .await;
                        let retry_at = target_retry_at_ms(&step, busy_until);
                        (record.target.pool_id, retry_at, step)
                    }
                })
                .buffer_unordered(MAX_CONCURRENT_RECONCILES)
                .collect()
                .await;
        if outcomes
            .iter()
            .any(|(_, _, step)| matches!(step, Ok(PoolStep::Steady)))
        {
            metrics::controller_step("pool_target", PoolStep::Steady.label());
        }
        let next_due_ms = outcomes
            .iter()
            .filter_map(|(_, retry_at, _)| *retry_at)
            .min();
        let steps = outcomes
            .into_iter()
            .map(|(pool_id, _, step)| (pool_id, step))
            .collect();
        Ok(PassReport { steps, next_due_ms })
    }

    /// Run non-blocking scheduling passes until `stop` turns true.
    pub(crate) async fn run(
        self: Arc<Self>,
        pool_wake: Arc<Notify>,
        provider_changed: Option<Arc<Notify>>,
        mut stop: watch::Receiver<bool>,
    ) {
        let mut in_flight = InFlight::new(MAX_CONCURRENT_RECONCILES);
        let mut reason = WakeReason::Initial;
        let mut next_pass_id: u64 = 0;
        while !*stop.borrow() {
            // Armed before reading durable state so a watch delta or post-commit
            // pool wake that lands while loading or dispatching still wakes below.
            let provider = ArmedWake::arm(provider_changed.as_deref());
            let pool = ArmedWake::arm(Some(&*pool_wake));
            // Reap finished tasks strictly before reading durable state so a
            // snapshot read while a task was still running can never be
            // dispatched as fresh work after that task settles.
            let reaped_due = in_flight.reap_ready();
            let started_ms = now_ms();
            let mut pass_ctx: Option<PassContext> = None;
            let mut next_due_ms = match self.load_pass_inputs().await {
                Ok(Some((owned, targets, lanes))) => {
                    next_pass_id += 1;
                    let mut ctx = PassContext {
                        reconciler: self.reconciler.clone(),
                        lanes,
                        member_id: owned.member_id.into(),
                        now_ms: started_ms,
                        pass_id: next_pass_id,
                        recheck_active: matches!(
                            reason,
                            WakeReason::ProviderChanged | WakeReason::PoolWake
                        ),
                    };
                    in_flight.clear_queued();
                    for record in targets {
                        in_flight.dispatch(&ctx, ctx.pass_id, record);
                    }
                    ctx.recheck_active = false;
                    pass_ctx = Some(ctx);
                    None
                }
                Ok(None) => None,
                Err(error) => {
                    tracing::warn!(%error, "warm pool reconcile pass failed");
                    reaped_due
                }
            };
            if *stop.borrow() {
                break;
            }
            let mut deadline = next_deadline(now_ms(), next_due_ms, Instant::now());
            let provider_wait = provider.wait();
            let pool_notified = pool.wait();
            let sleep = tokio::time::sleep_until(deadline);
            tokio::pin!(provider_wait, pool_notified, sleep);

            reason = loop {
                tokio::select! {
                    changed = stop.changed() => {
                        if changed.is_err() || *stop.borrow() {
                            break WakeReason::Stop;
                        }
                    }
                    Some(joined) = in_flight.join_next(), if !in_flight.is_empty() => {
                        let reaped = in_flight.finish(joined);
                        if let Some(due_ms) = reaped.retry_at_ms {
                            next_due_ms = Some(next_due_ms.map_or(due_ms, |prev| prev.min(due_ms)));
                            let updated =
                                deadline.min(next_deadline(now_ms(), next_due_ms, Instant::now()));
                            if updated < deadline {
                                deadline = updated;
                                sleep.as_mut().reset(deadline);
                            }
                        }
                        if reaped.trigger_pass {
                            break WakeReason::TaskCompleted;
                        }
                        if let Some(ctx) = &pass_ctx {
                            in_flight.drain_queued(ctx);
                        }
                    }
                    () = &mut pool_notified => break WakeReason::PoolWake,
                    () = &mut provider_wait => break WakeReason::ProviderChanged,
                    () = &mut sleep => break WakeReason::Deadline,
                }
            };
            if reason == WakeReason::Stop {
                break;
            }
        }
        in_flight.shutdown().await;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WakeReason {
    Initial,
    PoolWake,
    ProviderChanged,
    Deadline,
    TaskCompleted,
    Stop,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct TargetKey {
    pool_id: String,
    revision: u64,
    status: WarmPoolStatus,
}

impl TargetKey {
    fn of(record: &PoolTargetRecord) -> Self {
        Self {
            pool_id: record.target.pool_id.clone(),
            revision: record.revision,
            status: record.target.status,
        }
    }
}

struct PassContext {
    reconciler: Arc<PoolTargetReconciler>,
    lanes: Arc<[LaneRelease]>,
    member_id: Arc<str>,
    now_ms: i64,
    pass_id: u64,
    recheck_active: bool,
}

struct TaskOutcome {
    retry_at_ms: Option<i64>,
    step: Result<PoolStep, WarmPoolV2Error>,
}

struct Reaped {
    retry_at_ms: Option<i64>,
    trigger_pass: bool,
}

struct InFlight {
    permits: Arc<Semaphore>,
    tasks: JoinSet<TaskOutcome>,
    by_id: HashMap<Id, (TargetKey, u64)>,
    /// Active `(pool_id, revision, status)` -> whether a provider watch delta
    /// arrived while this exact attempt was already running.
    active: HashMap<TargetKey, bool>,
    queued: VecDeque<(u64, PoolTargetRecord)>,
    recheck_pools: HashSet<String>,
    steady_passes: HashSet<u64>,
}

impl InFlight {
    fn new(max_concurrent: usize) -> Self {
        Self {
            permits: Arc::new(Semaphore::new(max_concurrent)),
            tasks: JoinSet::new(),
            by_id: HashMap::new(),
            active: HashMap::new(),
            queued: VecDeque::new(),
            recheck_pools: HashSet::new(),
            steady_passes: HashSet::new(),
        }
    }

    fn is_empty(&self) -> bool {
        self.tasks.is_empty()
    }

    fn clear_queued(&mut self) {
        self.queued.clear();
    }

    fn drain_queued(&mut self, ctx: &PassContext) {
        while let Some((pass_id, record)) = self.queued.pop_front() {
            if self.permits.available_permits() == 0 {
                self.queued.push_front((pass_id, record));
                break;
            }
            self.dispatch(ctx, pass_id, record);
        }
    }

    fn count_for_pool(&self, pool_id: &str) -> usize {
        self.active
            .keys()
            .filter(|active| active.pool_id == pool_id)
            .count()
    }

    fn dispatch(&mut self, ctx: &PassContext, pass_id: u64, record: PoolTargetRecord) {
        let key = TargetKey::of(&record);
        if let Some(recheck) = self.active.get_mut(&key) {
            if ctx.recheck_active {
                *recheck = true;
            }
            return;
        }
        if self.count_for_pool(&key.pool_id) >= MAX_IN_FLIGHT_PER_TARGET {
            self.recheck_pools.insert(key.pool_id);
            return;
        }
        let Ok(permit) = self.permits.clone().try_acquire_owned() else {
            self.queued.push_back((pass_id, record));
            return;
        };
        self.active.insert(key.clone(), false);

        let reconciler = ctx.reconciler.clone();
        let lanes = ctx.lanes.clone();
        let member_id = ctx.member_id.clone();
        let now_ms = ctx.now_ms;
        let handle = self.tasks.spawn(async move {
            let _permit = permit;
            let busy_until = record.target.op_lease.as_ref().map(|l| l.lease_until_ms);
            let step = reconciler
                .reconcile(&record, &lanes, &member_id, now_ms)
                .await;
            let retry_at_ms = target_retry_at_ms(&step, busy_until);
            TaskOutcome { retry_at_ms, step }
        });
        self.by_id.insert(handle.id(), (key, pass_id));
    }

    async fn join_next(&mut self) -> Option<Result<(Id, TaskOutcome), JoinError>> {
        self.tasks.join_next_with_id().await
    }

    fn reap_ready(&mut self) -> Option<i64> {
        let mut earliest: Option<i64> = None;
        while let Some(joined) = self.tasks.try_join_next_with_id() {
            if let Some(due_ms) = self.finish(joined).retry_at_ms {
                earliest = Some(earliest.map_or(due_ms, |prev| prev.min(due_ms)));
            }
        }
        self.steady_passes.retain(|id| {
            self.by_id.values().any(|(_, active)| active == id)
                || self.queued.iter().any(|(queued, _)| queued == id)
        });
        earliest
    }

    fn finish(&mut self, joined: Result<(Id, TaskOutcome), JoinError>) -> Reaped {
        let (id, outcome) = match joined {
            Ok((id, outcome)) => (id, Ok(outcome)),
            Err(error) => (error.id(), Err(error)),
        };
        let Some((key, pass_id, recheck)) = self.release(id) else {
            if let Err(error) = outcome {
                tracing::warn!(%error, "warm pool target reconcile task terminated abnormally");
            }
            return Reaped {
                retry_at_ms: None,
                trigger_pass: false,
            };
        };
        let trigger_pass = recheck || self.recheck_pools.remove(&key.pool_id);
        let retry_at_ms = match outcome {
            Ok(outcome) => {
                if matches!(outcome.step, Ok(PoolStep::Steady))
                    && self.steady_passes.insert(pass_id)
                {
                    metrics::controller_step("pool_target", PoolStep::Steady.label());
                }
                log_step(&key.pool_id, &outcome.step);
                let may_involve_permit = matches!(
                    outcome.step,
                    Ok(PoolStep::Converged
                        | PoolStep::Superseded
                        | PoolStep::Busy
                        | PoolStep::Failed(_)
                        | PoolStep::WaitingForMutation)
                );
                if may_involve_permit && self.count_for_pool(&key.pool_id) > 0 {
                    self.recheck_pools.insert(key.pool_id);
                }
                outcome.retry_at_ms
            }
            Err(error) => {
                if !error.is_cancelled() {
                    tracing::warn!(
                        pool_id = %key.pool_id,
                        %error,
                        "warm pool target reconcile task terminated abnormally"
                    );
                }
                None
            }
        };
        Reaped {
            retry_at_ms,
            trigger_pass,
        }
    }

    fn release(&mut self, id: Id) -> Option<(TargetKey, u64, bool)> {
        let (key, pass_id) = self.by_id.remove(&id)?;
        let recheck = self.active.remove(&key).unwrap_or(false);
        Some((key, pass_id, recheck))
    }

    async fn shutdown(&mut self) {
        let _ = tokio::time::timeout(SHUTDOWN_DRAIN_BUDGET, async {
            while let Some(joined) = self.tasks.join_next_with_id().await {
                let _ = self.finish(joined);
            }
        })
        .await;
        self.tasks.abort_all();
        while let Some(joined) = self.tasks.join_next_with_id().await {
            let _ = self.finish(joined);
        }
    }
}

fn log_step(pool_id: &str, step: &Result<PoolStep, WarmPoolV2Error>) {
    match step {
        Ok(PoolStep::Steady | PoolStep::IdleUntil(_)) => {}
        Ok(step) => tracing::debug!(%pool_id, ?step, "warm pool target reconcile step"),
        Err(error) => tracing::warn!(%pool_id, %error, "warm pool target reconcile failed"),
    }
}

/// The sooner of the safety sweep and the earliest requested revisit.
// formal: blocked — Convert the bounded revisit wait into the original Tokio deadline. | tokio::time::Instant | target_revisit_wait_ms keeps the original zero floor and signed range; the safety sweep supplies the maximum wait. | warm_pools_v2::tests::scheduler_tests::the_earliest_cooldown_wakes_the_scheduler_before_its_safety_sweep
pub(crate) fn next_deadline(now_ms: i64, next_due_ms: Option<i64>, now: Instant) -> Instant {
    let sweep = now + SAFETY_SWEEP;
    let Some(due_ms) = next_due_ms else {
        return sweep;
    };
    let wait = target_revisit_wait_ms(now_ms, due_ms);
    sweep.min(now + Duration::from_millis(wait))
}

impl ShardOwnership for DispatchRouting {
    fn owned(&self) -> Option<OwnedShards> {
        let view = self.snapshot(Instant::now())?;
        let scope = view.work_scope()?;
        let mut buckets = scope.buckets.to_vec();
        buckets.sort_unstable();
        buckets.dedup();
        Some(OwnedShards {
            member_id: scope.member_instance_id.to_owned(),
            buckets,
        })
    }

    fn owner_of(&self, bucket: u16) -> Option<String> {
        self.snapshot(Instant::now())?
            .owner_of(bucket)
            .map(|member| member.instance_id.clone())
    }
}
