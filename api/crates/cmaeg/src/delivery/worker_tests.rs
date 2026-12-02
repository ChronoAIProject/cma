use super::{
    super::{
        custom::CustomDelivery,
        event::{key, EventState},
        intents::{DeliveryCommand, DeliveryOutcome, ReplySource},
        pacing::Pacing,
        queue,
        relay_client::{RelayClient, RelayTransport},
        send::Sender,
        step::next_timer_at,
    },
    next_wake_at, run, EVENT_RETENTION,
};
use crate::{
    channels::resolver::ResolvedChannel,
    http::readiness::Readiness,
    ingress::launch::LaunchRequest,
    net::exchange::{HttpReply, TransportError},
    turns::{observer::NoopObserver, outcomes::TurnOutcome, TurnTracker},
    DeliveryConfig,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use cmaeg_core::{
    activity::{Activity, SourceKind},
    channel::{ChannelDefinition, Platform, Secret},
    ids::{ChannelId, IdempotencyKey},
    seal::{
        event_ref::activity_digest, ChannelPointer, EventRef, EventRefPayload, MasterKeyRing,
        ReplyAddress,
    },
};
use futures_util::future::BoxFuture;
use reqwest::{header::HeaderMap, StatusCode, Url};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    task::{Context, Poll, Wake, Waker},
    time::Duration,
};
use tokio::{sync::oneshot, time::Instant};

const FAR: i64 = 4_102_444_800;
const HOUR: Duration = Duration::from_secs(3600);

