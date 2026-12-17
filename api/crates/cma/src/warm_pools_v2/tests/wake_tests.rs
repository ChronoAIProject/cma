//! Change signals wake pool work without waiting for a safety timer.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use layer2_core::warm_pool::{WarmPoolLane, WarmPoolMode, WarmPoolStatus};
use layer3_adapter::agent_sandbox::{NativePoolBinding, PoolReconcileTrace};
use layer3_adapter::{
    PinnedReleasedRuntime, ReleasedRuntime, ReleasedRuntimeSource, SandboxCapacity,
    StaleReleasedRuntime,
};
use tokio::sync::{watch, Notify};
use tokio::time::{sleep, timeout, Instant};

use super::super::cold::ColdPools;
use super::super::ports::{
    PoolControl, PoolControlError, PoolObservation, PoolReconcile, PoolRemoval, PoolStore,
    WarmPoolV2Error,
};
use super::super::reconciler::PoolTargetReconciler;
use super::super::release_controller::{LaneReleaseController, LANE_SAFETY_TICK};
use super::super::release_source::{
    LaneDefaults, ReleaseDesiredSource, ReleasedRuntimeDesiredSource,
};
use super::super::scheduler::{ReconcileScheduler, SAFETY_SWEEP};
use super::super::ArmedWake;
use super::fakes::{
    configuration, image, spec, target, FakeControl, FakePlanner, Harness, StaticShards, MEMBER,
};
use super::NOW;

#[tokio::test(start_paused = true)]
async fn a_change_during_a_pass_reaches_the_wait_armed_before_it() {
    let notify = Notify::new();
    let armed = ArmedWake::arm(Some(&notify));
    // Lands while the pass runs.
    notify.notify_waiters();
    assert!(timeout(Duration::from_millis(50), armed.wait())
        .await
        .is_ok());

    // A waiter created only after the signal, as the loops used to, never sees it.
    notify.notify_waiters();
    assert!(timeout(Duration::from_millis(50), notify.notified())
        .await
        .is_err());
    assert!(
        timeout(Duration::from_millis(50), ArmedWake::arm(None).wait())
            .await
            .is_err()
    );
}

/// A provider whose watch cache changes right after the first pass reads it.
struct ChangesDuringPass {
    inner: Arc<FakeControl>,
    signalled: AtomicBool,
    /// A pool the change makes ready.
    appears: Option<String>,
}

impl ChangesDuringPass {
    fn new(inner: Arc<FakeControl>, appears: Option<String>) -> Self {
        Self {
            inner,
            signalled: AtomicBool::new(false),
            appears,
        }
    }
}

#[async_trait]
impl PoolControl for ChangesDuringPass {
    fn observe_with_binding(
        &self,
        pool_id: &str,
        binding: Option<&NativePoolBinding>,
    ) -> Option<PoolObservation> {
        let observed = self.inner.observe_with_binding(pool_id, binding);
        if !self.signalled.swap(true, Ordering::SeqCst) {
            if let Some(pool_id) = &self.appears {
                self.inner.provide(pool_id, 1, 1);
            }
            self.inner
                .changed()
                .expect("the fake provider has a watch cache")
                .notify_waiters();
        }
        observed
    }

    async fn confirm_bound_zero(
        &self,
        binding: &NativePoolBinding,
    ) -> Result<bool, WarmPoolV2Error> {
        self.inner.confirm_bound_zero(binding).await
    }

    fn changed(&self) -> Option<Arc<Notify>> {
        self.inner.changed()
    }

    async fn wait_initial_sync(&self, budget: Duration) -> bool {
        self.inner.wait_initial_sync(budget).await
    }

    async fn reconcile(
        &self,
        request: &PoolReconcile,
        trace: &mut PoolReconcileTrace,
    ) -> Result<NativePoolBinding, PoolControlError> {
        self.inner.reconcile(request, trace).await
    }

    async fn retire(
        &self,
        pool_id: &str,
        expected_pool_uid: Option<&str>,
        expected_template_uid: Option<&str>,
    ) -> Result<PoolRemoval, PoolControlError> {
        self.inner
            .retire(pool_id, expected_pool_uid, expected_template_uid)
            .await
    }
}

