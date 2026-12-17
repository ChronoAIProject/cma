use super::*;
use crate::delivery::{
    durable::DeliveryCoordinator, engine::DeliveryEngine, router::ShardedScheduler,
};
use tokio::sync::Notify;

#[derive(Default)]
struct HeldTransport {
    started: Notify,
    finish: Notify,
    calls: std::sync::atomic::AtomicUsize,
}
impl RelayTransport for HeldTransport {
    fn post(
        &self,
        _: Url,
        headers: HeaderMap,
        _: Vec<u8>,
        _: Duration,
    ) -> BoxFuture<'_, Result<HttpReply, TransportError>> {
        use std::sync::atomic::Ordering;
        assert!(!headers
            .values()
            .any(|value| value.as_bytes() == b"single-use-test-fixture"));
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.started.notify_one();
        Box::pin(async move {
            self.finish.notified().await;
            Ok(HttpReply::new(
                StatusCode::OK,
                br#"{"message_id":"out-1","platform_message_id":"p-1"}"#.to_vec(),
            ))
        })
    }
}

#[tokio::test]
async fn coordinator_waits_for_actual_engine_send_and_preserves_consumer_sharding() {
    use std::sync::atomic::Ordering;
    let (sender, _, mut channel, mut event) = setup();
    Arc::get_mut(&mut channel)
        .unwrap()
        .definition
        .secrets
        .channel_key = Some(Secret::new("durable-channel-fixture"));
    event.consumer = Some(cmaeg_core::ids::ConsumerId::parse("csm_0123456789ab").unwrap());
    let transport = Arc::new(HeldTransport::default());
    let relay = sender.relay.with_transport(transport.clone());
    let (tx, rx) = tokio::sync::mpsc::channel(1);
    let engine = DeliveryEngine::start(
        rx,
        sender.keys,
        relay,
        crate::DeliveryConfig::default(),
        crate::turns::TurnTracker::new(Default::default()),
        sender.custom,
    );
    let coordinator = DeliveryCoordinator::new(Arc::new(ShardedScheduler::new(tx)));
    let gate = Arc::new(RecordingGate::new(true));
    let mut pending = Box::pin(coordinator.reply(
        channel,
        event,
        message("confirmed answer".into()),
        gate.clone(),
    ));
    tokio::select! {
        _ = transport.started.notified() => {},
        _ = &mut pending => panic!("queue acceptance was mistaken for completed send"),
    }
    assert_eq!(transport.calls.load(Ordering::SeqCst), 1);
    transport.finish.notify_one();
    let receipt = pending.await;
    assert_eq!(
        receipt.delivery,
        DeliveryOutcome::Confirmed {
            platform_message_id: Some("p-1".into())
        }
    );
    assert!(gate.calls().contains(&"attempt"));
    assert!(gate.calls().contains(&"commit"));
    drop(coordinator);
    assert!(
        engine
            .drain(std::time::Instant::now() + Duration::from_secs(1))
            .await
    );
}

#[derive(Default)]
struct SideAndAnswer {
    side_started: Notify,
    release_side: Notify,
    bearers: Mutex<Vec<String>>,
}

impl RelayTransport for SideAndAnswer {
    fn post(
        &self,
        _: Url,
        headers: HeaderMap,
        body: Vec<u8>,
        _: Duration,
    ) -> BoxFuture<'_, Result<HttpReply, TransportError>> {
        let payload = String::from_utf8(body).unwrap();
        let side = payload.contains("side notice");
        let bearer = headers[reqwest::header::AUTHORIZATION].to_str().unwrap();
        self.bearers.lock().unwrap().push(bearer.into());
        Box::pin(async move {
            if side {
                self.side_started.notify_one();
                self.release_side.notified().await;
                return Err(TransportError::Unavailable);
            }
            Ok(HttpReply::new(
                StatusCode::OK,
                br#"{"message_id":"out-answer","platform_message_id":"p-answer"}"#.to_vec(),
            ))
        })
    }
}

