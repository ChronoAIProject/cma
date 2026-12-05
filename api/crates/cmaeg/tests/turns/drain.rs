use super::{fake_provider::FakeProviderConfig, support::Fixture};
use cmaeg::ingress::launch::{LaunchOutcome, TurnLauncher};
use std::time::{Duration, Instant};

#[tokio::test]
async fn drain_waits_for_consumers_refuses_new_launches_and_fails_readiness() {
    let gate = std::sync::Arc::new(tokio::sync::Semaphore::new(0));
    let mut fixture = Fixture::new(
        FakeProviderConfig {
            terminal_gate: Some(gate.clone()),
            ..Default::default()
        },
        Default::default(),
        4,
    )
    .await;
    assert!(matches!(
        fixture.runner.launch(fixture.request("first")).await,
        LaunchOutcome::Admitted { .. }
    ));
    fixture.cma.routed_phase(&fixture.keys, "accepted").await;
    fixture.tracker.start_draining();
    assert!(!fixture.readiness.report().ready);
    assert!(fixture.readiness.report().reasons.contains(&"draining"));
    fixture.runner.stop();
    tokio::task::yield_now().await;
    gate.add_permits(1);
    fixture.terminal().await.assert_completed();
    fixture.runner.stopped().await;
    assert!(
        matches!(fixture.runner.launch(fixture.request("second")).await, LaunchOutcome::Refused(problem) if problem.status == 503)
    );
    assert!(fixture.tracker.is_empty());
}

#[tokio::test]
async fn caller_cancellation_does_not_cancel_admitted_work() {
    let mut fixture = Fixture::new(
        FakeProviderConfig {
            terminal_delay: Duration::from_millis(150),
            ..Default::default()
        },
        Default::default(),
        4,
    )
    .await;
    let launcher = fixture.runner.clone();
    let request = fixture.request("cancelled-caller");
    let (admitted, received) = tokio::sync::oneshot::channel();
    let caller = tokio::spawn(async move {
        let outcome = launcher.launch(request).await;
        admitted.send(outcome).unwrap();
        std::future::pending::<()>().await;
    });
    assert!(matches!(
        received.await.unwrap(),
        LaunchOutcome::Admitted { .. }
    ));
    caller.abort();
    fixture.terminal().await.assert_completed();
    assert_eq!(fixture.fake.admitted().len(), 1);
}

#[tokio::test]
async fn drain_deadline_aborts_workers_and_duplicate_events_share_durable_work() {
    let mut fixture = Fixture::new(
        FakeProviderConfig {
            terminal_gate: Some(std::sync::Arc::new(tokio::sync::Semaphore::new(0))),
            ..Default::default()
        },
        Default::default(),
        4,
    )
    .await;
    fixture.runner = fixture.with_preparation(crate::routed_harness::RoutedTestConfig {
        schedule: cmaeg::turns::routed::scheduler::ScheduleConfig {
            drain_timeout: Duration::from_millis(10),
            ..Default::default()
        },
        ..Default::default()
    });
    let first = fixture.runner.launch(fixture.request("same")).await;
    let second = fixture.runner.launch(fixture.request("same")).await;
    let (
        LaunchOutcome::Admitted {
            admission_id: a, ..
        },
        LaunchOutcome::Admitted {
            admission_id: b, ..
        },
    ) = (first, second)
    else {
        panic!("both callers retain custody")
    };
    assert_eq!(a, b);
    fixture.cma.routed_phase(&fixture.keys, "accepted").await;
    fixture.runner.stop();
    fixture.runner.stopped().await;
    assert_eq!(fixture.fake.admitted().len(), 1);
    assert!(
        fixture
            .tracker
            .drain(Instant::now() + Duration::from_secs(1))
            .await
    );
    let state = fixture.cma.routed_phase(&fixture.keys, "accepted").await;
    assert_eq!(state["phase"]["response_id"], "resp_fake");
}
#[tokio::test]
async fn tool_reply_dedupe_is_bound_to_exact_reference_and_expiry() {
    let fixture = Fixture::new(Default::default(), Default::default(), 4).await;
    let request = fixture.request("event");
    let reference = request.event_ref.as_str();
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    fixture
        .tracker
        .record_tool_reply(reference, now + 10, now)
        .unwrap();
    assert!(fixture.tracker.has_tool_reply(reference, now + 9));
    assert!(!fixture
        .tracker
        .has_tool_reply(fixture.request("event").event_ref.as_str(), now + 9));
    assert!(!fixture.tracker.has_tool_reply(reference, now + 10));
    assert!(fixture
        .tracker
        .record_tool_reply(reference, now, now)
        .is_err());
    assert!(fixture
        .tracker
        .record_tool_reply(reference, now + 1801, now)
        .is_err());
    fixture.fake.close().await;
}