#[tokio::test(start_paused = true)]
async fn a_provider_change_during_a_reconcile_pass_starts_the_next_pass_at_once() {
    let harness = Harness::new();
    harness.store.seed_lane_releases(NOW).await.unwrap();
    let record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Active,
        1,
        1,
    );
    harness.control.provide(&record.target.pool_id, 1, 1);
    harness.store.insert(record);
    let control = Arc::new(ChangesDuringPass::new(harness.control.clone(), None));
    let reconciler =
        PoolTargetReconciler::new(harness.store.clone(), control.clone(), harness.wake.clone());
    let scheduler = Arc::new(ReconcileScheduler::new(
        harness.store.clone(),
        Arc::new(reconciler),
        harness.shards.clone(),
    ));
    let reads = harness.store.state().reads;
    let (stop, stopped) = watch::channel(false);
    let task = tokio::spawn(scheduler.run(Arc::new(Notify::new()), control.changed(), stopped));

    // One second is far inside the safety sweep, so only the change can start a second pass.
    sleep(Duration::from_secs(1)).await;
    assert_eq!(SAFETY_SWEEP, Duration::from_secs(60));
    // Two passes of two indexed reads each: the first one, and the one its change started.
    assert_eq!(harness.store.state().reads, reads + 4);
    stop.send(true).unwrap();
    task.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_cold_pool_observed_while_its_creation_reads_it_is_served_before_its_deadline() {
    let harness = Harness::new();
    let record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::OnDemandCold,
        WarmPoolStatus::Active,
        7,
        0,
    );
    let pool_id = record.target.pool_id.clone();
    harness.store.insert(record);
    let control = Arc::new(ChangesDuringPass::new(
        harness.control.clone(),
        Some(pool_id.clone()),
    ));
    let cold = ColdPools::new(
        harness.store.clone(),
        control,
        Arc::new(FakePlanner),
        harness.wake.clone(),
    );
    let started = Instant::now();
    assert!(cold
        .await_active(&pool_id, started + Duration::from_secs(10))
        .await
        .unwrap());
    // Woken by the watch delta that landed after its first read, not by its deadline.
    assert!(started.elapsed() < Duration::from_secs(1));
}

/// A durable released pointer whose refresh publishes `next` right after a pass reads it.
#[derive(Debug)]
struct MovingPointer {
    current: Mutex<ReleasedRuntime>,
    next: Mutex<Option<ReleasedRuntime>>,
    changed: Arc<Notify>,
}

impl ReleasedRuntimeSource for MovingPointer {
    fn snapshot(&self) -> ReleasedRuntime {
        let read = self.current.lock().unwrap().clone();
        let next = self.next.lock().unwrap().take();
        if let Some(next) = next {
            *self.current.lock().unwrap() = next;
            self.changed.notify_waiters();
        }
        read
    }

    fn require_current(&self, released: &ReleasedRuntime) -> Result<(), StaleReleasedRuntime> {
        if *released == *self.current.lock().unwrap() {
            Ok(())
        } else {
            Err(StaleReleasedRuntime)
        }
    }
}

fn released(version: u32) -> ReleasedRuntime {
    PinnedReleasedRuntime::new(image(WarmPoolLane::Agent, version), None).snapshot()
}

#[tokio::test(start_paused = true)]
async fn a_released_pointer_move_during_a_lane_pass_stages_without_the_safety_tick() {
    let harness = Harness::new();
    let lane = WarmPoolLane::Agent;
    harness.store.seed_lane_releases(NOW).await.unwrap();
    let serving = target(
        lane,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Active,
        1,
        2,
    );
    let serving_id = serving.target.pool_id.clone();
    harness.control.provide(&serving_id, 2, 2);
    harness.store.insert(serving);
    let mut release = harness.store.lane(lane);
    release.release_seq = 1;
    release.active_image = Some(image(lane, 1));
    release.active_default_pool_id = Some(serving_id);
    harness.store.set_lane(release);

    let changed = Arc::new(Notify::new());
    let pointer = Arc::new(MovingPointer {
        current: Mutex::new(released(1)),
        next: Mutex::new(None),
        changed: changed.clone(),
    });
    let source = Arc::new(ReleasedRuntimeDesiredSource::new(
        pointer.clone(),
        Arc::new(FakePlanner),
        LaneDefaults {
            capacity: SandboxCapacity {
                cpu_millis: 1000,
                memory_mib: 1024,
            },
            home: spec("unused", 1000, 1024).home,
            replicas: 2,
        },
        None,
        changed.clone(),
        None,
    ));
    assert!(Arc::ptr_eq(&source.changed(), &changed));
    let controller = Arc::new(LaneReleaseController::new(
        harness.store.clone(),
        harness.control.clone(),
        source,
        harness.wake.clone(),
    ));
    let lane_wake = Arc::new(Notify::new());
    let (stop, stopped) = watch::channel(false);
    let shards = Arc::new(StaticShards::of(MEMBER, vec![lane.shard_id()]));
    let task = tokio::spawn(controller.run(shards, lane_wake.clone(), stopped));

    sleep(Duration::from_secs(1)).await;
    assert!(harness.store.lane(lane).candidate.is_none());

    // A commit wakes the next pass, and the pointer moves right after that pass reads it.
    *pointer.next.lock().unwrap() = Some(released(2));
    lane_wake.notify_one();
    sleep(Duration::from_secs(1)).await;
    let staged = harness
        .store
        .lane(lane)
        .candidate
        .expect("the moved pointer is staged before the lane safety tick");
    assert_eq!(
        staged.pool_id,
        configuration(spec(&image(lane, 2), 1000, 1024)).config_sha256
    );
    // Both waits together stay far inside the tick, so only the armed signal staged it.
    assert_eq!(LANE_SAFETY_TICK, Duration::from_secs(30));
    stop.send(true).unwrap();
    task.await.unwrap();
}
