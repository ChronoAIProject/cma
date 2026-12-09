use crate::delivery::{durable::receipt_for, intents::DeliveryOutcome};
use crate::turns::routed::{
    adapter_test_server::HttpServer,
    delivery_tests::{command, stored},
    executor_tests::executor,
    scheduler::{Disposition, TargetExecutor},
    test_support::*,
    *,
};
use std::{
    sync::{atomic::AtomicI64, atomic::Ordering, Arc},
    time::Duration,
};

fn configure(setup: &mut Setup, timeout: Duration) -> Journal {
    let config = crate::TurnConfig {
        turn_timeout: timeout,
        ..Default::default()
    };
    let mut journal = setup
        .journal()
        .clone()
        .with_turn_timeout(config.turn_timeout);
    let started = tokio::time::Instant::now();
    let initial = (journal.clock_ms)();
    journal.clock_ms = Arc::new(move || {
        initial.saturating_add(started.elapsed().as_millis().try_into().unwrap_or(i64::MAX))
    });
    setup.dispatcher = Dispatcher::new(
        setup.server.store(),
        journal.clone(),
        setup.current.clone(),
        setup.port.clone(),
    );
    journal
}

#[tokio::test]
async fn configured_turn_timeout_bounds_idle_replay_and_delivers_failure_once() {
    let mut setup = Setup::new(supported()).await;
    configure(&mut setup, Duration::from_millis(250));
    let http = HttpServer::start().await;
    {
        let mut memory = http.memory.lock().unwrap();
        memory.config.replay_idle = true;
        memory.config.replay_frames =
            Some(crate::turns::routed::executor_tests::frames()[..1].to_vec());
    }
    let (runner, mut replies, work) = executor(&setup, &http);
    let started = tokio::time::Instant::now();
    let (result, ()) = tokio::join!(runner.execute(&work), async {
        let reply = tokio::time::timeout(Duration::from_secs(3), command(&mut replies))
            .await
            .expect("configured deadline must produce a failure reply");
        assert_eq!(
            reply.message.text,
            Some(crate::DeliveryConfig::default().failure_text)
        );
        reply
            .receipt
            .send(receipt_for(DeliveryOutcome::Confirmed {
                platform_message_id: Some("timeout-notice".into()),
            }))
            .unwrap();
    });
    assert!(matches!(result, Disposition::Settled));
    assert!(started.elapsed() >= Duration::from_millis(240));
    assert!(started.elapsed() < Duration::from_secs(3));
    let timed_out = stored(&setup).await;
    assert!(timed_out.timed_out);
    assert!(timed_out.timeout_settled);
    assert!(matches!(timed_out.phase, Phase::Accepted { .. }));
    let requests = http.seen().len();
    assert!(matches!(runner.execute(&work).await, Disposition::Settled));
    assert_eq!(http.seen().len(), requests);
    assert!(replies.try_recv().is_err());
    assert_eq!(stored(&setup).await.deadline_ms, timed_out.deadline_ms);
}

