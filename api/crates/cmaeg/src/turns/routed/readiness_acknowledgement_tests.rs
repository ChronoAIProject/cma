use super::*;
use crate::delivery::intents::ReplySource;

#[path = "readiness_acknowledgement_busy_tests.rs"]
mod busy;

const ACK_WINDOW_MS: u32 = 1500;

fn cold_provider(http: &HttpServer) {
    let mut memory = http.memory.lock().unwrap();
    memory.config.post_status = 429;
    memory.config.post_error_body = Some(
        json!({"error":{"type":"invalid_request_error","code":"conversation_not_ready"}})
            .to_string(),
    );
}

fn request(ack_after_ms: u32, relay: bool) -> crate::ingress::launch::LaunchRequest {
    request_for(ack_after_ms, relay, "event-1", None)
}

fn request_for(
    ack_after_ms: u32,
    relay: bool,
    event_id: &str,
    replacement_binding: Option<&str>,
) -> crate::ingress::launch::LaunchRequest {
    let mut activity = fixture::message("first message");
    activity.event_id = fixture::event_id(event_id);
    if relay {
        activity.source = serde_json::from_value(json!({
            "type":"nyxid_relay","platform":"telegram","route_id":fixture::ROUTE
        }))
        .unwrap();
    }
    let mut request = fixture::request(
        |channel| {
            if let Some(binding) = replacement_binding {
                channel["provider"]["binding_id"] = binding.into();
                channel["version"] = 2.into();
            }
            if relay {
                channel["sources"][1] =
                    crate::channels::routing_fixture::relay("telegram", fixture::ROUTE);
            }
            channel["routing"]["default_targets"] = json!(["default"]);
            channel["reply"]["ack_after_ms"] = ack_after_ms.into();
            channel["reply"]["sinks"] = json!([{"type":"source"}]);
        },
        activity,
    );
    if replacement_binding.is_some() {
        Arc::get_mut(&mut request.channel).unwrap().version = 2;
        fixture::rewrite_ref(&mut request, |event| {
            if let cmaeg_core::seal::ReplyAddress::Telegram { message_id, .. } = &mut event.reply {
                *message_id = "2".into();
            }
        });
    }
    request
}

#[tokio::test]
async fn cold_channel_acknowledgement_survives_restart_and_preserves_final_answer() {
    for relay in [false, true] {
        let setup = Setup::with_request(supported(), request(ACK_WINDOW_MS, relay)).await;
        let http = HttpServer::start().await;
        assert_cold_delivery(&setup, &http, relay, "agt_native").await;
    }
}

#[tokio::test]
async fn first_message_to_replacement_agent_gets_its_own_acknowledgement_and_answer() {
    let original = Setup::with_request(supported(), request(ACK_WINDOW_MS, false)).await;
    let http = HttpServer::start().await;
    assert_cold_delivery(&original, &http, false, "agt_native").await;

    let original_event = original.target().launch.event.clone();
    let original_target = original.target().id.clone();
    let original_binding = original.target().launch.provider.binding_id.clone();
    let replacement = Setup::with_server(
        supported(),
        request_for(ACK_WINDOW_MS, false, "event-2", Some("binding-replacement")),
        b"replacement-event",
        original.server,
    )
    .await;
    assert_ne!(replacement.target().id, original_target);
    assert_ne!(
        replacement.target().launch.provider.binding_id,
        original_binding
    );
    assert_eq!(
        replacement.target().launch.event.conversation_id,
        original_event.conversation_id
    );
    assert_ne!(
        replacement.target().launch.event.reply,
        original_event.reply
    );
    assert_cold_delivery(&replacement, &http, false, "agt_replacement").await;
}

