use futures_util::FutureExt;

use super::*;

#[tokio::test(start_paused = true)]
async fn due_workspace_wake_survives_an_older_discovery() {
    let probe = Arc::new(Probe::default());
    let release = Arc::new(Notify::new());
    let id = probe.put("agt_wait", Behavior::DeferDue(release.clone()));
    let scheduler = probe.scheduler(2);
    let admitted = scheduler.admitted.clone();
    let (shutdown, signal) = watch::channel(false);
    let scheduler = scheduler.spawn(signal);
    settle().await;
    assert_eq!(probe.calls(&id), 1);

    // Hold an empty result from before the release. The release must leave
    // one hint for a fresh discovery after that old result is processed.
    probe.jobs.lock().unwrap().remove(&id);
    let old_read = Arc::new(Notify::new());
    *probe.poll_release.lock().unwrap() = Some(old_read.clone());
    admitted.notify_one();
    settle().await;
    assert_eq!(probe.polls.load(Ordering::SeqCst), 2);
    let released_at = Instant::now();
    release.notify_one();
    settle().await;
    assert_eq!(probe.polls.load(Ordering::SeqCst), 2);
    assert_eq!(probe.calls(&id), 1);

    old_read.notify_one();
    settle().await;
    assert_eq!(Instant::now(), released_at);
    assert_eq!(probe.polls.load(Ordering::SeqCst), 3);
    assert_eq!(probe.calls(&id), 2);
    assert!(probe.completed.lock().unwrap().contains(&id));
    assert_eq!(probe.peak.load(Ordering::SeqCst), 1);
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn draining_a_due_workspace_wait_does_not_wake_discovery() {
    let probe = Arc::new(Probe::default());
    let release = Arc::new(Notify::new());
    let id = probe.put("agt_wait", Behavior::DeferDue(release.clone()));
    let scheduler = probe.scheduler(1);
    let admitted = scheduler.admitted.clone();
    let (shutdown, signal) = watch::channel(false);
    let scheduler = scheduler.spawn(signal);
    settle().await;
    assert_eq!(probe.calls(&id), 1);

    shutdown.send(true).unwrap();
    settle().await;
    release.notify_one();
    scheduler.await.unwrap();

    assert_eq!(probe.polls.load(Ordering::SeqCst), 1);
    assert_eq!(probe.calls(&id), 1);
    assert!(probe.jobs.lock().unwrap().contains_key(&id));
    assert!(admitted.notified().now_or_never().is_none());
}

#[tokio::test(start_paused = true)]
async fn periodic_discovery_still_finds_work_without_a_local_notification() {
    let probe = Arc::new(Probe::default());
    let (shutdown, signal) = watch::channel(false);
    let scheduler = probe.scheduler(1).spawn(signal);
    settle().await;
    let id = probe.put("agt_remote", Behavior::Complete);
    tokio::time::advance(Duration::from_millis(999)).await;
    settle().await;
    assert_eq!(probe.polls.load(Ordering::SeqCst), 1);
    assert_eq!(probe.calls(&id), 0);

    tokio::time::advance(Duration::from_millis(1)).await;
    settle().await;
    assert_eq!(probe.polls.load(Ordering::SeqCst), 2);
    assert_eq!(probe.calls(&id), 1);
    assert!(probe.completed.lock().unwrap().contains(&id));
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}