#[tokio::test]
async fn retry_and_new_worker_cannot_restart_the_configured_turn_deadline() {
    let mut setup = Setup::new(supported()).await;
    let mut journal = configure(&mut setup, Duration::from_millis(250));
    let now = Arc::new(AtomicI64::new(fixture::NOW * 1000));
    let clock = now.clone();
    journal.clock_ms = Arc::new(move || clock.load(Ordering::SeqCst));
    let dispatcher = Dispatcher::new(
        setup.server.store(),
        journal,
        setup.current.clone(),
        setup.port.clone(),
    );
    for (offset, worker) in [(0, "first"), (100, "second")] {
        now.store(fixture::NOW * 1000 + offset, Ordering::SeqCst);
        *setup.port.next.lock().unwrap() = Some(StartResult::NotAcceptedWithCode {
            code: "conversation_not_ready".into(),
            retry_after: Some(Duration::from_millis(100)),
        });
        assert!(matches!(
            dispatcher.dispatch(&setup.plan.identity, &setup.target().id, worker).await.unwrap(),
            DispatchOutcome::Retry(delay) if delay == Duration::from_millis(100)
        ));
        assert_eq!(
            stored(&setup).await.deadline_ms,
            Some(fixture::NOW * 1000 + 250)
        );
    }
    now.store(fixture::NOW * 1000 + 251, Ordering::SeqCst);
    assert!(matches!(
        dispatcher
            .dispatch(&setup.plan.identity, &setup.target().id, "third")
            .await
            .unwrap(),
        DispatchOutcome::TimedOut
    ));
    assert!(stored(&setup).await.timed_out);
    assert_eq!(setup.port.starts.lock().unwrap().len(), 2);
    assert_eq!(setup.port.prepares.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn unqualified_refusal_stays_unknown_without_failure_after_deadline() {
    let mut setup = Setup::new(supported()).await;
    let mut journal = configure(&mut setup, Duration::from_millis(250));
    let now = Arc::new(AtomicI64::new(fixture::NOW * 1000));
    let clock = now.clone();
    journal.clock_ms = Arc::new(move || clock.load(Ordering::SeqCst));
    setup.dispatcher = Dispatcher::new(
        setup.server.store(),
        journal,
        setup.current.clone(),
        setup.port.clone(),
    );
    let http = HttpServer::start().await;
    http.memory.lock().unwrap().config.post_status = 403;
    let (runner, mut replies, work) = executor(&setup, &http);
    assert!(matches!(runner.execute(&work).await, Disposition::Settled));
    assert_eq!(stored(&setup).await.phase, Phase::Unknown);
    let requests = http.seen().len();
    now.store(fixture::NOW * 1000 + 251, Ordering::SeqCst);
    assert!(matches!(runner.execute(&work).await, Disposition::Settled));
    let retained = stored(&setup).await;
    assert!(retained.timed_out);
    assert!(!retained.timeout_settled);
    assert_eq!(retained.phase, Phase::Unknown);
    assert_eq!(http.seen().len(), requests);
    assert!(replies.try_recv().is_err());
}

#[tokio::test]
async fn a_failed_timeout_notice_keeps_custody_until_receipt_and_close_are_durable() {
    use crate::turns::routed::{
        delivery_tests::{accepted, lane},
        tool_reply_store::ReplyStore,
    };
    let setup = Setup::new(supported()).await;
    let mut lease = accepted(&setup).await;
    let (delivery, mut replies) = lane(&setup);
    let dispatcher = Dispatcher::new(
        setup.server.store(),
        setup.journal().clone(),
        setup.current.clone(),
        setup.port.clone(),
    )
    .with_readiness_acknowledgement(delivery.coordinator, "Working on it…", false)
    .with_failure_text("Deadline reached");
    let guard = crate::turns::routed::storage::identifier(&(
        "ordinary-route-reply-guard-v1",
        &setup.target().id,
    ));
    setup.server.fault(guard, false, true);
    assert!(dispatcher
        .timeout_replay(&setup.plan.identity, &setup.target().id, &mut lease)
        .await
        .is_err());
    let failed = stored(&setup).await;
    assert!(failed.timed_out);
    assert!(!failed.timeout_settled);
    assert!(replies.try_recv().is_err());
    setup.journal().release(&mut lease).await.unwrap();
    let (result, ()) = tokio::join!(
        dispatcher.dispatch(&setup.plan.identity, &setup.target().id, "recovered"),
        async {
            let reply = command(&mut replies).await;
            assert_eq!(reply.message.text.as_deref(), Some("Deadline reached"));
            let _permit = reply.gate.attempt().await.unwrap();
            assert!(reply.gate.commit());
            reply
                .receipt
                .send(receipt_for(DeliveryOutcome::Confirmed {
                    platform_message_id: Some("deadline-failure".into()),
                }))
                .unwrap();
        }
    );
    assert!(matches!(result.unwrap(), DispatchOutcome::TimedOut));
    assert!(stored(&setup).await.timeout_settled);
    assert!(
        ReplyStore(setup.journal().clone(), None)
            .load(&setup.plan, setup.target())
            .await
            .unwrap()
            .closed
    );
}

#[tokio::test]
async fn timeout_fences_a_queued_tool_and_refuses_new_tool_replies() {
    use crate::turns::routed::delivery_tests::{accepted, effect, lane};
    let setup = Setup::new(supported()).await;
    let caller = crate::auth::AgentCaller { key_hash: [9; 32] };
    {
        let mut current = setup.current.channel.lock().unwrap();
        Arc::get_mut(&mut current).unwrap().consumer_keys =
            vec![(setup.target().launch.consumer.clone(), [9; 32])];
    }
    let mut lease = accepted(&setup).await;
    let body = setup.journal().body(&lease).await.unwrap();
    let event = event(&body);
    let channel = setup.current.channel.lock().unwrap().clone();
    let (delivery, mut replies) = lane(&setup);
    let tools = delivery.tool_replies();
    let ReplayEffect::Reply(message) = effect() else {
        unreachable!()
    };
    let (result, ()) = tokio::join!(
        tools.reply(caller, &channel, &event, (*message).clone(), false),
        async {
            let reply = command(&mut replies).await;
            setup.journal().mark_timed_out(&mut lease).await.unwrap();
            let refusal = reply
                .gate
                .attempt()
                .await
                .err()
                .expect("timeout must fence queued tool");
            reply.receipt.send(receipt_for(refusal.outcome())).unwrap();
        }
    );
    assert!(!matches!(
        result.unwrap().unwrap().delivery,
        DeliveryOutcome::Confirmed { .. }
    ));
    assert!(tools
        .reply(caller, &channel, &event, *message, false)
        .await
        .is_err());
    assert!(replies.try_recv().is_err());
}

#[tokio::test]
async fn timeout_preserves_unsettled_custom_checkpoint_without_a_reply_guard() {
    use crate::turns::routed::{delivery_tests::accepted, tool_reply_store::ReplyStore};
    for status in [DeliveryStatus::Intent, DeliveryStatus::Unknown] {
        let request = fixture::request(
            |value| {
                fixture::targets(value);
                value["reply"]["sinks"] = serde_json::json!([{
                    "type":"result_webhook", "url":"https://receiver.example/result", "hmac_key_id":"result"
                }]);
                value["secrets"]["hmac_secrets"] =
                    serde_json::json!([["result", "fixture-webhook-signing"]]);
            },
            fixture::custom(None),
        );
        let setup = Setup::with_request(supported(), request).await;
        let mut lease = accepted(&setup).await;
        let mut state = lease.state.clone();
        state.delivery = Some(DeliveryCheckpoint {
            execution_attribution: None,
            trace_contract: false,
            response_id: "resp_1".into(),
            cursor: 0,
            frame_hash: "a".repeat(64),
            effect_hash: "b".repeat(64),
            terminal: true,
            status,
            custom: Some(CustomCheckpoint {
                local: None,
                webhooks: vec![WebhookLeg {
                    destination: cmaeg_engine::WebhookDestination {
                        url: "https://receiver.example/result".into(),
                        hmac_key_id: "result".into(),
                    },
                    status: WebhookStatus::Unknown,
                }],
            }),
        });
        setup.journal().commit(&mut lease, state).await.unwrap();
        let before = lease.state.delivery.clone();
        assert!(matches!(
            setup
                .dispatcher
                .timeout_replay(&setup.plan.identity, &setup.target().id, &mut lease,)
                .await
                .unwrap(),
            DispatchOutcome::TimedOut
        ));
        assert!(lease.state.timed_out);
        assert!(!lease.state.timeout_settled);
        assert!(lease.state.delivery == before);
        let replies = ReplyStore(setup.journal().clone(), None)
            .load(&setup.plan, setup.target())
            .await
            .unwrap();
        assert!(replies.automatic.is_none());
        assert!(!replies.closed);
        setup.journal().release(&mut lease).await.unwrap();
        assert!(!stored(&setup).await.timeout_settled);
    }
}

#[derive(Default)]
struct CompletionObserver(std::sync::Mutex<Vec<crate::activity::Change>>);
impl crate::turns::observer::ActivityObserver for CompletionObserver {
    fn checkpoint<'a>(
        &'a self,
        _record: &'a cmaeg_core::ids::RecordId,
        _event: &'a cmaeg_core::ids::EventId,
        change: crate::activity::Change,
    ) -> futures_util::future::BoxFuture<'a, ()> {
        Box::pin(async move {
            self.0.lock().unwrap().push(change);
        })
    }
}

