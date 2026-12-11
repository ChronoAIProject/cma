use futures_util::FutureExt;

use super::*;

#[tokio::test(start_paused = true)]
async fn idle_discovery_preserves_admission_wake_and_falls_back_without_it() {
    for wake in [true, false] {
        let probe = Arc::new(Probe::default());
        let mut scheduler = probe.scheduler(2);
        scheduler.sweep_interval = SWEEP_INTERVAL;
        let admitted = scheduler.admitted.clone();
        let (shutdown, signal) = watch::channel(false);
        let scheduler = scheduler.spawn(signal);
        settle().await;
        let id = probe.put("agt_after_empty", Behavior::Complete);
        let before = Instant::now();
        if wake {
            admitted.notify_one();
        } else {
            tokio::time::advance(SWEEP_INTERVAL - Duration::from_millis(1)).await;
            settle().await;
            assert_eq!(probe.polls.load(Ordering::SeqCst), 1);
            assert_eq!(probe.calls(&id), 0);
            tokio::time::advance(Duration::from_millis(1)).await;
        }
        settle().await;
        assert_eq!(probe.calls(&id), 1);
        assert_eq!(
            before.elapsed().as_secs(),
            if wake { 0 } else { SWEEP_INTERVAL.as_secs() }
        );
        shutdown.send(true).unwrap();
        scheduler.await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn admission_wake_discovers_before_next_tick_without_extra_reconciliation() {
    let probe = Arc::new(Probe::default());
    let scheduler = probe.scheduler(2);
    let admitted = scheduler.admitted.clone();
    let (shutdown, signal) = watch::channel(false);
    let scheduler = scheduler.spawn(signal);
    settle().await;
    let before = tokio::time::Instant::now();

    let id = probe.put("agt_new", Behavior::Complete);
    admitted.notify_one();
    settle().await;
    assert!(probe.completed.lock().unwrap().contains(&id));
    assert_eq!(tokio::time::Instant::now(), before);
    assert_eq!(probe.polls.load(Ordering::SeqCst), 2);
    assert_eq!(probe.reconciles.load(Ordering::SeqCst), 1);
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn admission_without_a_wake_is_recovered_by_periodic_discovery() {
    let probe = Arc::new(Probe::default());
    let (shutdown, signal) = watch::channel(false);
    let scheduler = probe.scheduler(2).spawn(signal);
    settle().await;
    let id = probe.put("agt_missed", Behavior::Complete);
    settle().await;
    assert_eq!(probe.calls(&id), 0);
    tokio::time::advance(SWEEP_INTERVAL).await;
    settle().await;
    assert!(probe.completed.lock().unwrap().contains(&id));
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn wake_storm_retains_one_discovery_through_full_capacity() {
    let probe = Arc::new(Probe::default());
    let release = Arc::new(Notify::new());
    let running = probe.put("agt_running", Behavior::Wait(release.clone()));
    let scheduler = probe.scheduler(1);
    let admitted = scheduler.admitted.clone();
    let (shutdown, signal) = watch::channel(false);
    let scheduler = scheduler.spawn(signal);
    settle().await;
    let id = probe.put("agt_new", Behavior::Complete);
    for _ in 0..1_000 {
        admitted.notify_one();
    }
    settle().await;
    assert_eq!(probe.polls.load(Ordering::SeqCst), 1);
    assert_eq!(probe.calls(&id), 0);
    assert_eq!(probe.active.load(Ordering::SeqCst), 1);
    let before = tokio::time::Instant::now();
    release.notify_one();
    settle().await;
    assert_eq!(tokio::time::Instant::now(), before);
    assert!(probe.completed.lock().unwrap().contains(&id));
    assert_eq!(probe.calls(&running), 1);
    assert_eq!(probe.polls.load(Ordering::SeqCst), 2);
    assert_eq!(probe.peak.load(Ordering::SeqCst), 1);
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn admission_during_stale_discovery_preserves_wake_for_a_fresh_query() {
    let probe = Arc::new(Probe::default());
    let release = Arc::new(Notify::new());
    *probe.poll_release.lock().unwrap() = Some(release.clone());
    let scheduler = probe.scheduler(2);
    let admitted = scheduler.admitted.clone();
    let (shutdown, signal) = watch::channel(false);
    let scheduler = scheduler.spawn(signal);
    settle().await;
    // The first discovery captured an empty snapshot before this admission.
    let id = probe.put("agt_new", Behavior::Complete);
    admitted.notify_one();
    settle().await;
    assert_eq!(probe.polls.load(Ordering::SeqCst), 1);
    assert_eq!(probe.calls(&id), 0);
    let before = tokio::time::Instant::now();
    release.notify_one();
    settle().await;
    assert_eq!(tokio::time::Instant::now(), before);
    assert_eq!(probe.polls.load(Ordering::SeqCst), 2);
    assert!(probe.completed.lock().unwrap().contains(&id));
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn retained_admission_wake_does_not_start_work_after_shutdown() {
    let probe = Arc::new(Probe::default());
    let release = Arc::new(Notify::new());
    probe.put("agt_running", Behavior::Wait(release.clone()));
    let scheduler = probe.scheduler(1);
    let admitted = scheduler.admitted.clone();
    let (shutdown, signal) = watch::channel(false);
    let scheduler = scheduler.spawn(signal);
    settle().await;
    let id = probe.put("agt_queued", Behavior::Complete);
    admitted.notify_one();
    shutdown.send(true).unwrap();
    settle().await;
    release.notify_one();
    scheduler.await.unwrap();
    assert_eq!(probe.calls(&id), 0);
    assert_eq!(probe.polls.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn event_driven_reconciliation_wakes_on_parent_readiness() {
    let probe = Arc::new(Probe::default());
    let mut scheduler = probe.scheduler(2);
    scheduler.event_driven_reconciliation = true;
    let parent_ready = scheduler.parent_ready.clone();
    let (shutdown, signal) = watch::channel(false);
    let scheduler = scheduler.spawn(signal);
    settle().await;
    let before = probe.reconciles.load(Ordering::SeqCst);

    parent_ready.notify_waiters();
    tokio::time::advance(SWEEP_INTERVAL).await;
    settle().await;

    assert!(probe.reconciles.load(Ordering::SeqCst) > before);
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn event_driven_reconciliation_falls_back_after_a_missed_wake() {
    let probe = Arc::new(Probe::default());
    let mut scheduler = probe.scheduler(2);
    scheduler.event_driven_reconciliation = true;
    let (shutdown, signal) = watch::channel(false);
    let scheduler = scheduler.spawn(signal);
    settle().await;
    let before = probe.reconciles.load(Ordering::SeqCst);

    tokio::time::advance(RECONCILIATION_FALLBACK_INTERVAL).await;
    settle().await;

    assert!(probe.reconciles.load(Ordering::SeqCst) > before);
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn paced_reconciliation_preserves_discovery_and_recovers_without_a_wake() {
    let probe = Arc::new(Probe::default());
    let (shutdown, signal) = watch::channel(false);
    let scheduler = probe
        .scheduler(2)
        .with_idle_reconciliation_pacing(true)
        .spawn(signal);
    settle().await;
    assert_eq!(probe.reconciles.load(Ordering::SeqCst), 1);
    let admitted = probe.put("agt_during_quiet_period", Behavior::Complete);
    tokio::time::advance(SWEEP_INTERVAL).await;
    settle().await;
    assert_eq!(probe.calls(&admitted), 1);
    assert_eq!(probe.reconciles.load(Ordering::SeqCst), 1);
    tokio::time::advance(PACED_RECONCILIATION_INTERVAL - SWEEP_INTERVAL).await;
    settle().await;
    assert_eq!(probe.reconciles.load(Ordering::SeqCst), 2);
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn paced_reconciliation_preserves_parent_and_ownership_wakes() {
    for parent in [true, false] {
        let probe = Arc::new(Probe::default());
        let scheduler = probe.scheduler(2).with_idle_reconciliation_pacing(true);
        let parent_ready = scheduler.parent_ready.clone();
        let ownership = scheduler.ownership_acquired.clone();
        let (shutdown, signal) = watch::channel(false);
        let scheduler = scheduler.spawn(signal);
        settle().await;
        tokio::time::advance(SWEEP_INTERVAL).await;
        settle().await;
        assert_eq!(probe.reconciles.load(Ordering::SeqCst), 1);

        if parent {
            parent_ready.notify_waiters();
        } else {
            ownership.notify_one();
        }
        settle().await;
        assert_eq!(probe.reconciles.load(Ordering::SeqCst), 2);
        shutdown.send(true).unwrap();
        scheduler.await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn agent_reconciliation_continuation_resumes_after_fallback_and_yields_capacity() {
    let probe = Arc::new(Probe::default());
    let mut scheduler = probe.scheduler(2).with_resumable_reconciliation(true);
    scheduler.event_driven_reconciliation = true;
    scheduler.budget = crate::background::BackgroundBudget::with_concurrency(1);
    let between_slices = crate::background::BackgroundWork::new(
        scheduler.budget.clone(),
        "reconciliation_test_interleaving",
        Duration::from_secs(1),
        Duration::ZERO,
    );
    let (shutdown, signal) = watch::channel(false);
    let scheduler = scheduler.spawn(signal);
    settle().await;
    assert_eq!(probe.reconciliation_slices.load(Ordering::SeqCst), 1);
    assert_eq!(probe.reconciles.load(Ordering::SeqCst), 0);

    // Work becomes visible without delivering a parent-readiness wake.
    probe.slices_to_yield.store(2, Ordering::SeqCst);
    tokio::time::advance(RECONCILIATION_FALLBACK_INTERVAL).await;
    settle().await;
    assert_eq!(probe.reconciliation_slices.load(Ordering::SeqCst), 2);
    let foreground = between_slices.foreground();
    assert_eq!(
        between_slices.run(|| async { Ok(()) }).await.unwrap(),
        Some(())
    );
    drop(foreground);

    // Resume within the ordinary interval without waiting for another fallback.
    tokio::time::advance(SWEEP_INTERVAL).await;
    settle().await;
    assert_eq!(probe.reconciliation_slices.load(Ordering::SeqCst), 3);
    tokio::time::advance(SWEEP_INTERVAL).await;
    settle().await;
    assert_eq!(probe.reconciliation_slices.load(Ordering::SeqCst), 3);
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn event_driven_reconciliation_failure_does_not_stop_fallback() {
    let probe = Arc::new(Probe::default());
    let mut scheduler = probe.scheduler(2);
    scheduler.event_driven_reconciliation = true;
    let parent_ready = scheduler.parent_ready.clone();
    let (shutdown, signal) = watch::channel(false);
    let scheduler = scheduler.spawn(signal);
    settle().await;

    probe.fail_reconcile.store(true, Ordering::SeqCst);
    let before = probe.reconciles.load(Ordering::SeqCst);
    parent_ready.notify_waiters();
    tokio::time::advance(SWEEP_INTERVAL).await;
    settle().await;
    assert!(probe.reconciles.load(Ordering::SeqCst) > before);

    tokio::time::advance(RECONCILIATION_FALLBACK_INTERVAL).await;
    settle().await;

    assert!(probe.reconciles.load(Ordering::SeqCst) > before + 1);
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn ownership_acquired_wakes_event_driven_reconciliation_without_thirty_second_wait() {
    let probe = Arc::new(Probe::default());
    let mut scheduler = probe.scheduler(2);
    scheduler.event_driven_reconciliation = true;
    let ownership_acquired = scheduler.ownership_acquired.clone();
    let (shutdown, signal) = watch::channel(false);
    let scheduler = scheduler.spawn(signal);
    settle().await;
    let before = probe.reconciles.load(Ordering::SeqCst);

    ownership_acquired.notify_one();
    tokio::time::advance(SWEEP_INTERVAL).await;
    settle().await;

    assert!(probe.reconciles.load(Ordering::SeqCst) > before);
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn full_shared_background_budget_does_not_delay_admitted_agent_work() {
    let probe = Arc::new(Probe::default());
    let id = probe.put("agt_priority", Behavior::Complete);
    let scheduler = probe.scheduler(1);
    let release = Arc::new(Notify::new());
    let mut holders = Vec::new();
    for name in ["maintenance", "backfill"] {
        let work = crate::background::BackgroundWork::new(
            scheduler.budget.clone(),
            name,
            Duration::from_secs(60),
            Duration::ZERO,
        );
        let release = release.clone();
        holders.push(tokio::spawn(async move {
            work.run(|| async {
                release.notified().await;
                Ok(())
            })
            .await
        }));
    }
    settle().await;
    let (shutdown, signal) = watch::channel(false);
    let scheduler = scheduler.spawn(signal);
    settle().await;
    assert!(probe.completed.lock().unwrap().contains(&id));
    assert_eq!(probe.reconciles.load(Ordering::SeqCst), 0);
    release.notify_waiters();
    for holder in holders {
        holder.await.unwrap().unwrap();
    }
    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;
    assert!(probe.reconciles.load(Ordering::SeqCst) > 0);
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn foreign_owner_defer_deadline_wakes_event_driven_reconciliation_before_fallback() {
    let probe = Arc::new(Probe::default());
    let wake_at = Instant::now() + Duration::from_millis(750);
    *probe.foreign_reconcile_wake.lock().unwrap() = Some(wake_at);
    let mut scheduler = probe.scheduler(2).with_resumable_reconciliation(true);
    scheduler.event_driven_reconciliation = true;
    let (shutdown, signal) = watch::channel(false);
    let scheduler = scheduler.spawn(signal);
    settle().await;
    assert_eq!(probe.reconciliation_slices.load(Ordering::SeqCst), 1);

    // Must wake at the foreign-owner deadline (750 ms), not wait 30 s fallback.
    tokio::time::advance(Duration::from_millis(800)).await;
    settle().await;
    assert_eq!(probe.reconciliation_slices.load(Ordering::SeqCst), 2);
    // Consumed once: does not busy-loop after waking.
    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;
    assert_eq!(probe.reconciliation_slices.load(Ordering::SeqCst), 2);
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn work_offered_while_its_agent_holds_a_slot_runs_when_the_slot_is_released() {
    let probe = Arc::new(Probe::default());
    let release = Arc::new(Notify::new());
    let id = probe.put("agt_busy", Behavior::WaitThenDue(release.clone()));
    let mut scheduler = probe.scheduler(2);
    scheduler.sweep_interval = SWEEP_INTERVAL;
    let admitted = scheduler.admitted.clone();
    let (shutdown, signal) = watch::channel(false);
    let scheduler = scheduler.spawn(signal);
    settle().await;
    assert_eq!(probe.calls(&id), 1);
    assert_eq!(probe.polls.load(Ordering::SeqCst), 1);

    // A command admitted for the busy Agent wakes discovery. Its page offers
    // the Agent, which cannot start twice, so that wake is spent.
    admitted.notify_one();
    settle().await;
    assert_eq!(probe.calls(&id), 1);
    assert_eq!(probe.polls.load(Ordering::SeqCst), 2);

    let released_at = Instant::now();
    release.notify_one();
    settle().await;
    assert_eq!(probe.calls(&id), 2);
    assert!(probe.completed.lock().unwrap().contains(&id));
    assert_eq!(Instant::now(), released_at);
    assert_eq!(probe.polls.load(Ordering::SeqCst), 3);
    assert_eq!(probe.peak.load(Ordering::SeqCst), 1);
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn an_attempt_that_did_no_work_asks_for_no_discovery_on_release() {
    let probe = Arc::new(Probe::default());
    let release = Arc::new(Notify::new());
    let id = probe.put("agt_idle", Behavior::WaitThenIdle(release.clone()));
    let mut scheduler = probe.scheduler(2);
    scheduler.sweep_interval = SWEEP_INTERVAL;
    let admitted = scheduler.admitted.clone();
    let (shutdown, signal) = watch::channel(false);
    let scheduler = scheduler.spawn(signal);
    settle().await;
    admitted.notify_one();
    settle().await;
    assert_eq!(probe.calls(&id), 1);
    assert_eq!(probe.polls.load(Ordering::SeqCst), 2);

    // The page offered the Agent while it held the slot, but its attempt
    // changes nothing. A discovery here would offer it again without end.
    release.notify_one();
    settle().await;
    assert_eq!(probe.polls.load(Ordering::SeqCst), 2);
    assert_eq!(probe.calls(&id), 1);
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn released_slot_without_a_spent_wake_starts_no_discovery() {
    let probe = Arc::new(Probe::default());
    let release = Arc::new(Notify::new());
    let id = probe.put("agt_busy", Behavior::Wait(release.clone()));
    let mut scheduler = probe.scheduler(2);
    scheduler.sweep_interval = SWEEP_INTERVAL;
    let (shutdown, signal) = watch::channel(false);
    let scheduler = scheduler.spawn(signal);
    settle().await;
    assert_eq!(probe.calls(&id), 1);

    release.notify_one();
    settle().await;
    assert!(probe.completed.lock().unwrap().contains(&id));
    assert_eq!(probe.polls.load(Ordering::SeqCst), 1);
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn draining_a_slot_with_a_spent_wake_does_not_wake_discovery() {
    let probe = Arc::new(Probe::default());
    let release = Arc::new(Notify::new());
    let id = probe.put("agt_busy", Behavior::WaitThenDue(release.clone()));
    let mut scheduler = probe.scheduler(2);
    scheduler.sweep_interval = SWEEP_INTERVAL;
    let admitted = scheduler.admitted.clone();
    let (shutdown, signal) = watch::channel(false);
    let scheduler = scheduler.spawn(signal);
    settle().await;
    admitted.notify_one();
    settle().await;
    assert_eq!(probe.polls.load(Ordering::SeqCst), 2);

    shutdown.send(true).unwrap();
    settle().await;
    release.notify_one();
    scheduler.await.unwrap();

    assert_eq!(probe.polls.load(Ordering::SeqCst), 2);
    assert_eq!(probe.calls(&id), 1);
    assert!(admitted.notified().now_or_never().is_none());
}
