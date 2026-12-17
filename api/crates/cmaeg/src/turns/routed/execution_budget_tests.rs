use super::{
    adapter_test_server::HttpServer,
    delivery_tests::{command, stored},
    executor_tests::executor,
    scheduler::{Disposition, TargetExecutor},
    test_support::*,
    *,
};
use crate::delivery::{durable::receipt_for, intents::DeliveryOutcome};
use std::{sync::Arc, time::Duration};

#[tokio::test]
async fn retry_after_exceeding_busy_budget_refuses_after_one_post_and_one_failure() {
    let mut setup = Setup::new(supported()).await;
    setup.dispatcher = Dispatcher::new(
        setup.server.store(),
        setup
            .journal()
            .clone()
            .with_busy_retry_max(Duration::from_secs(1)),
        setup.current.clone(),
        setup.port.clone(),
    );
    let http = HttpServer::start().await;
    {
        let mut memory = http.memory.lock().unwrap();
        memory.config.post_status = 429;
        memory.config.post_error_body = Some(
            r#"{"error":{"type":"invalid_request_error","code":"conversation_not_ready"}}"#.into(),
        );
        memory.config.post_error_retry_after = Some("30".into());
    }
    let (runner, mut replies, work) = executor(&setup, &http);
    let (result, ()) = tokio::join!(runner.execute(&work), async {
        let reply = tokio::time::timeout(Duration::from_secs(2), command(&mut replies))
            .await
            .expect("busy budget exhaustion must deliver a failure");
        assert_eq!(
            reply.message.text,
            Some(crate::DeliveryConfig::default().failure_text)
        );
        reply
            .receipt
            .send(receipt_for(DeliveryOutcome::Confirmed {
                platform_message_id: Some("busy-failure".into()),
            }))
            .unwrap();
    });
    assert!(matches!(result, Disposition::Settled));
    assert!(matches!(stored(&setup).await.phase, Phase::Refused { .. }));
    setup
        .server
        .memory
        .clock
        .fetch_add(5, std::sync::atomic::Ordering::SeqCst);
    let (restarted, mut later_replies, work) = executor(&setup, &http);
    assert!(matches!(
        restarted.execute(&work).await,
        Disposition::Settled
    ));
    assert_eq!(http.seen().iter().filter(|r| r.method == "POST").count(), 1);
    assert!(replies.try_recv().is_err());
    assert!(later_replies.try_recv().is_err());
}