#[tokio::test]
async fn event_side_message_pending_relay_send_leaves_live_answer_and_reply_token_available() {
    use crate::delivery::{
        gate::Ungated,
        intents::{DeliveryCommand, ReplySource},
        router::DeliverySink as _,
    };

    let (sender, _, mut channel, event) = setup();
    Arc::get_mut(&mut channel)
        .unwrap()
        .definition
        .secrets
        .channel_key = Some(Secret::new("side-channel-fixture"));
    let transport = Arc::new(SideAndAnswer::default());
    let relay = sender.relay.with_transport(transport.clone());
    let (tx, rx) = tokio::sync::mpsc::channel(2);
    let tracker = crate::turns::TurnTracker::new(Default::default());
    let engine = DeliveryEngine::start(
        rx,
        sender.keys,
        relay,
        crate::DeliveryConfig::default(),
        tracker,
        sender.custom,
    );
    let delivery = engine.side_messages_if(true).unwrap();
    let notice = message("side notice".into());
    let mut side = Box::pin(delivery.send(&channel, &event, &notice, &Ungated, "pending-notice"));
    tokio::select! {
        _ = transport.side_started.notified() => {},
        _ = &mut side => panic!("the pending side send settled before the transport ran"),
    }

    let scheduler = ShardedScheduler::new(tx);
    let (receipt, receive) = tokio::sync::oneshot::channel();
    scheduler
        .try_submit(DeliveryCommand::Reply {
            trace: tracing::Span::none(),
            channel: channel.clone(),
            event: event.clone(),
            message: message("ordinary answer".into()),
            source: ReplySource::Stream,
            receipt,
        })
        .unwrap();
    let answer = tokio::time::timeout(Duration::from_secs(2), receive)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(answer.delivery, DeliveryOutcome::Confirmed { .. }));
    transport.release_side.notify_one();
    assert!(matches!(
        side.await.delivery,
        DeliveryOutcome::Unknown { .. }
    ));

    assert_eq!(
        *transport.bearers.lock().unwrap(),
        [
            "Bearer side-channel-fixture",
            "Bearer single-use-test-fixture"
        ]
    );
    drop(scheduler);
    assert!(
        engine
            .drain(std::time::Instant::now() + Duration::from_secs(1))
            .await
    );
}

#[derive(Default)]
struct RecordedDeliveries(Mutex<Vec<crate::activity::ActivityDelivery>>);

impl crate::turns::observer::ActivityObserver for RecordedDeliveries {
    fn checkpoint<'a>(
        &'a self,
        _: &'a cmaeg_core::ids::RecordId,
        _: &'a cmaeg_core::ids::EventId,
        change: crate::activity::Change,
    ) -> BoxFuture<'a, ()> {
        if let Some(delivery) = change.delivery {
            self.0.lock().unwrap().push(delivery);
        }
        Box::pin(async {})
    }
}

async fn finish_turn(
    sender: &Sender,
    channel: Arc<ResolvedChannel>,
    event: EventRefPayload,
    failed: bool,
) {
    use crate::turns::outcomes::TurnOutcome;
    let mut state = super::super::event::EventState::new(channel, event);
    let outcome = if failed {
        TurnOutcome::Failed {
            code: "fixture".into(),
            message: "fixture".into(),
        }
    } else {
        TurnOutcome::Completed {
            final_text: Some("ordinary answer".into()),
        }
    };
    let config = crate::DeliveryConfig {
        failure_text: "ordinary failure".into(),
        ..Default::default()
    };
    super::super::step::outcome_event(&mut state, outcome, Some("response"), sender, &config).await;
}

#[derive(Default)]
struct SequenceRelay {
    unknown: bool,
    calls: Mutex<Vec<serde_json::Value>>,
}

impl RelayTransport for SequenceRelay {
    fn post(
        &self,
        _: Url,
        _: HeaderMap,
        body: Vec<u8>,
        _: Duration,
    ) -> BoxFuture<'_, Result<HttpReply, TransportError>> {
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let side = body["reply"]["text"].as_str().unwrap().contains("checking");
        self.calls.lock().unwrap().push(body);
        Box::pin(async move {
            if side && self.unknown {
                return Err(TransportError::Unavailable);
            }
            let id = if side { "progress" } else { "final" };
            Ok(HttpReply::new(
                StatusCode::OK,
                serde_json::to_vec(&json!({
                    "message_id": format!("out-{id}"), "platform_message_id": id
                }))
                .unwrap(),
            ))
        })
    }
}