#[tokio::test]
async fn timeout_after_confirmed_completion_cannot_change_result_or_emit_failure() {
    use crate::turns::routed::delivery_tests::{accepted, lane};
    for released in [false, true] {
        let setup = Setup::new(supported()).await;
        let mut lease = accepted(&setup).await;
        acknowledge_no_effect(&setup, &mut lease, "resp_1", 0, true).await;
        if released {
            assert!(setup
                .journal()
                .complete_for_executor(&mut lease, "resp_1")
                .await
                .unwrap());
        } else {
            setup
                .journal()
                .complete(&mut lease, "resp_1")
                .await
                .unwrap();
        }
        let observer = Arc::new(CompletionObserver::default());
        let journal = setup.journal().clone().with_observer(observer.clone());
        let (delivery, mut replies) = lane(&setup);
        let dispatcher = Dispatcher::new(
            setup.server.store(),
            journal.clone(),
            setup.current.clone(),
            setup.port.clone(),
        )
        .with_readiness_acknowledgement(delivery.coordinator, "Working on it…", false)
        .with_failure_text("Unexpected failure");
        let before = lease.state.clone();
        let writes = setup.server.memory.writes.load(Ordering::SeqCst);
        let starts = setup.port.starts.lock().unwrap().len();
        assert!(matches!(dispatcher.timeout_replay(
            &setup.plan.identity, &setup.target().id, &mut lease,
        ).await.unwrap(), DispatchOutcome::Terminal(Phase::Completed { response_id, durable_cursor: Some(0) })
            if response_id == "resp_1"));
        assert_eq!(lease.state, before);
        let persisted = stored(&setup).await;
        assert_eq!(persisted.phase, before.phase);
        assert!(!persisted.timed_out);
        assert!(!persisted.timeout_settled);
        assert_eq!(setup.server.memory.writes.load(Ordering::SeqCst), writes);
        assert_eq!(setup.port.starts.lock().unwrap().len(), starts);
        assert!(observer.0.lock().unwrap().is_empty());
        assert!(replies.try_recv().is_err());
        if !released {
            journal.release(&mut lease).await.unwrap();
        }
    }
}