async fn assert_cold_delivery(
    setup: &Setup,
    http: &HttpServer,
    receipt_uncertain: bool,
    native_agent: &str,
) {
    let prior_requests = http.seen().len();
    cold_provider(http);
    let (first, mut sends, work) = executor(setup, http);
    let (result, ()) = tokio::join!(first.execute(&work), async {
        let reply = tokio::time::timeout(
            Duration::from_millis(u64::from(ACK_WINDOW_MS)),
            command(&mut sends),
        )
        .await
        .expect("progress acknowledgement while the conversation waits");
        assert_eq!(reply.source, ReplySource::Acknowledgement);
        assert_eq!(reply.event, setup.target().launch.event);
        assert!(!reply.message.thread_reply);
        assert_eq!(
            reply.message.text.as_deref(),
            Some(DeliveryConfig::default().ack_text.as_str())
        );
        let _permit = reply.gate.attempt().await.expect("live send authority");
        assert!(reply.gate.commit());
        reply
            .receipt
            .send(receipt_for(if receipt_uncertain {
                DeliveryOutcome::Unknown {
                    reason: "transport_interrupted".into(),
                }
            } else {
                DeliveryOutcome::Confirmed {
                    platform_message_id: Some("progress".into()),
                }
            }))
            .unwrap();
    });
    assert!(matches!(result, Disposition::Retry(_)));
    assert!(matches!(stored(setup).await.phase, Phase::Prepared));
    drop(first);

    let (restarted, mut sends, work) = executor(setup, http);
    assert!(matches!(
        restarted.execute(&work).await,
        Disposition::Retry(_)
    ));
    assert!(
        sends.try_recv().is_err(),
        "restart must not resend progress"
    );

    {
        let mut memory = http.memory.lock().unwrap();
        memory.config.post_status = 200;
        memory.config.native_agent = native_agent.into();
        let mut replay = frames();
        for frame in &mut replay {
            if let Some(response) = frame.get_mut("response") {
                response["conversation"]["id"] = native_agent.into();
            }
        }
        memory.config.replay_frames = Some(replay);
    }
    setup.server.memory.clock.fetch_add(5, Ordering::SeqCst);
    let (result, ()) = tokio::join!(restarted.execute(&work), async {
        let reply = tokio::time::timeout(Duration::from_secs(2), command(&mut sends))
            .await
            .expect("automatic final answer");
        assert_eq!(reply.source, ReplySource::Stream);
        assert_eq!(reply.message.text.as_deref(), Some("hello world"));
        assert_eq!(reply.event, setup.target().launch.event);
        reply
            .receipt
            .send(receipt_for(DeliveryOutcome::Confirmed {
                platform_message_id: Some("answer".into()),
            }))
            .unwrap();
    });
    assert!(matches!(result, Disposition::Settled));
    assert!(matches!(
        restarted.execute(&work).await,
        Disposition::Settled
    ));
    assert!(sends.try_recv().is_err());
    let posts = http
        .seen()
        .into_iter()
        .skip(prior_requests)
        .filter(|entry| entry.method == "POST")
        .collect::<Vec<_>>();
    assert_eq!(posts.len(), 2);
    assert!(posts.iter().all(|entry| entry.body == posts[0].body
        && entry.idempotency.is_some()
        && entry.idempotency == posts[0].idempotency));
}

#[tokio::test]
async fn cold_channel_without_acknowledgement_opt_in_keeps_retrying() {
    let setup = Setup::with_request(supported(), request(0, true)).await;
    let http = HttpServer::start().await;
    cold_provider(&http);
    let (runner, mut sends, work) = executor(&setup, &http);
    let runner = runner.with_preparation_acknowledgement(true);
    assert!(matches!(runner.execute(&work).await, Disposition::Retry(_)));
    assert!(sends.try_recv().is_err());
}

#[tokio::test]
async fn ready_channel_sends_only_its_answer() {
    let setup = Setup::with_request(supported(), request(ACK_WINDOW_MS, true)).await;
    let http = HttpServer::start().await;
    http.memory.lock().unwrap().config.replay_frames = Some(frames());
    let (runner, mut sends, work) = executor(&setup, &http);
    let runner = runner.with_preparation_acknowledgement(true);
    let (result, ()) = tokio::join!(runner.execute(&work), async {
        let reply = tokio::time::timeout(
            Duration::from_millis(u64::from(ACK_WINDOW_MS)),
            command(&mut sends),
        )
        .await
        .expect("automatic final answer");
        assert_eq!(reply.source, ReplySource::Stream);
        reply
            .receipt
            .send(receipt_for(DeliveryOutcome::Confirmed {
                platform_message_id: Some("answer".into()),
            }))
            .unwrap();
    });
    assert!(matches!(result, Disposition::Settled));
    assert!(sends.try_recv().is_err());
}