#[derive(Default)]
struct CountingWake(AtomicUsize);
impl Wake for CountingWake {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }
    fn wake_by_ref(self: &Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[derive(Clone, Debug)]
struct RecordedSend {
    at: Instant,
    message_id: String,
    text: String,
}

#[derive(Default)]
struct FakeTransport(Mutex<Vec<RecordedSend>>);
impl RelayTransport for FakeTransport {
    fn post(
        &self,
        _url: Url,
        _headers: HeaderMap,
        body: Vec<u8>,
        _timeout: Duration,
    ) -> BoxFuture<'_, Result<HttpReply, TransportError>> {
        let payload: Value = serde_json::from_slice(&body).unwrap();
        let n = {
            let mut sent = self.0.lock().unwrap();
            sent.push(RecordedSend {
                at: Instant::now(),
                message_id: payload["message_id"].as_str().unwrap().to_owned(),
                text: payload["reply"]["text"].as_str().unwrap().to_owned(),
            });
            sent.len()
        };
        let reply = format!(r#"{{"message_id":"out-{n}","platform_message_id":"p-{n}"}}"#);
        Box::pin(async move { Ok(HttpReply::new(StatusCode::OK, reply.into_bytes())) })
    }
}

struct Harness {
    sender: Arc<Sender>,
    transport: Arc<FakeTransport>,
    tx: Option<queue::Sender<DeliveryCommand>>,
    counter: Arc<CountingWake>,
    worker: Pin<Box<dyn Future<Output = ()>>>,
    started: Instant,
}
impl Harness {
    fn new(config: DeliveryConfig) -> Self {
        let transport = Arc::new(FakeTransport::default());
        let keys =
            Arc::new(MasterKeyRing::parse(&format!("1:{}", STANDARD.encode([7; 32]))).unwrap());
        let sender = Arc::new(Sender {
            custom: CustomDelivery::new("https://gateway.example".into(), Arc::default()),
            keys,
            relay: RelayClient::new("https://nyx.example", Duration::from_secs(5))
                .unwrap()
                .with_transport(transport.clone()),
            pacing: Pacing::default(),
            consumed: Mutex::default(),
            observer: Arc::new(NoopObserver),
        });
        let (tx, rx) = queue::channel(16, Arc::default());
        let tracker = TurnTracker::new(Readiness::initialized());
        let worker = Box::pin(run(rx, sender.clone(), config, tracker));
        Self {
            sender,
            transport,
            tx: Some(tx),
            counter: Arc::new(CountingWake::default()),
            worker,
            started: Instant::now(),
        }
    }
    fn with_heartbeat(secs: u64) -> Self {
        Self::new(DeliveryConfig {
            heartbeat: Duration::from_secs(secs),
            ..Default::default()
        })
    }
    fn wakes(&self) -> usize {
        self.counter.0.load(Ordering::SeqCst)
    }
    async fn send(&self, cmd: DeliveryCommand) {
        self.tx.as_ref().unwrap().send(cmd).await.unwrap();
    }
    async fn outcome(&self, turn: &Arc<LaunchRequest>, outcome: TurnOutcome) {
        self.outcome_at(turn, outcome, None).await;
    }
    async fn outcome_at(
        &self,
        turn: &Arc<LaunchRequest>,
        outcome: TurnOutcome,
        accepted_deadline: Option<std::time::Instant>,
    ) {
        self.send(DeliveryCommand::StreamOutcome {
            turn: turn.clone(),
            outcome,
            answer_response_id: None,
            accepted_deadline,
            recovery: None,
        })
        .await;
    }
    async fn drive(&mut self) -> Poll<()> {
        let waker = Waker::from(self.counter.clone());
        let mut cx = Context::from_waker(&waker);
        for _ in 0..32 {
            self.counter.0.store(0, Ordering::SeqCst);
            match self.worker.as_mut().poll(&mut cx) {
                Poll::Ready(()) => return Poll::Ready(()),
                Poll::Pending if self.wakes() == 0 => return Poll::Pending,
                Poll::Pending => tokio::task::yield_now().await,
            }
        }
        panic!("worker busy-looped without parking");
    }
    async fn idle(&mut self) {
        assert_eq!(self.drive().await, Poll::Pending);
    }
    async fn expect_quiet(&self, duration: Duration) {
        tokio::time::advance(duration).await;
        assert_eq!(self.wakes(), 0, "expected zero timer wakeups");
    }
    async fn expect_exact_wake(&mut self, after: Duration) {
        self.expect_quiet(after - Duration::from_millis(1)).await;
        tokio::time::advance(Duration::from_millis(1)).await;
        assert_eq!(self.wakes(), 1, "expected exact single timer wake");
        self.idle().await;
    }
    async fn close_and_finish(&mut self) {
        self.tx.take();
        assert_eq!(self.drive().await, Poll::Ready(()));
    }
    fn records(&self) -> Vec<RecordedSend> {
        self.transport.0.lock().unwrap().clone()
    }
    fn texts(&self) -> Vec<String> {
        self.records().into_iter().map(|r| r.text).collect()
    }
    fn turn(
        &self,
        channel: &Arc<ResolvedChannel>,
        event_id: &str,
        source: SourceKind,
        reply: ReplyAddress,
    ) -> (EventRefPayload, Arc<LaunchRequest>) {
        let mut activity: Activity = serde_json::from_str(include_str!(
            "../../../cmaeg-core/tests/fixtures/activity.json"
        ))
        .unwrap();
        activity.event_id = event_id.parse().unwrap();
        activity.source = source;
        let event = EventRefPayload {
            telegram_admission: None,
            v: 1,
            activity_sha256: Some(activity_digest(&activity)),
            channel_id: channel.id.clone(),
            record_id: channel.pointer.record_id.clone(),
            event_id: activity.event_id.clone(),
            partition_key: event_id.into(),
            conversation_id: "conv_00000000000000000000000000000001".parse().unwrap(),
            expires_at: FAR,
            reply,
            consumer: None,
            lineage: None,
        };
        let turn = Arc::new(LaunchRequest {
            timing: None,
            consumer: None,
            trace: tracing::Span::none(),
            channel: channel.clone(),
            idempotency_key: IdempotencyKey::from_event(&activity.event_id),
            conversation_id: event.conversation_id.clone(),
            event_ref: EventRef::seal(&event, &self.sender.keys).unwrap(),
            received_at: std::time::Instant::now(),
            activity,
        });
        (event, turn)
    }
    fn relay_turn(
        &self,
        channel: &Arc<ResolvedChannel>,
        event_id: &str,
        route_id: &str,
    ) -> (EventRefPayload, Arc<LaunchRequest>) {
        self.turn(
            channel,
            event_id,
            SourceKind::NyxidRelay {
                platform: Platform::Telegram,
                route_id: route_id.into(),
            },
            ReplyAddress::NyxidRelay {
                thread_reply: false,
                message_id: event_id.into(),
                route_id: route_id.into(),
                platform: Platform::Telegram,
                reply_token: Secret::new(format!("token-{event_id}")),
                reply_token_expires_at: FAR,
            },
        )
    }
}

fn channel(id: &str, edit: impl FnOnce(&mut Value)) -> Arc<ResolvedChannel> {
    let mut value: Value = serde_json::from_str(include_str!(
        "../../../cmaeg-core/tests/fixtures/channel.json"
    ))
    .unwrap();
    edit(&mut value);
    let mut definition: ChannelDefinition = serde_json::from_value(value).unwrap();
    crate::channels::definition::fixture::replace_default_credential(
        &mut definition,
        Some("provider-bearer"),
    );
    Arc::new(ResolvedChannel {
        id: ChannelId::new(id).unwrap(),
        pointer: ChannelPointer {
            v: 1,
            record_id: definition.record_id.clone(),
            record_url: "https://cma.example/api/v1/gateway/channel-records/record-1".into(),
        },
        definition,
        agent_key_hash: [0; 32],
        consumer_keys: Vec::new(),
        loaded_at: std::time::Instant::now(),
        version: 1,
    })
}

fn relay_channel(ack_after_ms: u32) -> Arc<ResolvedChannel> {
    channel("cmaeg1.ch.worker-test", |value| {
        value["sources"] = json!([{
            "type": "nyxid_relay", "issuer": "https://nyx.example",
            "jwks_url": "https://nyx.example/jwks", "key_id": "key-1",
            "route_ids": ["route-1", "route-2"], "platform": "telegram",
            "admission": {"type": "all"}
        }]);
        value["reply"]["ack_after_ms"] = ack_after_ms.into();
        value["secrets"]["channel_key"] = "channel-key".into();
    })
}

fn accepted() -> TurnOutcome {
    TurnOutcome::Accepted {
        response_id: "resp-1".into(),
        thread_reply: false,
    }
}

fn completed(text: &str) -> TurnOutcome {
    TurnOutcome::Completed {
        final_text: Some(text.into()),
    }
}

#[tokio::test(start_paused = true)]
async fn idle_worker_parks_without_timer_wakeups_and_exits_on_channel_close() {
    assert_eq!(
        next_wake_at(&HashMap::new(), &DeliveryConfig::default()),
        None
    );
    let mut h = Harness::new(DeliveryConfig::default());
    h.idle().await;
    h.expect_quiet(HOUR).await;
    h.tx.take();
    assert!(h.wakes() >= 1);
    assert_eq!(h.drive().await, Poll::Ready(()));
}

#[tokio::test(start_paused = true)]
async fn accepted_ack_heartbeats_capped_at_five_then_expires_in_one_wake_and_parks() {
    let mut h = Harness::with_heartbeat(10);
    let channel = relay_channel(1500);
    let (event, turn) = h.relay_turn(&channel, "msg-1", "route-1");

    // Stale ack_due with first_send_done == true and capped zero-duration heartbeat yield None.
    let mut state = EventState::new(channel.clone(), event);
    state.terminal_at = None;
    state.ack_due = Some(Instant::now());
    state.first_send_done = true;
    assert_eq!(next_timer_at(&state, &DeliveryConfig::default()), None);
    let zero_cfg = DeliveryConfig {
        heartbeat: Duration::ZERO,
        ..Default::default()
    };
    state.ack_sent = true;
    state.heartbeats = 5;
    assert_eq!(next_timer_at(&state, &zero_cfg), None);
    let map = HashMap::from([(key(channel.id.as_str(), "msg-1", None), state)]);
    assert_eq!(next_wake_at(&map, &zero_cfg), None);

    h.outcome(&turn, accepted()).await;
    h.idle().await;
    h.expect_exact_wake(Duration::from_millis(1500)).await;
    let first = &h.records()[0];
    assert_eq!(
        (first.text.as_str(), first.at - h.started),
        ("Working on it…", Duration::from_millis(1500))
    );

    for i in 1..=5_u64 {
        h.expect_exact_wake(Duration::from_secs(10)).await;
        let last = h.records().pop().unwrap();
        assert_eq!(last.text, "Still working…");
        assert_eq!(
            last.at - h.started,
            Duration::from_millis(1500 + i * 10_000)
        );
    }

    h.expect_quiet(HOUR).await;
    assert_eq!(h.records().len(), 6);
    h.outcome(&turn, completed("Done.")).await;
    h.idle().await;
    assert_eq!(h.records().len(), 7);
    assert_eq!(h.records()[6].text, "Done.");
    h.expect_exact_wake(EVENT_RETENTION).await;
    h.expect_quiet(HOUR).await;
    h.close_and_finish().await;
}

#[tokio::test(start_paused = true)]
async fn tool_reply_and_committed_message_suppress_timers_until_expiry() {
    let mut h = Harness::with_heartbeat(10);
    let channel = relay_channel(1000);
    let (event_a, turn_a) = h.relay_turn(&channel, "msg-tool", "route-1");
    let (_, turn_b) = h.relay_turn(&channel, "msg-fast", "route-2");

    // Ack fires, then Tool reply suppresses further heartbeats; Completed expires at 30s and parks.
    h.outcome(&turn_a, accepted()).await;
    h.idle().await;
    h.expect_exact_wake(Duration::from_millis(1000)).await;
    h.expect_quiet(Duration::from_secs(4)).await;
    let (receipt_tx, receipt_rx) = oneshot::channel();
    h.send(DeliveryCommand::Reply {
        trace: tracing::Span::none(),
        channel: channel.clone(),
        event: event_a,
        message: serde_json::from_value(json!({"text": "Tool answer."})).unwrap(),
        source: ReplySource::Tool,
        receipt: receipt_tx,
    })
    .await;
    h.idle().await;
    assert!(matches!(
        receipt_rx.await.unwrap().delivery,
        DeliveryOutcome::Confirmed { .. }
    ));
    h.expect_quiet(HOUR).await;

    h.outcome(&turn_a, completed("Suppressed.")).await;
    h.idle().await;
    assert_eq!(h.texts(), ["Working on it…", "Tool answer."]);
    h.expect_exact_wake(EVENT_RETENTION).await;
    h.expect_quiet(HOUR).await;

    // MessageCommitted before ack_after_ms clears ack_due and suppresses ack/heartbeats.
    h.outcome(&turn_b, accepted()).await;
    h.outcome(
        &turn_b,
        TurnOutcome::MessageCommitted {
            text: "Immediate.".into(),
        },
    )
    .await;
    h.idle().await;
    assert_eq!(h.texts(), ["Working on it…", "Tool answer.", "Immediate."]);
    h.expect_quiet(Duration::from_secs(60)).await;
    h.close_and_finish().await;
}

#[tokio::test(start_paused = true)]
async fn custom_accepted_deadline_expires_and_closed_channel_suppresses_timers_during_drain() {
    let mut h = Harness::new(DeliveryConfig::default());
    let custom = channel("cmaeg1.ch.worker-custom", |value| {
        value["reply"]["ack_after_ms"] = 0.into();
        value["reply"]["sinks"] = json!([]);
    });
    let (_, custom_turn) = h.turn(&custom, "custom-1", SourceKind::Custom, ReplyAddress::None);
    let relay = relay_channel(1000);
    let (_, relay_turn) = h.relay_turn(&relay, "relay-1", "route-1");

    let deadline = Instant::now().into_std() + Duration::from_secs(12);
    h.outcome_at(&custom_turn, accepted(), Some(deadline)).await;
    h.idle().await;
    h.expect_exact_wake(Duration::from_secs(12) + EVENT_RETENTION)
        .await;
    h.expect_quiet(HOUR).await;

    // Pending due timer is suppressed once channel closes while buffered commands still drain.
    h.outcome(&relay_turn, accepted()).await;
    h.idle().await;
    tokio::time::advance(Duration::from_millis(1000)).await;
    assert_eq!(h.wakes(), 1, "ack timer is now due");

    h.outcome(&relay_turn, completed("Drained.")).await;
    h.close_and_finish().await;
    assert_eq!(h.texts(), ["Drained."]);
}

#[tokio::test(start_paused = true)]
async fn multiple_due_events_in_one_shard_fire_promptly_without_starvation_or_spin() {
    let mut h = Harness::with_heartbeat(10);
    let channel = relay_channel(1000);
    let (_, turn_1) = h.relay_turn(&channel, "msg-a", "route-1");
    let (_, turn_2) = h.relay_turn(&channel, "msg-b", "route-2");

    h.outcome(&turn_1, accepted()).await;
    h.outcome(&turn_2, accepted()).await;
    h.idle().await;

    h.expect_exact_wake(Duration::from_millis(1000)).await;
    let records = h.records();
    assert_eq!(records.len(), 2);
    assert!(records
        .iter()
        .all(|r| r.text == "Working on it…" && r.at - h.started == Duration::from_millis(1000)));
    assert!(records.iter().any(|r| r.message_id == "msg-a"));
    assert!(records.iter().any(|r| r.message_id == "msg-b"));

    h.expect_exact_wake(Duration::from_secs(10)).await;
    let records = h.records();
    assert_eq!(records.len(), 4);
    assert!(records[2..]
        .iter()
        .all(|r| r.text == "Still working…" && r.at - h.started == Duration::from_millis(11_000)));

    // When both heartbeats are due, biased select processes a queued command before firing timers.
    tokio::time::advance(Duration::from_secs(10)).await;
    assert_eq!(h.wakes(), 1);
    h.outcome(&turn_1, completed("Done-a.")).await;
    h.idle().await;

    let records = h.records();
    assert_eq!(records.len(), 6);
    assert_eq!(
        (records[4].message_id.as_str(), records[4].text.as_str()),
        ("msg-a", "Done-a.")
    );
    assert_eq!(
        (records[5].message_id.as_str(), records[5].text.as_str()),
        ("msg-b", "Still working…")
    );
    h.expect_quiet(Duration::from_millis(9_999)).await;
    h.close_and_finish().await;
}
