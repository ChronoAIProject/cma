use super::tests::{settle, Behavior, Probe};
use super::*;

#[tokio::test(start_paused = true)]
async fn workspace_wait_claim_retry_does_not_need_a_second_discovery() {
    let probe = Arc::new(Probe::default());
    let id = probe.put("agt_wait", Behavior::RecoverOnClaimRetry);
    let (shutdown, signal) = watch::channel(false);
    let scheduler = probe.scheduler(1).spawn(signal);
    settle().await;
    assert_eq!(probe.calls(&id), 1);

    tokio::time::advance(Duration::from_millis(90)).await;
    settle().await;
    assert_eq!(probe.calls(&id), 1);

    tokio::time::advance(Duration::from_millis(170)).await;
    settle().await;
    assert_eq!(probe.calls(&id), 2);
    assert!(probe.completed.lock().unwrap().contains(&id));

    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn workspace_wait_claim_retry_is_spent_when_the_same_revision_still_conflicts() {
    let probe = Arc::new(Probe::default());
    let id = probe.put("agt_wait", Behavior::ClaimExhausted);
    let (shutdown, signal) = watch::channel(false);
    let scheduler = probe.scheduler(1).spawn(signal);
    settle().await;
    assert_eq!(probe.calls(&id), 1);

    tokio::time::advance(Duration::from_millis(250)).await;
    settle().await;
    assert_eq!(probe.calls(&id), 2);
    tokio::time::advance(Duration::from_millis(250)).await;
    settle().await;
    assert_eq!(probe.calls(&id), 2);

    tokio::time::advance(Duration::from_millis(500)).await;
    settle().await;
    assert_eq!(probe.calls(&id), 3, "normal discovery resumes");
    tokio::time::advance(Duration::from_millis(250)).await;
    settle().await;
    assert_eq!(probe.calls(&id), 3, "same revision cannot rearm the retry");

    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}