#[tokio::test]
async fn relay_side_message_precedes_terminal_delivery_across_platforms() {
    use super::super::{gate::Ungated, side_messages::SideMessageDelivery};

    for platform in [
        Platform::Telegram,
        Platform::Lark,
        Platform::Feishu,
        Platform::Discord,
        Platform::Slack,
        Platform::Whatsapp,
    ] {
        for (unknown, failed) in [(false, false), (true, false), (true, true)] {
            let (mut sender, _, mut channel, mut event) = setup();
            let definition = &mut Arc::get_mut(&mut channel).unwrap().definition;
            definition.reply.auto_final = true;
            definition.secrets.channel_key = Some(Secret::new("side-channel-fixture"));
            if let ReplyAddress::NyxidRelay {
                platform: actual, ..
            } = &mut event.reply
            {
                *actual = platform;
            }
            let transport = Arc::new(SequenceRelay {
                unknown,
                ..Default::default()
            });
            sender.relay = sender.relay.with_transport(transport.clone());
            let observer = Arc::new(RecordedDeliveries::default());
            sender.observer = observer.clone();
            let delivery = SideMessageDelivery::new(&sender);
            let receipt = delivery
                .send(
                    &channel,
                    &event,
                    &message("checking".into()),
                    &Ungated,
                    "notice",
                )
                .await;
            assert_eq!(
                receipt.delivery.kind(),
                if unknown { "unknown" } else { "confirmed" }
            );
            finish_turn(&sender, channel, event, failed).await;

            let calls = transport.calls.lock().unwrap();
            assert_eq!(calls.len(), 2, "{platform:?}");
            assert_eq!(calls[0]["reply"]["text"], "Progress: checking");
            assert_eq!(
                calls[1]["reply"]["text"],
                if failed {
                    "ordinary failure"
                } else {
                    "ordinary answer"
                }
            );
            let facts = observer.0.lock().unwrap();
            assert_eq!(facts.len(), 2);
            assert_eq!(facts[0].step, "side_message");
            assert_eq!(facts[0].effect_id.as_deref(), Some("notice"));
            assert_eq!(
                facts[0].platform_message_id.as_deref(),
                (!unknown).then_some("progress")
            );
            assert!(facts[0].answer_response_id.is_none());
            assert_eq!(facts[1].step, if failed { "failure" } else { "answer" });
            assert_eq!(facts[1].platform_message_id.as_deref(), Some("final"));
            assert_eq!(
                facts[1].answer_response_id.as_deref(),
                (!failed).then_some("response")
            );
        }
    }
}

#[tokio::test]
async fn native_telegram_side_message_preserves_topic_and_allows_final_after_any_outcome() {
    use super::super::{gate::Ungated, side_messages::SideMessageDelivery, telegram_media_tests};
    use crate::telegram::media_fixture::{Answer, Fixture};

    for (first, outcome) in [
        (Answer::ok(), "confirmed"),
        (
            Answer::json(
                StatusCode::BAD_REQUEST,
                json!({"ok":false,"error_code":400}),
            ),
            "rejected",
        ),
        (
            Answer {
                broken: true,
                ..Answer::ok()
            },
            "unknown",
        ),
    ] {
        let platform = Fixture::new().await;
        platform.answer(first);
        platform.answer(Answer::json(
            StatusCode::OK,
            json!({
                "ok":true,"result":{"message_id":801,"chat":{"id":-42},"message_thread_id":7}
            }),
        ));
        let (mut sender, mut channel, event) = telegram_media_tests::setup(&platform);
        Arc::get_mut(&mut channel)
            .unwrap()
            .definition
            .reply
            .auto_final = true;
        let observer = Arc::new(RecordedDeliveries::default());
        sender.observer = observer.clone();
        let delivery = SideMessageDelivery::new(&sender);
        let receipt = delivery
            .send(
                &channel,
                &event,
                &message("checking".into()),
                &Ungated,
                "native-notice",
            )
            .await;
        assert_eq!(receipt.delivery.kind(), outcome);
        finish_turn(&sender, channel, event, false).await;

        let calls = platform.calls();
        assert_eq!(calls.len(), 2);
        for (call, text) in calls.iter().zip(["Progress: checking", "ordinary answer"]) {
            let body: serde_json::Value = serde_json::from_slice(&call.body).unwrap();
            assert_eq!(body["text"], text);
            assert_eq!(body["message_thread_id"], "7");
        }
        let facts = observer.0.lock().unwrap();
        assert_eq!(facts[0].step, "side_message");
        assert_eq!(facts[0].outcome, outcome);
        assert_eq!(
            facts[0].platform_message_id.as_deref(),
            (outcome == "confirmed").then_some("800")
        );
        assert_eq!(facts[1].step, "answer");
        assert_eq!(facts[1].platform_message_id.as_deref(), Some("801"));
    }
}