#[tokio::test]
async fn timeout_after_proved_refusal_repairs_its_original_notice_without_relabeling() {
    use crate::turns::routed::delivery_tests::lane;
    let setup = Setup::new(supported()).await;
    let mut lease = setup.prepared().await;
    let refused = Phase::Refused {
        code: "provider_validation_refused".into(),
    };
    setup
        .journal()
        .transition(&mut lease, refused.clone())
        .await
        .unwrap();
    let observer = Arc::new(CompletionObserver::default());
    let journal = setup.journal().clone().with_observer(observer.clone());
    let (delivery, mut replies) = lane(&setup);
    let dispatcher = Dispatcher::new(
        setup.server.store(),
        journal,
        setup.current.clone(),
        setup.port.clone(),
    )
    .with_readiness_acknowledgement(delivery.coordinator, "Working on it…", false)
    .with_failure_text("Original refusal reply");
    let (result, ()) = tokio::join!(
        dispatcher.timeout_replay(&setup.plan.identity, &setup.target().id, &mut lease),
        async {
            let reply = command(&mut replies).await;
            assert_eq!(
                reply.message.text.as_deref(),
                Some("Original refusal reply")
            );
            let _permit = reply.gate.attempt().await.unwrap();
            assert!(reply.gate.commit());
            reply
                .receipt
                .send(receipt_for(DeliveryOutcome::Confirmed {
                    platform_message_id: Some("refusal-repaired".into()),
                }))
                .unwrap();
        }
    );
    assert!(matches!(result.unwrap(), DispatchOutcome::Terminal(phase) if phase == refused));
    dispatcher
        .timeout_replay(&setup.plan.identity, &setup.target().id, &mut lease)
        .await
        .unwrap();
    assert_eq!(lease.state.phase, refused);
    assert!(!lease.state.timed_out);
    assert!(!lease.state.timeout_settled);
    assert!(observer.0.lock().unwrap().is_empty());
    assert!(replies.try_recv().is_err());
    assert!(setup.port.starts.lock().unwrap().is_empty());
}
