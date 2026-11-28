use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::sync::Notify;

use super::*;
use crate::sandbox::sweep_failure::{Phase, Reason, SweepStoreError};
use layer2_core::sandbox::store::SandboxStoreError;

#[path = "scheduler_wake_tests.rs"]
mod wake_tests;

#[derive(Default)]
struct SweepProbe {
    calls: AtomicUsize,
    called: Notify,
}

#[async_trait::async_trait]
impl SandboxSweep for SweepProbe {
    async fn run_due(&self, _now: SystemTime) -> Result<usize, SweepFailure> {
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        self.called.notify_one();
        if call == 0 {
            Err(SweepStoreError::new(
                Phase::Scan,
                Reason::Other,
                SandboxStoreError::Unavailable("simulated scheduler dependency failure".into()),
            )
            .failure)
        } else {
            Ok(1)
        }
    }
}

#[tokio::test(start_paused = true)]
async fn scheduler_keeps_offering_periodic_work_after_a_failed_sweep() {
    let probe = Arc::new(SweepProbe::default());
    let first = probe.called.notified();
    let (_shutdown, receiver) = watch::channel(false);
    let scheduler =
        SandboxScheduler::with_interval(Arc::clone(&probe), Duration::from_secs(1)).spawn(receiver);
    first.await;
    assert_eq!(probe.calls.load(Ordering::SeqCst), 1);

    let second = probe.called.notified();
    tokio::time::advance(Duration::from_secs(1)).await;
    second.await;
    assert!(probe.calls.load(Ordering::SeqCst) >= 2);
    assert!(!scheduler.is_finished());
    scheduler.abort();
}

#[tokio::test(start_paused = true)]
async fn scheduler_exits_after_shutdown_between_sweeps() {
    let probe = Arc::new(SweepProbe::default());
    let first = probe.called.notified();
    let (shutdown, receiver) = watch::channel(false);
    let scheduler =
        SandboxScheduler::with_interval(Arc::clone(&probe), Duration::from_secs(1)).spawn(receiver);
    first.await;

    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}

struct BlockingProbe {
    calls: AtomicUsize,
    active: Arc<AtomicUsize>,
    called: Notify,
    release: Notify,
    block_all: bool,
}

struct ActiveCall(Arc<AtomicUsize>);

