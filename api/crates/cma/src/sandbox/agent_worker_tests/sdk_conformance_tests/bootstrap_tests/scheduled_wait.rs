use super::*;
use crate::sandbox::agent_worker::ScheduleOutcome;
use crate::sandbox::lifecycle_failure::{LifecycleAttempt, Phase};

#[tokio::test(start_paused = true)]
async fn bootstrap_only_confirmed_due_workspace_release_requests_rediscovery() {
    let fixture = BootstrapHarness::new().await;
    let h = &fixture.harness;
    let agent = fixture.admit(None).await;
    let before = h.backend.requests().await.len();
    let started = tokio::time::Instant::now();
    let attempt = LifecycleAttempt::new(Phase::Execution, Some(&agent.id));
    let outcome = h
        .worker
        .run_scheduled_outcome(&agent.id, h.now, &attempt)
        .await
        .unwrap();
    assert_eq!(outcome, ScheduleOutcome::RediscoverDueWait);
    assert_eq!(started.elapsed(), Duration::from_secs(1));
    let released = h.stored(&agent.id).await;
    assert_eq!(released.status, AgentStatus::Starting);
    assert!(released.has_no_runtime_effects());
    assert_eq!(released.work.next_fence, agent.work.next_fence + 1);
    assert!(released.work.lease.is_none());
    assert!(released.work.is_due(&rfc3339_at(h.now + started.elapsed())));
    assert!(released.has_no_runtime_effects());
    assert_eq!(h.backend.requests().await.len(), before);

    fixture.ready().await;
    let attempt = LifecycleAttempt::new(Phase::Execution, Some(&agent.id));
    let outcome = h
        .worker
        .run_scheduled_outcome(&agent.id, h.now + started.elapsed(), &attempt)
        .await
        .unwrap();
    assert_eq!(outcome, ScheduleOutcome::Completed);
    assert_eq!(h.stored(&agent.id).await.status, AgentStatus::Ready);
}

#[tokio::test(start_paused = true)]
async fn bootstrap_stopped_or_unclaimed_workspace_wait_does_not_request_rediscovery() {
    let readiness = Arc::new(tokio::sync::Notify::new());
    let fixture = BootstrapHarness::with_readiness(Some(readiness.clone())).await;
    let h = &fixture.harness;
    let agent = fixture.admit(None).await;
    let before = h.backend.requests().await.len();
    let claim = h
        .store
        .claim_agent_work(
            &agent.id,
            "other-worker",
            rfc3339_at(h.now),
            rfc3339_at(h.now + Duration::from_secs(3)),
        )
        .await
        .unwrap()
        .unwrap();
    let attempt = LifecycleAttempt::new(Phase::Execution, Some(&agent.id));
    assert_eq!(
        h.worker
            .run_scheduled_outcome(&agent.id, h.now, &attempt)
            .await
            .unwrap(),
        ScheduleOutcome::Idle
    );
    assert_eq!(h.stored(&agent.id).await, claim);

    let now = h.now + Duration::from_secs(3);
    let (result, ()) = tokio::join!(
        h.worker.run_scheduled_outcome(&agent.id, now, &attempt),
        async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let claimed = h.stored(&agent.id).await;
            h.store
                .schedule_agent_stop(AgentStopRequest {
                    target: AgentControlTarget::from(&claimed),
                    reason: AgentStopReason::Owner,
                    requested_at: rfc3339_at(now),
                })
                .await
                .unwrap();
            readiness.notify_waiters();
        }
    );
    assert_eq!(result.unwrap(), ScheduleOutcome::Completed);
    let stopped = h.stored(&agent.id).await;
    assert!(matches!(
        stopped.status,
        AgentStatus::Stopping | AgentStatus::Stopped
    ));
    assert_eq!(h.backend.requests().await.len(), before);
}
