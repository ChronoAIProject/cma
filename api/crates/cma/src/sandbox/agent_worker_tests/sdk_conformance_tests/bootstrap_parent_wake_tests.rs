use super::*;
use crate::sandbox::agent_worker_tests::startup_scheduling_tests::try_claim_memory_startup;
use layer2_core::sandbox::lifecycle::MajorOpKind;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn bootstrap_parent_readiness_wakes_current_lease_without_poll_delay() {
    for notified in [false, true] {
        publish_during_routed_claim(notified, false).await;
    }
}

#[tokio::test(start_paused = true)]
async fn bootstrap_parent_hint_does_not_grant_readiness_or_reset_the_wait_budget() {
    let readiness = Arc::new(tokio::sync::Notify::new());
    let fixture = BootstrapHarness::with_readiness(Some(readiness.clone())).await;
    let h = &fixture.harness;
    let agent = fixture.admit(None).await;
    let original = h
        .store
        .startup_lease_for_test(&agent.id)
        .expect("persisted startup lease");
    let before = h.backend.requests().await.len();
    let started = tokio::time::Instant::now();

    for _ in 0..10 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        readiness.notify_waiters();
        assert!(try_claim_memory_startup(h, &agent).await.is_none());
        let waiting = h.stored(&agent.id).await;
        assert_eq!(waiting.status, AgentStatus::Starting);
        assert_eq!(
            h.store.startup_lease_for_test(&agent.id).as_ref(),
            Some(&original)
        );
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn bootstrap_claim_does_not_reset_parent_backoff_and_observes_ready_publication() {
    publish_during_routed_claim(true, true).await;
}

async fn publish_during_routed_claim(notified: bool, check_backoff: bool) {
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use crate::sandbox::agent_worker_tests::first_message_contention_tests::scoped_startup::Fixture;
    use crate::sandbox::lifecycle_failure::{LifecycleAttempt, Phase};
    use mongodb::event::{command::CommandEvent, EventHandler};
    use mongodb::options::ClientOptions;
    use std::sync::atomic::AtomicBool;
    use tokio::sync::Notify;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    let arm = Arc::new(AtomicBool::new(false));
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    options.command_event_handler = Some(EventHandler::callback({
        let (arm, entered, release) = (arm.clone(), entered.clone(), release.clone());
        move |event| {
            if matches!(event, CommandEvent::Started(ref event) if event.command_name == "abortTransaction")
                && arm.swap(false, Ordering::SeqCst)
            {
                // The routed worker has registered its readiness waiter and
                // completed a real snapshot that could not claim the Agent.
                entered.notify_one();
                tokio::task::block_in_place(|| {
                    tokio::runtime::Handle::current().block_on(async {
                        tokio::time::timeout(Duration::from_secs(10), release.notified())
                            .await
                            .expect("publish the parent before returning the missed claim");
                    })
                });
            }
        }
    }));

    let fixture = Fixture::with_parent_wake(
        mongodb::Client::with_options(options).unwrap(),
        false,
        notified,
    )
    .await;
    let h = &fixture.harness;
    let admitted = fixture.admit("sdk-parent-wake", None).await;
    let _owner = fixture.authority(&admitted).await;
    let original = fixture.admitted_lease(&admitted.id).await;
    let before = h.backend.requests().await.len();
    let mut ready = h
        .store
        .get_workspace(&admitted.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let mut preparing = ready.clone();
    preparing.revision += 1;
    preparing.status = WorkspaceStatus::Preparing;
    preparing.resolved_commit = None;
    preparing.ready_at = None;
    h.store
        .save_workspace(ready.revision, preparing.clone())
        .await
        .unwrap();
    ready.revision = preparing.revision + 1;

    let parent_before = if check_backoff {
        let mut parent = h
            .store
            .get_sandbox(&admitted.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let expected = parent.revision;
        parent.revision += 1;
        parent.work.attempts = 4;
        parent.work.ready_at = rfc3339_at(h.now + Duration::from_secs(13));
        h.store
            .save_sandbox(expected, parent.clone())
            .await
            .unwrap();
        Some(parent)
    } else {
        None
    };

    let worker = h.worker.clone();
    let agent_id = admitted.id.clone();
    arm.store(true, Ordering::SeqCst);
    let claim = tokio::spawn(async move {
        let attempt = LifecycleAttempt::new(Phase::Execution, Some(&agent_id));
        worker
            .run_scheduled_outcome(&agent_id, SystemTime::now(), &attempt)
            .await
            .unwrap()
    });
    tokio::time::timeout(Duration::from_secs(10), entered.notified())
        .await
        .expect("the production worker must observe the unready parent");
    assert_eq!(fixture.admitted_lease(&admitted.id).await, original);
    assert_eq!(h.backend.requests().await.len(), before);
    if let Some(parent) = parent_before {
        assert_eq!(
            h.store.get_sandbox(&admitted.sandbox_id).await.unwrap(),
            Some(parent)
        );
    }

    // The store publishes WorkspaceReady before notifying registered workers.
    h.store
        .save_workspace(preparing.revision, ready.clone())
        .await
        .unwrap();
    let resumed_at = tokio::time::Instant::now();
    release.notify_one();
    let outcome = tokio::time::timeout(Duration::from_secs(3), claim)
        .await
        .expect("readiness retry must finish before the next discovery poll")
        .unwrap();
    if notified {
        assert_eq!(outcome, ScheduleOutcome::Completed);
        assert!(resumed_at.elapsed() < Duration::from_secs(3));
    } else {
        assert_eq!(outcome, ScheduleOutcome::Idle);
        assert_eq!(fixture.admitted_lease(&admitted.id).await, original);
        assert_eq!(h.backend.requests().await.len(), before);
        // A missed notification still recovers on the next discovery.
        assert_eq!(
            fixture.run_startup(&admitted.id).await,
            ScheduleOutcome::Completed
        );
    }
    let started = fixture.stored(&admitted.id).await;
    assert_eq!(started.status, AgentStatus::Ready);
    assert_eq!(started.id, admitted.id);
    let opens = h.backend.open_agent_complete_observations();
    let [open] = opens.as_slice() else {
        panic!("expected one receiver Open, observed {}", opens.len());
    };
    assert_eq!(
        open.request.request.rt_op_id,
        original
            .effect_keys(admitted.id.as_str())
            .supervisor_operation_key("open_agent_complete")
            .as_str()
    );
    assert_eq!(
        open.request.request.resources.base,
        ready.resolved_commit.unwrap()
    );
    fixture.database.drop().await.unwrap();
}
