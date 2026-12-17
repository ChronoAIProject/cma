use futures_util::FutureExt;

use super::*;

#[tokio::test(start_paused = true)]
async fn due_workspace_wake_survives_an_older_discovery() {
    let logs = DiagnosticOutput::default();
    // Include this subscriber when a parallel test first registers a shared callsite.
    let _other_dispatch = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    let _subscriber =
        tracing::subscriber::set_default(logs.subscriber(true, "agent_scheduler_failure=debug"));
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

    tokio::time::advance(Duration::from_millis(200)).await;
    old_read.notify_one();
    settle().await;
    assert_eq!(Instant::now() - released_at, Duration::from_millis(200));
    assert_eq!(probe.polls.load(Ordering::SeqCst), 3);
    assert_eq!(probe.calls(&id), 2);
    assert!(probe.completed.lock().unwrap().contains(&id));
    assert_eq!(probe.peak.load(Ordering::SeqCst), 1);
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();

    let events = logs.events();
    let matching = |message: &str| {
        events
            .iter()
            .map(|event| &event["fields"])
            .filter(|fields| fields["message"] == message)
            .collect::<Vec<_>>()
    };
    let discoveries = matching("Agent work discovery completed");
    let slots = matching("Agent execution slot started");
    let releases = matching("Agent execution slot released");
    assert_eq!((discoveries.len(), slots.len(), releases.len()), (3, 2, 2));
    assert_eq!(slots[0]["discovery_id"], discoveries[0]["discovery_id"]);
    assert_eq!(slots[0]["attempt_id"], releases[0]["attempt_id"]);
    assert_eq!(releases[0]["wake"], "submitted");
    assert_eq!(releases[0]["rediscovery_hint_id"], slots[0]["attempt_id"]);
    assert!(discoveries[1].get("rediscovery_hint_id").is_none());
    assert_eq!(
        discoveries[2]["rediscovery_hint_id"],
        releases[0]["rediscovery_hint_id"]
    );
    assert_eq!(discoveries[2]["rediscovery_wait_ms"], 200);
    assert_eq!(slots[1]["discovery_id"], discoveries[2]["discovery_id"]);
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
