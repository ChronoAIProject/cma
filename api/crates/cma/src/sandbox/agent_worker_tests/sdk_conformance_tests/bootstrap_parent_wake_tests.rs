use super::*;
use crate::sandbox::agent_worker::ScheduleOutcome;
use crate::sandbox::lifecycle_failure::{LifecycleAttempt, Phase};

#[tokio::test(start_paused = true)]
async fn bootstrap_parent_readiness_wakes_current_lease_without_poll_delay() {
    for notified in [false, true] {
        let readiness = Arc::new(tokio::sync::Notify::new());
        let fixture = BootstrapHarness::with_readiness(Some(readiness.clone())).await;
        let h = &fixture.harness;
        let agent = fixture.admit(None).await;
        let before = h.backend.requests().await.len();
        let started = tokio::time::Instant::now();
        tokio::join!(h.run(&agent.id, h.now), async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            fixture.ready().await;
            if notified {
                readiness.notify_waiters();
            }
        });
        assert_eq!(
            started.elapsed(),
            Duration::from_millis(if notified { 100 } else { 250 })
        );
        assert_eq!(
            h.stored(&agent.id).await.work.step,
            AgentWorkStep::AddWorktree
        );
        assert_eq!(h.backend.requests().await.len(), before);
    }
}

#[tokio::test(start_paused = true)]
async fn bootstrap_parent_hint_does_not_grant_readiness_or_reset_the_wait_budget() {
    let readiness = Arc::new(tokio::sync::Notify::new());
    let fixture = BootstrapHarness::with_readiness(Some(readiness.clone())).await;
    let h = &fixture.harness;
    let agent = fixture.admit(None).await;
    let before = h.backend.requests().await.len();
    let started = tokio::time::Instant::now();
    tokio::join!(h.run(&agent.id, h.now), async {
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            readiness.notify_waiters();
        }
    });
    assert_eq!(started.elapsed(), Duration::from_secs(1));
    let waiting = h.stored(&agent.id).await;
    assert_eq!(waiting.work.step, AgentWorkStep::WaitForWorkspace);
    assert!(waiting.has_no_runtime_effects());
    assert!(waiting.work.lease.is_none());
    assert_eq!(h.backend.requests().await.len(), before);
}

#[tokio::test(start_paused = true)]
async fn bootstrap_parent_hint_cannot_override_stop_during_wait() {
    let readiness = Arc::new(tokio::sync::Notify::new());
    let fixture = BootstrapHarness::with_readiness(Some(readiness.clone())).await;
    let h = &fixture.harness;
    let agent = fixture.admit(None).await;
    let before = h.backend.requests().await.len();
    let started = tokio::time::Instant::now();
    tokio::join!(h.run(&agent.id, h.now), async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let current = h.stored(&agent.id).await;
        h.store
            .schedule_agent_stop(AgentStopRequest {
                target: AgentControlTarget::from(&current),
                reason: AgentStopReason::Owner,
                requested_at: rfc3339_at(h.now),
            })
            .await
            .unwrap();
        fixture.ready().await;
        readiness.notify_waiters();
    });
    assert_eq!(started.elapsed(), Duration::from_millis(100));
    assert_ne!(
        h.stored(&agent.id).await.work.step,
        AgentWorkStep::AddWorktree
    );
    assert_eq!(h.backend.requests().await.len(), before);
}

#[tokio::test(start_paused = true)]
async fn bootstrap_parent_readiness_before_registration_uses_durable_state() {
    let readiness = Arc::new(tokio::sync::Notify::new());
    let fixture = BootstrapHarness::with_readiness(Some(readiness.clone())).await;
    let h = &fixture.harness;
    let agent = fixture.admit(None).await;
    fixture.ready().await;
    readiness.notify_waiters();
    let started = tokio::time::Instant::now();
    h.run(&agent.id, h.now).await;
    assert_eq!(started.elapsed(), Duration::ZERO);
    assert_eq!(
        h.stored(&agent.id).await.work.step,
        AgentWorkStep::AddWorktree
    );
}

#[tokio::test(start_paused = true)]
async fn wait_for_workspace_backs_off_when_parent_sandbox_is_retrying_and_still_wakes_on_notify() {
    let readiness = Arc::new(tokio::sync::Notify::new());
    let fixture = BootstrapHarness::with_readiness(Some(readiness.clone())).await;
    let h = &fixture.harness;
    let agent = fixture.admit(None).await;

    // Put the parent Sandbox on attempt 3 backed off 60s into the future.
    let mut parent = h
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let expected = parent.revision;
    parent.work.attempts = 3;
    parent.work.ready_at = rfc3339_at(h.now + Duration::from_secs(60));
    parent.revision += 1;
    h.store.save_sandbox(expected, parent).await.unwrap();

    let started = tokio::time::Instant::now();
    let attempt = LifecycleAttempt::new(Phase::Execution, Some(&agent.id));
    let outcome = h
        .worker
        .run_scheduled_outcome(&agent.id, h.now, &attempt)
        .await
        .unwrap();
    assert_eq!(outcome, ScheduleOutcome::Completed);
    assert_eq!(started.elapsed(), Duration::from_secs(1));
    let waiting = h.stored(&agent.id).await;
    assert_eq!(waiting.work.step, AgentWorkStep::WaitForWorkspace);
    assert!(waiting.work.lease.is_none());
    // Deferred at h.now + 1s with attempt-3 backoff (8s) instead of due = at (0s spin).
    assert_eq!(
        waiting.work.ready_at,
        rfc3339_at(h.now + Duration::from_secs(1 + 8))
    );
    assert_eq!(
        h.worker
            .run_scheduled_outcome(&agent.id, h.now + Duration::from_secs(2), &attempt)
            .await
            .unwrap(),
        ScheduleOutcome::Idle
    );

    // When parent.work.ready_at is earlier than the scaled backoff, cap due at parent.work.ready_at.
    let mut parent = h
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let expected = parent.revision;
    parent.work.attempts = 4;
    let parent_due = h.now + Duration::from_secs(13);
    parent.work.ready_at = rfc3339_at(parent_due);
    parent.revision += 1;
    h.store.save_sandbox(expected, parent).await.unwrap();

    assert_eq!(
        h.worker
            .run_scheduled_outcome(&agent.id, h.now + Duration::from_secs(9), &attempt)
            .await
            .unwrap(),
        ScheduleOutcome::Completed
    );
    let capped = h.stored(&agent.id).await;
    assert_eq!(capped.work.ready_at, rfc3339_at(parent_due));

    // Even when parent has work.attempts > 0, parent_readiness still wakes the active lease immediately.
    let wake_started = tokio::time::Instant::now();
    tokio::join!(h.run(&agent.id, parent_due), async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        fixture.ready().await;
        readiness.notify_waiters();
    });
    assert_eq!(wake_started.elapsed(), Duration::from_millis(100));
    assert_eq!(
        h.stored(&agent.id).await.work.step,
        AgentWorkStep::AddWorktree
    );
}
