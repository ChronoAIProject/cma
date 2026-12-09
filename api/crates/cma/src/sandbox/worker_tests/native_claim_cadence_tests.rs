use super::*;
use crate::sandbox::worker_tests::execution_tests::k1_cold::ColdFixture;
use std::sync::atomic::AtomicUsize;
use tokio::time::Instant;

#[derive(Default)]
pub(super) struct ObservationTrace {
    starts: Mutex<Vec<Instant>>,
    delay: Mutex<Duration>,
    started: Notify,
    pending_at_last_start: AtomicBool,
    active: AtomicUsize,
    peak: AtomicUsize,
}

pub(super) struct ObservationRead<'a>(&'a ObservationTrace);

impl ObservationTrace {
    pub(super) fn set_delay(&self, delay: Duration) {
        *self.delay.lock().unwrap() = delay;
    }
    pub(super) fn start(&self, pending: bool) -> ObservationRead<'_> {
        self.starts.lock().unwrap().push(Instant::now());
        let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(active, Ordering::SeqCst);
        self.pending_at_last_start.store(pending, Ordering::SeqCst);
        self.started.notify_one();
        ObservationRead(self)
    }
    pub(super) fn started_reads(&self) -> usize {
        self.starts.lock().unwrap().len()
    }

    pub(super) fn active_reads(&self) -> usize {
        self.active.load(Ordering::SeqCst)
    }

    pub(super) async fn wait_until_started(&self, count: usize) {
        while self.started_reads() < count {
            self.started.notified().await;
        }
    }

    pub(super) async fn respond(&self) {
        let delay = *self.delay.lock().unwrap();
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
    }
}

impl Drop for ObservationRead<'_> {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::SeqCst);
    }
}

fn calls(pools: &Pools, operation: &str) -> usize {
    pools
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|call| **call == operation)
        .count()
}

fn assert_serial(trace: &ObservationTrace) {
    assert_eq!(trace.active.load(Ordering::SeqCst), 0);
    assert_eq!(trace.peak.load(Ordering::SeqCst), 1);
    let starts = trace.starts.lock().unwrap();
    assert!(starts
        .windows(2)
        .all(|pair| pair[1] - pair[0] >= Duration::from_millis(250)));
}

// Start the Tokio test clock on a timer tick and hold it during real Mongo I/O.
// The tests explicitly advance it when the provider's read or wait is due.
pub(super) fn hold_observation_clock() -> std::sync::mpsc::Sender<()> {
    let (stop, wait) = std::sync::mpsc::channel();
    tokio::task::spawn_blocking(move || {
        let _ = wait.recv();
    });
    stop
}

pub(super) async fn with_observation_clock<F: std::future::Future>(body: F) -> F::Output {
    let (stop, wait) = std::sync::mpsc::channel::<()>();
    let (expired, deadline) = tokio::sync::oneshot::channel();
    let blocked = tokio::task::spawn_blocking(move || {
        if wait.recv_timeout(Duration::from_secs(15)).is_err() {
            let _ = expired.send(());
        }
    });
    let result = tokio::select! {
        output = body => output,
        _ = deadline => panic!("the numbered Create did not reach the expected observation"),
    };
    drop(stop);
    blocked.await.unwrap();
    result
}

struct CadenceFixture {
    cold: ColdFixture,
    pools: Arc<Pools>,
    worker: Arc<SandboxWorker>,
}

impl CadenceFixture {
    async fn open(pending: bool, latency: Duration) -> Self {
        let cold = ColdFixture::open(vec![], None).await;
        // Measure the Claim cadence while reusing the accepted managed key.
        cold.accept_managed_key().await;
        let pools = pools_with_store(Arc::new(cold.mongo.store.clone()), &[]);
        pools.pending_claim.store(pending, Ordering::SeqCst);
        pools.observation.set_delay(latency);
        let worker = assignment::mongo_native_worker(
            &cold,
            pools.clone(),
            &cold.context.lease.owner_member,
            false,
        );
        Self {
            cold,
            pools,
            worker,
        }
    }

    async fn execute(&self) {
        self.cold
            .execute_b2(&self.worker, &self.cold.mongo.store, &self.cold.context)
            .await
            .unwrap();
    }