#[tokio::test]
async fn queued_turn_times_out_from_receipt_before_any_provider_call() {
    let setup = Setup::new(supported()).await;
    let received_ms = fixture::NOW * 1000;
    let mut setup = setup.with_turn_timeout(Duration::from_millis(300));
    let mut journal = setup.journal().clone();
    journal.clock_ms = Arc::new(move || received_ms + 500);
    setup.dispatcher = Dispatcher::new(
        setup.server.store(),
        journal,
        setup.current.clone(),
        setup.port.clone(),
    );
    let http = HttpServer::start().await;
    let (runner, mut replies, work) = executor(&setup, &http);
    let (result, ()) = tokio::join!(runner.execute(&work), async {
        let reply = tokio::time::timeout(Duration::from_secs(2), command(&mut replies))
            .await
            .expect("queue residence must consume the turn timeout");
        assert_eq!(
            reply.message.text,
            Some(crate::DeliveryConfig::default().failure_text)
        );
        reply
            .receipt
            .send(receipt_for(DeliveryOutcome::Confirmed {
                platform_message_id: Some("queued-timeout".into()),
            }))
            .unwrap();
    });
    assert!(matches!(result, Disposition::Settled));
    let state = stored(&setup).await;
    assert!(state.timed_out && state.timeout_settled);
    assert!(http.seen().is_empty());
    assert_eq!(
        setup
            .port
            .prepares
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    assert!(matches!(runner.execute(&work).await, Disposition::Settled));
    assert!(replies.try_recv().is_err());
}

#[tokio::test]
async fn cumulative_busy_budget_survives_restarts_and_changed_configuration() {
    use std::sync::atomic::{AtomicI64, Ordering};
    for retry_after in [Some(Duration::from_secs(1)), None] {
        let setup = Setup::new(supported()).await;
        let delay = retry_after.unwrap_or(Duration::from_secs(5));
        let initial = fixture::NOW * 1000;
        let now = Arc::new(AtomicI64::new(initial));
        let mut journal = setup.journal().clone().with_busy_retry_max(delay * 2);
        let clock = now.clone();
        journal.clock_ms = Arc::new(move || clock.load(Ordering::SeqCst));
        for attempt in 0..3 {
            now.store(
                initial + attempt * delay.as_millis() as i64,
                Ordering::SeqCst,
            );
            *setup.port.next.lock().unwrap() = Some(StartResult::NotAcceptedWithCode {
                code: "conversation_not_ready".into(),
                retry_after,
            });
            let dispatcher = Dispatcher::new(
                setup.server.store(),
                journal.clone(),
                setup.current.clone(),
                setup.port.clone(),
            );
            let outcome = dispatcher
                .dispatch(&setup.plan.identity, &setup.target().id, "restarted")
                .await
                .unwrap();
            if attempt < 2 {
                assert!(matches!(outcome, DispatchOutcome::Retry(wait) if wait == delay));
            } else {
                assert!(matches!(
                    outcome,
                    DispatchOutcome::Terminal(Phase::Refused { .. })
                ));
            }
            assert_eq!(
                stored(&setup).await.busy_retry_deadline_ms,
                Some(initial + (delay * 2).as_millis() as i64)
            );
            journal = journal.with_busy_retry_max(Duration::from_secs(180));
        }
        assert_eq!(setup.port.starts.lock().unwrap().len(), 3);
        assert!(matches!(
            setup.dispatch().await.unwrap(),
            DispatchOutcome::Terminal(Phase::Refused { .. })
        ));
        assert_eq!(setup.port.starts.lock().unwrap().len(), 3);
    }
}

#[tokio::test]
async fn legacy_admission_without_milliseconds_uses_admission_seconds() {
    let setup = Setup::new(supported()).await;
    let mut legacy = serde_json::to_value(&setup.plan).unwrap();
    legacy.as_object_mut().unwrap().remove("received_at_ms");
    let plan = serde_json::from_value(legacy).unwrap();
    let mut journal = setup
        .journal()
        .clone()
        .with_turn_timeout(Duration::from_millis(300));
    journal.clock_ms = Arc::new(|| fixture::NOW * 1000 + 500);
    let lease = journal
        .claim(&plan, setup.target(), "legacy-worker")
        .await
        .unwrap();
    assert_eq!(lease.state.deadline_ms, Some(fixture::NOW * 1000 + 300));
    assert!(journal.execution_deadline(&lease).unwrap() <= tokio::time::Instant::now());
}

#[tokio::test]
async fn delayed_busy_retry_cannot_post_after_its_retained_budget() {
    let setup = Setup::new(supported()).await;
    let dispatcher = Dispatcher::new(
        setup.server.store(),
        setup
            .journal()
            .clone()
            .with_busy_retry_max(Duration::from_secs(1)),
        setup.current.clone(),
        setup.port.clone(),
    );
    *setup.port.next.lock().unwrap() = Some(StartResult::NotAcceptedWithCode {
        code: "conversation_not_ready".into(),
        retry_after: Some(Duration::from_secs(1)),
    });
    assert!(matches!(
        dispatcher
            .dispatch(&setup.plan.identity, &setup.target().id, "first")
            .await
            .unwrap(),
        DispatchOutcome::Retry(_)
    ));
    setup
        .server
        .memory
        .clock
        .fetch_add(2, std::sync::atomic::Ordering::SeqCst);
    assert!(matches!(
        dispatcher
            .dispatch(&setup.plan.identity, &setup.target().id, "late")
            .await
            .unwrap(),
        DispatchOutcome::Terminal(Phase::Refused { .. })
    ));
    assert_eq!(setup.port.starts.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn legacy_claim_deadlines_cannot_extend_unaccepted_work_past_ingress() {
    for (phase, retained_deadline) in [
        (Phase::Prepared, Some(900)),
        (Phase::Starting, Some(900)),
        (Phase::Unknown, Some(900)),
        (
            Phase::Accepted {
                response_id: "resp_legacy".into(),
                durable_cursor: None,
            },
            Some(900),
        ),
        (
            Phase::Accepted {
                response_id: "resp_legacy".into(),
                durable_cursor: None,
            },
            None,
        ),
        (
            Phase::Refused {
                code: "legacy_refusal".into(),
            },
            Some(900),
        ),
    ] {
        let setup = Setup::new(supported()).await;
        let _original = setup.prepared().await;
        setup.server.change(&setup.target().id, |state| {
            state["phase"] = serde_json::to_value(&phase).unwrap();
            state["deadline_ms"] =
                serde_json::to_value(retained_deadline.map(|offset| fixture::NOW * 1000 + offset))
                    .unwrap();
            state["ownership"]["until"] = fixture::NOW.into();
        });
        let mut plan = setup.plan.clone();
        plan.received_at_ms = None;
        let mut journal = setup
            .journal()
            .clone()
            .with_turn_timeout(Duration::from_millis(300));
        journal.clock_ms = Arc::new(|| fixture::NOW * 1000 + 500);
        let lease = journal
            .claim(&plan, setup.target(), "restarted")
            .await
            .unwrap();
        let retained = phase.terminal() || matches!(phase, Phase::Accepted { .. });
        assert_eq!(
            lease.state.deadline_ms,
            Some(
                fixture::NOW * 1000
                    + if retained {
                        retained_deadline.unwrap_or(800)
                    } else {
                        300
                    }
            )
        );
        assert!(setup.port.starts.lock().unwrap().is_empty());
    }
}