#[tokio::test]
async fn slow_conversation_preparation_acknowledges_before_first_provider_post() {
    let setup = Setup::with_request(supported(), request(400, true)).await;
    let http = HttpServer::start().await;
    {
        let mut memory = http.memory.lock().unwrap();
        memory.config.conversation_delay = Duration::from_secs(3);
        memory.config.replay_frames = Some(frames());
        memory.config.mirror_replay_metadata = true;
    }
    let (runner, mut sends, work) = preparation_executor(&setup, &http);
    let (result, ()) = tokio::join!(runner.execute(&work), async {
        let reply = tokio::time::timeout(Duration::from_millis(1200), command(&mut sends))
            .await
            .expect("progress acknowledgement before the first provider POST");
        assert_eq!(reply.source, ReplySource::Acknowledgement);
        assert_eq!(
            reply.event,
            model::delivery_event(&setup.plan, setup.target())
        );
        let requests = http.seen();
        assert!(requests.iter().any(|request| request.method == "PUT"));
        assert!(requests.iter().all(|request| request.method != "POST"));
        let _permit = reply.gate.attempt().await.unwrap();
        assert!(reply.gate.commit());
        reply
            .receipt
            .send(receipt_for(DeliveryOutcome::Confirmed {
                platform_message_id: Some("progress".into()),
            }))
            .unwrap();

        let answer = tokio::time::timeout(Duration::from_secs(6), command(&mut sends))
            .await
            .expect("the prepared message receives its final answer");
        assert_eq!(answer.source, ReplySource::Stream);
        assert_eq!(
            answer.event,
            model::delivery_event(&setup.plan, setup.target())
        );
        assert_eq!(answer.message.text.as_deref(), Some("hello world"));
        answer
            .receipt
            .send(receipt_for(DeliveryOutcome::Confirmed {
                platform_message_id: Some("answer".into()),
            }))
            .unwrap();
    });
    assert!(matches!(result, Disposition::Settled));
    assert!(sends.try_recv().is_err());
    assert_eq!(
        http.seen()
            .iter()
            .filter(|request| request.method == "POST")
            .count(),
        1
    );
}

fn preparation_executor(
    setup: &Setup,
    http: &HttpServer,
) -> (
    RoutedTargetExecutor,
    mpsc::Receiver<DeliveryCommand>,
    WorkItem,
) {
    let providers = http.client(true, Duration::from_secs(10));
    let builder = Arc::new(ProductionFrozenTurnBuilder::new(
        providers.clone(),
        Arc::new(fixture::keys()),
    ));
    let port = Arc::new(HttpExecutionPort::new(
        providers,
        builder,
        setup.server.store(),
        setup.journal().clone(),
        setup.current.clone(),
    ));
    let (delivery, sends) = lane(setup);
    let runner = RoutedTargetExecutor::new(
        port,
        delivery,
        TurnTracker::new(Readiness::initialized()),
        &DeliveryConfig::default(),
    )
    .with_preparation_acknowledgement(true);
    let work = WorkItem {
        admitted: None,
        identity: setup.plan.identity.clone(),
        target_id: setup.target().id.clone(),
    };
    (runner, sends, work)
}