    async fn assert_bound(&self) {
        let stored = self.cold.read().await;
        assert_eq!(stored.status, SandboxStatus::Provisioning);
        assert!(
            stored.runtime.is_some(),
            "assignment binds the original runtime"
        );
        assert_eq!(stored.work.attempts, 0);
        let lease = stored.operation_lease().unwrap();
        assert_eq!(lease, &self.cold.context.lease);
        let home = stored.lifecycle.home.unwrap();
        let claim = home.native_pool.as_ref().unwrap().claim.as_ref().unwrap();
        assert_eq!(claim.uid, "claim-uid");
        assert_eq!(claim.sandbox_name.as_deref(), Some("warm-member"));
        assert_eq!(
            home.receipt.unwrap().native_authority.unwrap().claim,
            *claim
        );
        for operation in ["select", "claim", "adopt"] {
            assert_eq!(calls(&self.pools, operation), 1);
        }
        assert_eq!(calls(&self.pools, "cleanup"), 0);
        assert_serial(&self.pools.observation);
    }
}

pub(super) async fn drive_observations(
    pools: &Pools,
    ready_ms: Option<u64>,
    latency: u64,
    cutoff: u64,
    initial_create: bool,
) {
    let mut ms = 0;
    let mut interval = 250;
    let mut ready_ms = ready_ms;
    let mut reads = 0;
    while ms < cutoff {
        reads += 1;
        pools.observation.wait_until_started(reads).await;
        let reply = ms + latency;
        advance_observation_clock(pools, &mut ms, reply.min(cutoff), &mut ready_ms).await;
        if reply >= cutoff {
            break;
        }
        pools.observed.notified().await;
        let start = reply - latency;
        if ready_ms.is_none()
            && !pools
                .observation
                .pending_at_last_start
                .load(Ordering::SeqCst)
        {
            return;
        }
        let next = if initial_create {
            reply + 250
        } else {
            (start + interval).max(reply)
        }
        .min(cutoff);
        advance_observation_clock(pools, &mut ms, next, &mut ready_ms).await;
        interval = (interval * 2).min(2_000);
    }
}
async fn advance_observation_clock(
    pools: &Pools,
    ms: &mut u64,
    target_ms: u64,
    ready_ms: &mut Option<u64>,
) {
    if let Some(ready) = ready_ms.take_if(|ready| *ready <= target_ms) {
        tokio::time::advance(Duration::from_millis(ready - *ms)).await;
        *ms = ready;
        pools.pending_claim.store(false, Ordering::SeqCst);
    }
    if target_ms > *ms {
        tokio::time::advance(Duration::from_millis(target_ms - *ms)).await;
        *ms = target_ms;
    }
}

#[tokio::test(start_paused = true)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn claim_cadence_delayed_assignment_measurement() {
    let _clock = hold_observation_clock();
    let mut elapsed_ms = Vec::new();
    let mut counts = Vec::new();
    // Sample before and after the second backoff interval.
    for ready_ms in (501..=841).step_by(10) {
        let fixture = CadenceFixture::open(true, Duration::from_millis(100)).await;
        let elapsed = with_observation_clock(async {
            let started = Instant::now();
            tokio::join!(
                fixture.execute(),
                drive_observations(&fixture.pools, Some(ready_ms), 100, 5_000, false)
            );
            started.elapsed()
        })
        .await;
        fixture.assert_bound().await;
        elapsed_ms.push(elapsed.as_millis());
        counts.push(fixture.pools.observation.starts.lock().unwrap().len());
        fixture.cold.mongo.drop_database().await;
    }
    println!(
        "CLAIM_CADENCE_MEASUREMENT {}",
        serde_json::json!({
            "response_ms":100,"ready_ms":(501..=841).step_by(10).collect::<Vec<_>>(),
            "elapsed_ms":elapsed_ms,"read_counts":counts,"samples":elapsed_ms.len(),
        })
    );
}

#[tokio::test(start_paused = true)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn claim_cadence_slow_reads_do_not_overlap_or_catch_up() {
    let _clock = hold_observation_clock();
    let fixture = CadenceFixture::open(true, Duration::from_millis(400)).await;
    with_observation_clock(async {
        let started = Instant::now();
        tokio::join!(
            fixture.execute(),
            drive_observations(&fixture.pools, Some(450), 400, 5_000, false)
        );
        assert_eq!(started.elapsed(), Duration::from_millis(1300));
        let starts = fixture.pools.observation.starts.lock().unwrap();
        assert_eq!(
            starts.iter().map(|at| *at - started).collect::<Vec<_>>(),
            [
                Duration::ZERO,
                Duration::from_millis(400),
                Duration::from_millis(900)
            ]
        );
    })
    .await;
    fixture.assert_bound().await;
    fixture.cold.mongo.drop_database().await;
}

