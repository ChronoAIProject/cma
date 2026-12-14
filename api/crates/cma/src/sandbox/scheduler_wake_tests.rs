use super::*;

async fn settle() {
    for _ in 0..30 {
        tokio::task::yield_now().await;
    }
}

#[tokio::test(start_paused = true)]
async fn admission_wakes_existing_sandbox_scheduler_before_next_tick() {
    let probe = Arc::new(SweepProbe::default());
    let admitted = Arc::new(Notify::new());
    let (shutdown, signal) = watch::channel(false);
    let scheduler = SandboxScheduler::with_interval(probe.clone(), DEFAULT_SWEEP_INTERVAL)
        .with_admission_wake(admitted.clone())
        .spawn(signal);
    settle().await;
    assert_eq!(probe.calls.load(Ordering::SeqCst), 1);
    let before = tokio::time::Instant::now();
    admitted.notify_one();
    settle().await;
    assert_eq!(tokio::time::Instant::now(), before);
    assert_eq!(probe.calls.load(Ordering::SeqCst), 2);
    // A later durable admission with a missed local hint is still discovered.
    tokio::time::advance(DEFAULT_SWEEP_INTERVAL).await;
    settle().await;
    assert_eq!(probe.calls.load(Ordering::SeqCst), 3);
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn admission_wake_storm_preserves_sandbox_capacity_and_one_pending_sweep() {
    let probe = blocking_probe(true);
    let admitted = Arc::new(Notify::new());
    let (shutdown, signal) = watch::channel(false);
    let mut scheduler = SandboxScheduler::with_interval(probe.clone(), DEFAULT_SWEEP_INTERVAL)
        .with_admission_wake(admitted.clone());
    scheduler.concurrent_sweeps = SANDBOX_CONCURRENT_SWEEPS;
    let scheduler = scheduler.spawn(signal);
    settle().await;
    for _ in 1..SANDBOX_CONCURRENT_SWEEPS {
        admitted.notify_one();
        settle().await;
    }
    assert_eq!(
        probe.active.load(Ordering::SeqCst),
        SANDBOX_CONCURRENT_SWEEPS
    );
    for _ in 0..1_000 {
        admitted.notify_one();
    }
    settle().await;
    assert_eq!(
        probe.calls.load(Ordering::SeqCst),
        SANDBOX_CONCURRENT_SWEEPS
    );
    let before = tokio::time::Instant::now();
    probe.release.notify_one();
    settle().await;
    assert_eq!(tokio::time::Instant::now(), before);
    assert_eq!(
        probe.calls.load(Ordering::SeqCst),
        SANDBOX_CONCURRENT_SWEEPS + 1
    );
    assert_eq!(
        probe.active.load(Ordering::SeqCst),
        SANDBOX_CONCURRENT_SWEEPS
    );
    // Another retained wake must not bypass a requested shutdown.
    admitted.notify_one();
    shutdown.send(true).unwrap();
    settle().await;
    probe.release.notify_waiters();
    scheduler.await.unwrap();
    assert_eq!(
        probe.calls.load(Ordering::SeqCst),
        SANDBOX_CONCURRENT_SWEEPS + 1
    );
    assert_eq!(probe.active.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn retry_wake_fires_promptly_at_ready_at_and_stays_silent_when_idle() {
    let probe = Arc::new(SweepProbe::default());
    let retry_wake = Arc::new(RetryWake::default());
    let (shutdown, signal) = watch::channel(false);
    let scheduler = SandboxScheduler::with_interval(probe.clone(), DEFAULT_SWEEP_INTERVAL)
        .with_retry_wake(retry_wake.clone())
        .spawn(signal);
    settle().await;
    assert_eq!(probe.calls.load(Ordering::SeqCst), 1);

    // Idle scheduler must not perform extra sweeps before DEFAULT_SWEEP_INTERVAL (3s).
    tokio::time::advance(Duration::from_millis(1_500)).await;
    settle().await;
    assert_eq!(probe.calls.load(Ordering::SeqCst), 1);

    // Arming a 250ms retry wakes promptly right at +250ms, well before the 3s sweep.
    let armed_at = Instant::now();
    retry_wake.schedule(armed_at + Duration::from_millis(250));
    tokio::time::advance(Duration::from_millis(249)).await;
    settle().await;
    assert_eq!(probe.calls.load(Ordering::SeqCst), 1);

    tokio::time::advance(Duration::from_millis(1)).await;
    settle().await;
    assert_eq!(probe.calls.load(Ordering::SeqCst), 2);
    assert_eq!(armed_at.elapsed(), Duration::from_millis(250));

    // Once consumed, no further idle wakes happen until the 3s periodic sweep.
    tokio::time::advance(Duration::from_millis(1_249)).await;
    settle().await;
    assert_eq!(probe.calls.load(Ordering::SeqCst), 2);

    tokio::time::advance(Duration::from_millis(1)).await;
    settle().await;
    assert_eq!(probe.calls.load(Ordering::SeqCst), 3);

    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn retry_wake_rearms_earlier_deadline_preserves_later_and_respects_capacity() {
    let probe = blocking_probe(true);
    let retry_wake = Arc::new(RetryWake::default());
    let (shutdown, signal) = watch::channel(false);
    let mut scheduler = SandboxScheduler::with_interval(probe.clone(), DEFAULT_SWEEP_INTERVAL)
        .with_retry_wake(retry_wake.clone());
    scheduler.concurrent_sweeps = SANDBOX_CONCURRENT_SWEEPS;
    let scheduler = scheduler.spawn(signal);
    settle().await;
    assert_eq!(probe.calls.load(Ordering::SeqCst), 1);

    // Arm a later retry first, then an earlier retry: both fire on time.
    let start = Instant::now();
    retry_wake.schedule(start + Duration::from_millis(500));
    retry_wake.schedule(start + Duration::from_millis(250));
    tokio::time::advance(Duration::from_millis(250)).await;
    settle().await;
    assert_eq!(probe.calls.load(Ordering::SeqCst), 2);

    tokio::time::advance(Duration::from_millis(250)).await;
    settle().await;
    assert_eq!(probe.calls.load(Ordering::SeqCst), 3);

    // Fill every remaining slot before checking that a due retry waits for capacity.
    for _ in 3..SANDBOX_CONCURRENT_SWEEPS {
        retry_wake.schedule(Instant::now() + Duration::from_millis(100));
        tokio::time::advance(Duration::from_millis(100)).await;
        settle().await;
    }
    assert_eq!(
        probe.active.load(Ordering::SeqCst),
        SANDBOX_CONCURRENT_SWEEPS
    );

    retry_wake.schedule(Instant::now() + Duration::from_millis(100));
    tokio::time::advance(Duration::from_millis(100)).await;
    settle().await;
    assert_eq!(
        probe.calls.load(Ordering::SeqCst),
        SANDBOX_CONCURRENT_SWEEPS
    );

    probe.release.notify_one();
    settle().await;
    assert_eq!(
        probe.calls.load(Ordering::SeqCst),
        SANDBOX_CONCURRENT_SWEEPS + 1
    );

    // A pending retry wake cancels cleanly on shutdown without spawning extra work.
    retry_wake.schedule(Instant::now() + Duration::from_millis(50));
    shutdown.send(true).unwrap();
    settle().await;
    probe.release.notify_waiters();
    scheduler.await.unwrap();
    assert_eq!(
        probe.calls.load(Ordering::SeqCst),
        SANDBOX_CONCURRENT_SWEEPS + 1
    );
    assert_eq!(probe.active.load(Ordering::SeqCst), 0);
}