#[tokio::test]
async fn acknowledgement_that_never_reached_transport_can_recover_after_restart() {
    let setup = Setup::with_request(supported(), request(1500, true)).await;
    let http = HttpServer::start().await;
    cold_provider(&http);
    let (first, mut sends, work) = executor(&setup, &http);
    let first = first.with_preparation_acknowledgement(true);
    let mut execution = Box::pin(first.execute(&work));
    let reply = tokio::select! {
        reply = command(&mut sends) => reply,
        _ = &mut execution => panic!("execution settled before queuing the acknowledgement"),
    };
    assert_eq!(reply.source, ReplySource::Acknowledgement);
    assert!(!reply.gate.commit());
    // Interrupt both workers before the delivery worker can start a send.
    drop(execution);
    assert!(reply.gate.attempt().await.is_err());
    drop(reply);
    drop(first);
    assert_eq!(stored(&setup).await.phase, Phase::Prepared);
    setup.server.memory.clock.fetch_add(31, Ordering::SeqCst);

    let (restarted, mut sends, work) = executor(&setup, &http);
    let restarted = restarted.with_preparation_acknowledgement(true);
    let (result, ()) = tokio::join!(restarted.execute(&work), async {
        let reply = tokio::time::timeout(Duration::from_secs(2), command(&mut sends))
            .await
            .expect("restart recovers an acknowledgement that could not be sent");
        assert_eq!(reply.source, ReplySource::Acknowledgement);
        assert_eq!(
            reply.event,
            model::delivery_event(&setup.plan, setup.target())
        );
        let _permit = reply.gate.attempt().await.unwrap();
        assert!(reply.gate.commit());
        reply
            .receipt
            .send(receipt_for(DeliveryOutcome::Unknown {
                reason: "transport_interrupted".into(),
            }))
            .unwrap();
    });
    assert!(matches!(result, Disposition::Retry(_)));
    assert!(matches!(
        restarted.execute(&work).await,
        Disposition::Retry(_)
    ));
    assert!(sends.try_recv().is_err());

    {
        let mut memory = http.memory.lock().unwrap();
        memory.config.post_status = 200;
        memory.config.replay_frames = Some(frames());
    }
    setup.server.memory.clock.fetch_add(5, Ordering::SeqCst);
    let (result, ()) = tokio::join!(restarted.execute(&work), async {
        let reply = command(&mut sends).await;
        assert_eq!(reply.source, ReplySource::Stream);
        assert_eq!(
            reply.event,
            model::delivery_event(&setup.plan, setup.target())
        );
        assert_eq!(reply.message.text.as_deref(), Some("hello world"));
        reply
            .receipt
            .send(receipt_for(DeliveryOutcome::Confirmed {
                platform_message_id: Some("answer".into()),
            }))
            .unwrap();
    });
    assert!(matches!(result, Disposition::Settled));
    let posts: Vec<_> = http
        .seen()
        .into_iter()
        .filter(|request| request.method == "POST")
        .collect();
    assert_eq!(posts.len(), 3);
    assert!(posts[0].idempotency.is_some());
    assert!(posts
        .iter()
        .all(|post| post.body == posts[0].body && post.idempotency == posts[0].idempotency));
    assert!(sends.try_recv().is_err());
}

#[tokio::test]
async fn acknowledgement_can_be_retried_when_the_delivery_queue_refuses_it() {
    let setup = Setup::with_request(supported(), request(1500, true)).await;
    let http = HttpServer::start().await;
    cold_provider(&http);
    let (first, sends, work) = executor(&setup, &http);
    drop(sends);
    assert!(matches!(
        first
            .with_preparation_acknowledgement(true)
            .execute(&work)
            .await,
        Disposition::Retry(_)
    ));

    setup.server.memory.clock.fetch_add(5, Ordering::SeqCst);
    let (restarted, mut sends, work) = executor(&setup, &http);
    let restarted = restarted.with_preparation_acknowledgement(true);
    let (result, ()) = tokio::join!(restarted.execute(&work), async {
        let reply = tokio::time::timeout(Duration::from_secs(2), command(&mut sends))
            .await
            .expect("queue refusal leaves the original acknowledgement eligible");
        assert_eq!(reply.source, ReplySource::Acknowledgement);
        let _permit = reply.gate.attempt().await.unwrap();
        assert!(reply.gate.commit());
        reply
            .receipt
            .send(receipt_for(DeliveryOutcome::Confirmed {
                platform_message_id: Some("progress".into()),
            }))
            .unwrap();
    });
    assert!(matches!(result, Disposition::Retry(_)));
}