impl Drop for ActiveCall {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[async_trait::async_trait]
impl SandboxSweep for BlockingProbe {
    async fn run_due(&self, _now: SystemTime) -> Result<usize, SweepFailure> {
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        self.active.fetch_add(1, Ordering::SeqCst);
        let _active = ActiveCall(Arc::clone(&self.active));
        self.called.notify_one();
        if call == 0 || self.block_all {
            self.release.notified().await;
        }
        Ok(1)
    }
}

fn blocking_probe(block_all: bool) -> Arc<BlockingProbe> {
    Arc::new(BlockingProbe {
        calls: AtomicUsize::new(0),
        active: Arc::new(AtomicUsize::new(0)),
        called: Notify::new(),
        release: Notify::new(),
        block_all,
    })
}

#[tokio::test(start_paused = true)]
async fn slow_sandbox_work_does_not_block_new_due_work_or_pause_cancellation() {
    let probe = blocking_probe(false);
    let first = probe.called.notified();
    let (shutdown, receiver) = watch::channel(false);
    let mut scheduler = SandboxScheduler::with_interval(Arc::clone(&probe), DEFAULT_SWEEP_INTERVAL);
    scheduler.concurrent_sweeps = SANDBOX_CONCURRENT_SWEEPS;
    let scheduler = scheduler.spawn(receiver);
    first.await;
    for expected in 2..=6 {
        let next = probe.called.notified();
        tokio::time::advance(DEFAULT_SWEEP_INTERVAL).await;
        next.await;
        assert_eq!(probe.calls.load(Ordering::SeqCst), expected);
        assert_eq!(probe.active.load(Ordering::SeqCst), 1);
    }
    shutdown.send(true).unwrap();
    probe.release.notify_waiters();
    scheduler.await.unwrap();
    assert_eq!(probe.active.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn concurrent_sweeps_are_bounded_and_shutdown_cancels_unfinished_children() {
    let probe = blocking_probe(true);
    let (shutdown, receiver) = watch::channel(false);
    let first = probe.called.notified();
    let mut scheduler = SandboxScheduler::with_interval(Arc::clone(&probe), DEFAULT_SWEEP_INTERVAL);
    scheduler.concurrent_sweeps = SANDBOX_CONCURRENT_SWEEPS;
    let scheduler = scheduler.spawn(receiver);
    first.await;
    for _ in 1..SANDBOX_CONCURRENT_SWEEPS {
        let next = probe.called.notified();
        tokio::time::advance(DEFAULT_SWEEP_INTERVAL).await;
        next.await;
    }
    tokio::time::advance(Duration::from_secs(5)).await;
    tokio::task::yield_now().await;
    assert_eq!(
        probe.calls.load(Ordering::SeqCst),
        SANDBOX_CONCURRENT_SWEEPS
    );
    assert_eq!(
        probe.active.load(Ordering::SeqCst),
        SANDBOX_CONCURRENT_SWEEPS
    );
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
    assert_eq!(probe.active.load(Ordering::SeqCst), 0);
    assert_eq!(
        probe.calls.load(Ordering::SeqCst),
        SANDBOX_CONCURRENT_SWEEPS
    );
}

#[tokio::test(start_paused = true)]
async fn maintenance_sweeps_remain_serial() {
    let probe = blocking_probe(true);
    let first = probe.called.notified();
    let (shutdown, receiver) = watch::channel(false);
    let scheduler =
        SandboxScheduler::with_interval(Arc::clone(&probe), DEFAULT_SWEEP_INTERVAL).spawn(receiver);
    first.await;
    tokio::time::advance(Duration::from_secs(5)).await;
    tokio::task::yield_now().await;
    assert_eq!(probe.calls.load(Ordering::SeqCst), 1);
    shutdown.send(true).unwrap();
    probe.release.notify_waiters();
    scheduler.await.unwrap();
    assert_eq!(probe.active.load(Ordering::SeqCst), 0);
}

async fn settle_scheduler() {
    for _ in 0..30 {
        tokio::task::yield_now().await;
    }
}

#[tokio::test(start_paused = true)]
async fn recovered_full_schedulers_become_ready_before_long_children_finish() {
    for (name, capacity) in [("sandboxes", SANDBOX_CONCURRENT_SWEEPS), ("workspaces", 1)] {
        let probe = blocking_probe(true);
        let activity = crate::worker_supervision::Workers::new().get(name);
        let (shutdown, receiver) = watch::channel(false);
        let first = probe.called.notified();
        let mut scheduler =
            SandboxScheduler::with_interval(Arc::clone(&probe), DEFAULT_SWEEP_INTERVAL);
        scheduler.concurrent_sweeps = capacity;
        let scheduler = scheduler.spawn_supervised(receiver, activity.clone());
        first.await;
        for _ in 1..capacity {
            let next = probe.called.notified();
            tokio::time::advance(DEFAULT_SWEEP_INTERVAL).await;
            next.await;
        }
        settle_scheduler().await;
        assert_eq!(probe.active.load(Ordering::SeqCst), capacity);
        assert_eq!(activity.snapshot().state, "running");

        crate::worker_supervision::panic_next_poll(&activity);
        tokio::time::advance(DEFAULT_SWEEP_INTERVAL).await;
        settle_scheduler().await;
        assert_eq!(activity.snapshot().state, "backoff");
        assert!(!activity.snapshot().available());
        assert_eq!(probe.active.load(Ordering::SeqCst), capacity);

        tokio::time::advance(Duration::from_secs(1)).await;
        settle_scheduler().await;
        assert_eq!(activity.snapshot().state, "running");
        assert!(activity.snapshot().available());
        for _ in 0..40 {
            tokio::time::advance(DEFAULT_SWEEP_INTERVAL).await;
            settle_scheduler().await;
            assert!(activity.snapshot().available());
        }
        assert_eq!(probe.calls.load(Ordering::SeqCst), capacity);
        assert_eq!(probe.active.load(Ordering::SeqCst), capacity);
        shutdown.send(true).unwrap();
        probe.release.notify_waiters();
        scheduler.await.unwrap();
        assert_eq!(probe.active.load(Ordering::SeqCst), 0);
        assert_eq!(probe.calls.load(Ordering::SeqCst), capacity);
    }
}

#[tokio::test(start_paused = true)]
async fn capacity_cadence_keeps_watchdog_active_and_retains_owned_sweep() {
    let probe = blocking_probe(true);
    let activity = crate::worker_supervision::Workers::new().get("agent_capacity_recovery");
    let (shutdown, receiver) = watch::channel(false);
    let first = probe.called.notified();
    let scheduler = SandboxScheduler::with_interval(Arc::clone(&probe), Duration::from_secs(5))
        .spawn_supervised(receiver, activity.clone());
    first.await;
    for _ in 0..30 {
        tokio::time::advance(Duration::from_secs(1)).await;
        settle_scheduler().await;
        assert!(activity.snapshot().available());
    }
    crate::worker_supervision::stall_next_poll(&activity);
    let fault = tokio::time::Instant::now();
    for _ in 0..7 {
        tokio::time::advance(Duration::from_secs(1)).await;
        settle_scheduler().await;
        if activity.snapshot().state == "backoff" {
            break;
        }
    }
    assert_eq!(activity.snapshot().state, "backoff");
    assert!(fault.elapsed() <= Duration::from_secs(7));
    assert!(!activity.snapshot().available());
    assert_eq!(probe.calls.load(Ordering::SeqCst), 1);
    assert_eq!(probe.active.load(Ordering::SeqCst), 1);
    tokio::time::advance(Duration::from_secs(1)).await;
    settle_scheduler().await;
    assert!(activity.snapshot().available());
    shutdown.send(true).unwrap();
    probe.release.notify_waiters();
    scheduler.await.unwrap();
    assert_eq!(probe.calls.load(Ordering::SeqCst), 1);
    assert_eq!(probe.active.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn five_second_sweep_cadence_is_preserved_with_one_second_activity() {
    let probe = Arc::new(SweepProbe::default());
    let activity = crate::worker_supervision::Workers::new().get("agent_capacity_recovery");
    let (shutdown, receiver) = watch::channel(false);
    let first = probe.called.notified();
    let scheduler = SandboxScheduler::with_interval(Arc::clone(&probe), Duration::from_secs(5))
        .spawn_supervised(receiver, activity.clone());
    first.await;
    for _ in 0..4 {
        tokio::time::advance(Duration::from_secs(1)).await;
        settle_scheduler().await;
        assert!(activity.snapshot().available());
        assert_eq!(probe.calls.load(Ordering::SeqCst), 1);
    }
    let second = probe.called.notified();
    tokio::time::advance(Duration::from_secs(1)).await;
    second.await;
    assert_eq!(probe.calls.load(Ordering::SeqCst), 2);
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn delayed_wakeup_does_not_shift_the_next_planned_sweep() {
    let probe = Arc::new(SweepProbe::default());
    let (shutdown, receiver) = watch::channel(false);
    let first = probe.called.notified();
    let scheduler =
        SandboxScheduler::with_interval(Arc::clone(&probe), Duration::from_secs(1)).spawn(receiver);
    first.await;
    tokio::time::advance(Duration::from_millis(1100)).await;
    settle_scheduler().await;
    assert_eq!(probe.calls.load(Ordering::SeqCst), 2);
    tokio::time::advance(Duration::from_millis(900)).await;
    settle_scheduler().await;
    assert_eq!(probe.calls.load(Ordering::SeqCst), 3);
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}

#[path = "scheduler_failure_tests.rs"]
mod failure_tests;
