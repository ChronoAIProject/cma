use super::*;
use crate::sandbox::agent_worker_tests::startup_scheduling_tests::try_claim_memory_startup;
use layer2_core::sandbox::lifecycle::MajorOpKind;

#[tokio::test(start_paused = true)]
async fn bootstrap_parent_readiness_wakes_current_lease_without_poll_delay() {
    for notified in [false, true] {
        let readiness = Arc::new(tokio::sync::Notify::new());
        let fixture = BootstrapHarness::with_readiness(Some(readiness.clone())).await;
        let h = &fixture.harness;
        let agent = fixture.admit(None).await;
        let before = h.backend.requests().await.len();

        assert!(try_claim_memory_startup(h, &agent).await.is_none());
        fixture.ready().await;
        if notified {
            readiness.notify_waiters();
        }
        let observed = tokio::time::Instant::now();
        let claim = try_claim_memory_startup(h, &agent).await.unwrap();
        assert_eq!(observed.elapsed(), Duration::ZERO);
        assert_eq!(claim.lease.op_kind, MajorOpKind::StartAgent);
        assert_eq!(claim.agent.id, agent.id);
        assert_eq!(
            claim.workspace.resolved_commit,
            fixture.ready_workspace.resolved_commit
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
    let original = agent.operation_lease().expect("admitted startup lease");
    let before = h.backend.requests().await.len();
    let started = tokio::time::Instant::now();

    for _ in 0..10 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        readiness.notify_waiters();
        assert!(try_claim_memory_startup(h, &agent).await.is_none());
        let waiting = h.stored(&agent.id).await;
        assert_eq!(waiting.status, AgentStatus::Starting);
        assert_eq!(waiting.operation_lease(), Some(original));
        assert_eq!(waiting.work.ready_at, agent.work.ready_at);
        assert!(waiting.has_no_runtime_effects());
    }
    assert_eq!(started.elapsed(), Duration::from_secs(1));
    assert_eq!(h.backend.requests().await.len(), before);
}

#[tokio::test(start_paused = true)]
async fn bootstrap_parent_hint_cannot_override_stop_during_wait() {
    let readiness = Arc::new(tokio::sync::Notify::new());
    let fixture = BootstrapHarness::with_readiness(Some(readiness.clone())).await;
    let h = &fixture.harness;
    let agent = fixture.admit(None).await;
    let before = h.backend.requests().await.len();
    assert!(try_claim_memory_startup(h, &agent).await.is_none());
    h.store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&agent),
            reason: AgentStopReason::Owner,
            requested_at: rfc3339_at(h.now),
        })
        .await
        .unwrap();
    fixture.ready().await;
    readiness.notify_waiters();
    assert!(try_claim_memory_startup(h, &agent).await.is_none());
    let stopped = h.stored(&agent.id).await;
    assert_eq!(
        stopped.operation_lease().map(|lease| lease.op_kind),
        Some(MajorOpKind::StopAgent)
    );
    assert!(stopped.has_no_runtime_effects());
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
    let claim = try_claim_memory_startup(h, &agent).await.unwrap();
    assert_eq!(started.elapsed(), Duration::ZERO);
    assert_eq!(claim.lease.op_kind, MajorOpKind::StartAgent);
    assert_eq!(claim.workspace.status, WorkspaceStatus::Ready);
    assert_eq!(claim.sandbox.status, SandboxStatus::Active);
    assert!(claim.agent.has_no_runtime_effects());
}

#[tokio::test(start_paused = true)]
async fn bootstrap_claim_does_not_reset_parent_backoff_and_observes_ready_publication() {
    let readiness = Arc::new(tokio::sync::Notify::new());
    let fixture = BootstrapHarness::with_readiness(Some(readiness.clone())).await;
    let h = &fixture.harness;
    let agent = fixture.admit(None).await;
    let before = h.backend.requests().await.len();

    for (attempts, delay) in [(3, 60), (4, 13)] {
        let mut parent = h
            .store
            .get_sandbox(&agent.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let expected = parent.revision;
        parent.work.attempts = attempts;
        parent.work.ready_at = rfc3339_at(h.now + Duration::from_secs(delay));
        parent.revision += 1;
        h.store
            .save_sandbox(expected, parent.clone())
            .await
            .unwrap();
        readiness.notify_waiters();
        assert!(try_claim_memory_startup(h, &agent).await.is_none());
        assert_eq!(h.stored(&agent.id).await, agent);
        assert_eq!(
            h.store.get_sandbox(&agent.sandbox_id).await.unwrap(),
            Some(parent)
        );
    }

    fixture.ready().await;
    readiness.notify_waiters();
    let claim = try_claim_memory_startup(h, &agent).await.unwrap();
    assert_eq!(claim.lease.op_kind, MajorOpKind::StartAgent);
    assert_eq!(h.backend.requests().await.len(), before);
}