#[tokio::test(start_paused = true)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn claim_cadence_pending_deadline_retains_identity_and_bounds_reads() {
    let _clock = hold_observation_clock();
    for delay_ms in [0, 100, 400] {
        let fixture = CadenceFixture::open(true, Duration::from_millis(delay_ms)).await;
        let (started, start_ms) = with_observation_clock(async {
            let started = Instant::now();
            let (start_ms, ()) = tokio::join!(
                assignment::schedule_pending_create(
                    &fixture.cold,
                    &fixture.worker,
                    &fixture.cold.context
                ),
                drive_observations(&fixture.pools, None, delay_ms, 5_000, false),
            );
            assert_eq!(started.elapsed(), Duration::from_secs(5));
            (started, start_ms)
        })
        .await;
        let stored = fixture.cold.read().await;
        let original = stored.lifecycle.home.unwrap();
        let claim = original
            .native_pool
            .as_ref()
            .unwrap()
            .claim
            .as_ref()
            .unwrap();
        assert_eq!(claim.uid, "claim-uid");
        assert!(original.receipt.is_none());
        let ctx = &fixture.cold.context;
        let row = fixture
            .cold
            .mongo
            .rows
            .find_one(mongodb::bson::doc! {"_id": ctx.resource_id()})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.get_i64("op_retry_at_ms").unwrap(), start_ms + 30_000);
        assert_eq!(row.get_i64("op_attempt").unwrap(), 1);
        let pools = &fixture.pools;
        assert_serial(&pools.observation);
        let starts = pools.observation.starts.lock().unwrap().clone();
        assert!(starts.len() <= 20);
        assert!(starts
            .iter()
            .all(|at| *at < started + Duration::from_secs(5)));
        with_observation_clock(tokio::time::advance(Duration::from_secs(10))).await;
        assert_eq!(*pools.observation.starts.lock().unwrap(), starts);
        assert_eq!(calls(pools, "claim"), 1);
        assert_eq!(calls(pools, "adopt"), 0);
        assert_eq!(fixture.cold.read().await.lifecycle.home, Some(original));
        fixture.cold.mongo.drop_database().await;
    }
}

#[tokio::test(start_paused = true)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn claim_cadence_counts_response_time_without_delaying_first_observation() {
    let _clock = hold_observation_clock();
    for pending in [false, true] {
        let fixture = CadenceFixture::open(pending, Duration::from_millis(100)).await;
        with_observation_clock(async {
            let started = Instant::now();
            tokio::join!(
                fixture.execute(),
                drive_observations(&fixture.pools, pending.then_some(451), 100, 5_000, false),
            );
            assert_eq!(
                started.elapsed(),
                Duration::from_millis(if pending { 850 } else { 100 })
            );
            let starts = fixture.pools.observation.starts.lock().unwrap();
            assert_eq!(starts[0], started);
            assert_eq!(starts.len(), if pending { 3 } else { 1 });
        })
        .await;
        fixture.assert_bound().await;
        fixture.cold.mongo.drop_database().await;
    }
}

#[tokio::test(start_paused = true)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn claim_cadence_cancels_an_inflight_read_without_detached_observation() {
    let _clock = hold_observation_clock();
    let fixture = CadenceFixture::open(true, Duration::from_millis(400)).await;
    let pools = &fixture.pools;
    let original = with_observation_clock(async {
        let mut create = Box::pin(fixture.execute());
        tokio::select! {
            _ = &mut create => panic!("Create finished before the held observation"),
            _ = pools.observation.wait_until_started(1) => {}
        }
        assert_eq!(pools.observation.active_reads(), 1);
        let original = fixture.cold.read().await.lifecycle.home.unwrap();
        assert!(original.native_pool.as_ref().unwrap().claim.is_some());
        drop(create);
        original
    })
    .await;
    assert_serial(&pools.observation);
    tokio::time::advance(Duration::from_secs(10)).await;
    assert_eq!(pools.observation.started_reads(), 1);
    assert_eq!(fixture.cold.read().await.lifecycle.home, Some(original));
    assert_eq!(calls(pools, "claim"), 1);
    assert_eq!(calls(pools, "adopt"), 0);
    fixture.cold.mongo.drop_database().await;
}
