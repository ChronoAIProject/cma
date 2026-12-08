use super::{
    custom::CustomDelivery,
    destination::{DefaultDestination, WebhookDestination},
    gate::recording::RecordingGate,
    intents::DeliveryOutcome,
    local_stream::CustomStreamEffect,
    pacing::Pacing,
    relay_client::RelayClient,
    send::{SendContext, Sender},
    sync::SyncRegistry,
    webhook_client::{TransportError, WebhookClient, WebhookTransport},
    wire_keys::{self, WireContext},
};
use crate::{
    auth::webhook,
    channels::{resolver::ResolvedChannel, routing_fixture},
    turns::observer::NoopObserver,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use cmaeg_core::{
    channel::Secret,
    message::OutboundMessage,
    seal::{ChannelPointer, EventRefPayload, MasterKeyRing, ReplyAddress},
};
use futures_util::{future::BoxFuture, StreamExt};
use reqwest::{header::HeaderMap, Url};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Clone)]
struct CapturedWebhook {
    headers: HeaderMap,
    body: Vec<u8>,
}
#[derive(Default)]
struct RecordingWebhook {
    calls: Mutex<Vec<CapturedWebhook>>,
    statuses: Mutex<VecDeque<u16>>,
}
impl RecordingWebhook {
    fn with_statuses(statuses: impl IntoIterator<Item = u16>) -> Arc<Self> {
        Arc::new(Self {
            calls: Mutex::default(),
            statuses: Mutex::new(statuses.into_iter().collect()),
        })
    }
}
impl WebhookTransport for RecordingWebhook {
    fn resolve(&self, _: Url) -> BoxFuture<'_, Result<Vec<SocketAddr>, TransportError>> {
        Box::pin(async { Ok(vec!["8.8.8.8:443".parse().unwrap()]) })
    }
    fn post(
        &self,
        _: Url,
        _: Vec<SocketAddr>,
        headers: HeaderMap,
        body: Arc<Vec<u8>>,
    ) -> BoxFuture<'_, Result<u16, TransportError>> {
        let body = body.as_ref().clone();
        self.calls
            .lock()
            .unwrap()
            .push(CapturedWebhook { headers, body });
        let status = self.statuses.lock().unwrap().pop_front().unwrap_or(200);
        Box::pin(async move { Ok(status) })
    }
}

fn verify_canonical(call: &CapturedWebhook, secret: &Secret, expected_id: &str) {
    assert!(!call.headers.contains_key("idempotency-key"));
    let id = call.headers["webhook-id"].to_str().unwrap();
    let ts = call.headers["webhook-timestamp"].to_str().unwrap();
    assert_eq!(id, expected_id);
    assert!(ts.parse::<i64>().is_ok());
    assert_eq!(
        call.headers["webhook-signature"].to_str().unwrap(),
        webhook::signature(secret, id, ts, &call.body)
    );
    let parsed: Value = serde_json::from_slice(&call.body).unwrap();
    assert_eq!(parsed["id"], expected_id);
    assert_eq!(parsed["time"], "2023-11-14T22:13:20Z");
    assert_eq!(
        String::from_utf8(call.body.clone()).unwrap(),
        cmaeg_core::profile::canonical_json(parsed)
    );
}
fn hook(url: &str) -> Value {
    json!({"type":"result_webhook","url":url,"hmac_key_id":"result"})
}
fn rejected(reason: &str) -> DeliveryOutcome {
    DeliveryOutcome::Rejected {
        reason: reason.into(),
    }
}
fn webhook_channel(sinks: Value, secret: &str) -> Arc<ResolvedChannel> {
    let mut raw = routing_fixture::routed();
    raw["routing"]["default_reply"] = json!({"type":"sinks"});
    raw["reply"]["sinks"] = sinks;
    raw["secrets"]["hmac_secrets"] = json!([["result", secret]]);
    let definition = routing_fixture::definition(raw);
    Arc::new(ResolvedChannel {
        id: "cmaeg1.ch.webhook-wire".parse().unwrap(),
        pointer: ChannelPointer {
            v: 1,
            record_id: definition.record_id.clone(),
            record_url: "https://cma.example/record".into(),
        },
        definition,
        agent_key_hash: [0; 32],
        consumer_keys: vec![],
        loaded_at: std::time::Instant::now(),
        version: 1,
    })
}
fn base_event(channel: &ResolvedChannel) -> EventRefPayload {
    EventRefPayload {
        telegram_admission: None,
        v: 1,
        activity_sha256: None,
        channel_id: channel.id.clone(),
        record_id: channel.pointer.record_id.clone(),
        event_id: "evt-wire-1".parse().unwrap(),
        partition_key: "evt-wire-1".into(),
        conversation_id: "conv-wire-1".parse().unwrap(),
        expires_at: i64::MAX,
        reply: ReplyAddress::None,
        consumer: None,
        lineage: None,
    }
}
fn custom_delivery(io: Arc<RecordingWebhook>, waiters: Arc<SyncRegistry>) -> CustomDelivery {
    let mut custom = CustomDelivery::new("https://gateway.example".into(), waiters);
    custom.webhooks = WebhookClient::with_transport(io);
    custom
}
fn make_sender(io: Arc<RecordingWebhook>, waiters: Arc<SyncRegistry>) -> Sender {
    Sender {
        custom: custom_delivery(io, waiters),
        keys: Arc::new(MasterKeyRing::parse(&format!("1:{}", STANDARD.encode([7; 32]))).unwrap()),
        relay: RelayClient::new("https://nyx.example", Duration::from_secs(5)).unwrap(),
        pacing: Pacing::default(),
        consumed: Mutex::default(),
        observer: Arc::new(NoopObserver),
    }
}
fn send_ctx<'a>(
    trace: &'a tracing::Span,
    channel: &'a Arc<ResolvedChannel>,
    gate: &'a RecordingGate,
    wire: Option<WireContext<'a>>,
) -> SendContext<'a> {
    SendContext {
        trace,
        channel,
        first_send_done: true,
        gate,
        wire,
    }
}

#[tokio::test]
async fn default_webhooks_duplicate_urls_rotation_partial_drift_and_time_refusals() {
    let dup = "https://receiver.example/dup";
    let second = "https://receiver.example/second";
    let sinks = json!([{"type":"sync"}, hook(dup), hook(dup), hook(second)]);
    let (s1, s2) = (Secret::new("secret-v1"), Secret::new("secret-v2"));
    let (op, ts) = ("op-default-webhooks", 1_700_000_000_i64);
    let msg: OutboundMessage = serde_json::from_value(json!({"text":"canonical body"})).unwrap();
    let trace = tracing::Span::none();
    let keyed = Some(WireContext {
        operation: op,
        event_time: Some(ts),
    });

    // Two reconstructed senders (second with rotated secret) emit identical canonical bytes.
    let mut run_bytes = Vec::new();
    for (idx, secret) in [&s1, &s2].into_iter().enumerate() {
        let mut ch = webhook_channel(sinks.clone(), s1.as_str());
        let dest = DefaultDestination::capture(&ch).unwrap();
        if idx == 1 {
            Arc::get_mut(&mut ch)
                .unwrap()
                .definition
                .secrets
                .hmac_secrets[0]
                .1 = secret.clone();
            assert!(dest.authorized(&ch));
        }
        let (io, gate) = (
            Arc::new(RecordingWebhook::default()),
            RecordingGate::new(true),
        );
        let r = make_sender(io.clone(), Arc::default())
            .default_reply(
                &send_ctx(&trace, &ch, &gate, keyed),
                &base_event(&ch),
                &msg,
                &dest,
                op,
            )
            .await;
        assert!(matches!(r.delivery, DeliveryOutcome::Confirmed { .. }));
        let calls = io.calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 3);
        let ids: Vec<_> = [dup, dup, second]
            .into_iter()
            .enumerate()
            .map(|(ord, url)| {
                let id = wire_keys::custom_webhook_id(op, url, ord as u32);
                verify_canonical(&calls[ord], secret, &id);
                id
            })
            .collect();
        assert_ne!(ids[0], ids[1]);
        assert_ne!(ids[1], ids[2]);
        run_bytes.push(calls.into_iter().map(|c| c.body).collect::<Vec<_>>());
    }
    assert_eq!(run_bytes[0], run_bytes[1]);

    // Partial-sink outcome preserves partial_sink_delivery.
    let ch = webhook_channel(sinks, s1.as_str());
    let dest = DefaultDestination::capture(&ch).unwrap();
    let event = base_event(&ch);
    let gate = RecordingGate::new(true);
    let partial = make_sender(
        RecordingWebhook::with_statuses([200, 400, 200]),
        Arc::default(),
    )
    .default_reply(
        &send_ctx(&trace, &ch, &gate, keyed),
        &event,
        &msg,
        &dest,
        op,
    )
    .await;
    assert_eq!(
        partial.delivery,
        DeliveryOutcome::Unknown {
            reason: "partial_sink_delivery".into()
        }
    );

    // Reorder / remove / add sinks rejected before HTTP.
    for mutated in [
        json!([{"type":"sync"}, hook(second), hook(dup), hook(dup)]),
        json!([{"type":"sync"}, hook(dup)]),
        json!([{"type":"sync"}, hook(dup), hook(dup), hook(second), hook("https://receiver.example/extra")]),
    ] {
        let drifted = webhook_channel(mutated, s1.as_str());
        let (io, gate) = (
            Arc::new(RecordingWebhook::default()),
            RecordingGate::new(true),
        );
        let r = make_sender(io.clone(), Arc::default())
            .default_reply(
                &send_ctx(&trace, &drifted, &gate, keyed),
                &event,
                &msg,
                &dest,
                op,
            )
            .await;
        assert_eq!(r.delivery, rejected("default_destination_revoked"));
        assert!(io.calls.lock().unwrap().is_empty());
    }

    // Missing/invalid event_time refuse BEFORE HTTP; legacy wire=None succeeds without refusal.
    for (event_time, reason) in [
        (None, "webhook_event_time_missing"),
        (Some(i64::MAX), "webhook_event_time_invalid"),
    ] {
        let (io, gate) = (
            Arc::new(RecordingWebhook::default()),
            RecordingGate::new(true),
        );
        let w = Some(WireContext {
            operation: op,
            event_time,
        });
        let r = make_sender(io.clone(), Arc::default())
            .default_reply(&send_ctx(&trace, &ch, &gate, w), &event, &msg, &dest, op)
            .await;
        assert_eq!(r.delivery, rejected(reason));
        assert!(io.calls.lock().unwrap().is_empty());
    }
    let (io, gate) = (
        Arc::new(RecordingWebhook::default()),
        RecordingGate::new(true),
    );
    let r = make_sender(io.clone(), Arc::default())
        .default_reply(&send_ctx(&trace, &ch, &gate, None), &event, &msg, &dest, op)
        .await;
    assert!(matches!(r.delivery, DeliveryOutcome::Confirmed { .. }));
    assert_eq!(io.calls.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn sender_reply_custom_webhooks_and_sync_propagate_deterministic_wire_keys() {
    let secret = Secret::new("secret-custom-reply");
    let url = "https://receiver.example/custom";
    let channel = webhook_channel(
        json!([{"type":"sync"}, hook(url), hook(url)]),
        secret.as_str(),
    );
    let msg: OutboundMessage = serde_json::from_value(json!({"text":"custom reply"})).unwrap();
    let (op, ts, trace) = (
        "op-sender-reply-custom",
        1_700_000_000_i64,
        tracing::Span::none(),
    );

    // 1. Two reconstructed Senders emit identical deterministic webhook-id, canonical JSON,
    // fresh valid HMAC, AND still emit the Sync local frame.
    let mut runs = Vec::new();
    for _ in 0..2 {
        let waiters = Arc::new(SyncRegistry::default());
        let (wid, waiter) = waiters.register().unwrap();
        let mut event = base_event(&channel);
        event.reply = ReplyAddress::Sync {
            waiter: wid.clone(),
        };
        let io = Arc::new(RecordingWebhook::default());
        let gate = RecordingGate::new(true);
        let wire = Some(WireContext {
            operation: op,
            event_time: Some(ts),
        });
        let (r, _) = make_sender(io.clone(), waiters.clone())
            .reply(&send_ctx(&trace, &channel, &gate, wire), &event, &msg)
            .await;
        assert!(matches!(r.delivery, DeliveryOutcome::Confirmed { .. }));
        assert!(waiters.emit(&wid, "cmaeg.completed", &json!({"sentinel":true}), true));
        let frames: Vec<_> = waiter.stream().collect().await;
        assert_eq!(
            frames.len(),
            2,
            "Sync frame must emit alongside keyed webhooks"
        );
        let calls = io.calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 2);
        for (ord, call) in calls.iter().enumerate() {
            verify_canonical(
                call,
                &secret,
                &wire_keys::custom_webhook_id(op, url, ord as u32),
            );
        }
        assert_ne!(
            calls[0].headers["webhook-id"],
            calls[1].headers["webhook-id"]
        );
        runs.push(calls.into_iter().map(|c| c.body).collect::<Vec<_>>());
    }
    assert_eq!(runs[0], runs[1]);

    // 2. wire=None emits fresh random UUIDs across two runs.
    let mut legacy_ids = Vec::new();
    for _ in 0..2 {
        let io = Arc::new(RecordingWebhook::default());
        let gate = RecordingGate::new(true);
        let (r, _) = make_sender(io.clone(), Arc::default())
            .reply(
                &send_ctx(&trace, &channel, &gate, None),
                &base_event(&channel),
                &msg,
            )
            .await;
        assert!(matches!(r.delivery, DeliveryOutcome::Confirmed { .. }));
        legacy_ids.push(io.calls.lock().unwrap()[0].headers["webhook-id"].clone());
    }
    assert_ne!(legacy_ids[0], legacy_ids[1]);

    // 3. Missing/invalid event_time refuses BEFORE Sync commit/emit and BEFORE HTTP.
    for (event_time, reason) in [
        (None, "webhook_event_time_missing"),
        (Some(i64::MAX), "webhook_event_time_invalid"),
    ] {
        let waiters = Arc::new(SyncRegistry::default());
        let (wid, waiter) = waiters.register().unwrap();
        let mut event = base_event(&channel);
        event.reply = ReplyAddress::Sync {
            waiter: wid.clone(),
        };
        let io = Arc::new(RecordingWebhook::default());
        let gate = RecordingGate::new(true);
        let wire = Some(WireContext {
            operation: op,
            event_time,
        });
        let (r, _) = make_sender(io.clone(), waiters.clone())
            .reply(&send_ctx(&trace, &channel, &gate, wire), &event, &msg)
            .await;
        assert_eq!(r.delivery, rejected(reason));
        assert!(io.calls.lock().unwrap().is_empty());
        assert!(
            gate.calls().is_empty(),
            "no gate enter/commit/attempt on refusal"
        );
        assert!(waiters.emit(&wid, "cmaeg.completed", &json!({"sentinel":true}), true));
        let frames: Vec<_> = waiter.stream().collect().await;
        assert_eq!(frames.len(), 1, "no Sync frame emitted on refusal");
    }
}

#[tokio::test]
async fn frozen_custom_and_media_webhooks_emit_canonical_bytes_and_refuse_invalid_time() {
    let secret = Secret::new("secret-frozen");
    let url = "https://receiver.example/hook";
    let channel = webhook_channel(json!([hook(url)]), secret.as_str());
    let event = base_event(&channel);
    let dest = WebhookDestination {
        url: url.into(),
        hmac_key_id: "result".into(),
    };
    let effect = CustomStreamEffect::Completed {
        final_text: Some("done".into()),
    };
    let media_data = json!({"z": 2, "a": 1, "kind": "original"});

    let (mut frame_bodies, mut media_bodies) = (Vec::new(), Vec::new());
    for _ in 0..2 {
        let (io, gate) = (
            Arc::new(RecordingWebhook::default()),
            RecordingGate::new(true),
        );
        let custom = custom_delivery(io.clone(), Arc::default());
        let (ts, d, e) = (1_700_000_000, &dest, &event);
        let o1 = custom
            .send_webhook(&channel, e, &effect, d, &gate, ("op-frame", ts, 0))
            .await;
        let o2 = custom
            .send_media_webhook(
                &channel,
                e,
                media_data.clone(),
                d,
                &gate,
                ("op-media", ts, 1),
            )
            .await;
        assert!(matches!(o1, DeliveryOutcome::Confirmed { .. }));
        assert!(matches!(o2, DeliveryOutcome::Confirmed { .. }));
        let calls = io.calls.lock().unwrap().clone();
        verify_canonical(
            &calls[0],
            &secret,
            &wire_keys::custom_webhook_id("op-frame", url, 0),
        );
        verify_canonical(
            &calls[1],
            &secret,
            &wire_keys::custom_webhook_id("op-media", url, 1),
        );
        frame_bodies.push(calls[0].body.clone());
        media_bodies.push(calls[1].body.clone());
    }
    assert_eq!(frame_bodies[0], frame_bodies[1]);
    assert_eq!(media_bodies[0], media_bodies[1]);
    let media_str = String::from_utf8(media_bodies[0].clone()).unwrap();
    assert!(media_str.contains(r#""data":{"a":1,"kind":"original","z":2}"#));

    // Invalid event_time refused BEFORE HTTP on both paths.
    let (io, gate) = (
        Arc::new(RecordingWebhook::default()),
        RecordingGate::new(true),
    );
    let custom = custom_delivery(io.clone(), Arc::default());
    let (d, e) = (&dest, &event);
    for outcome in [
        custom
            .send_webhook(&channel, e, &effect, d, &gate, ("op-frame", i64::MAX, 0))
            .await,
        custom
            .send_media_webhook(&channel, e, media_data, d, &gate, ("op-media", i64::MIN, 0))
            .await,
    ] {
        assert_eq!(outcome, rejected("webhook_event_time_invalid"));
    }
    assert!(io.calls.lock().unwrap().is_empty());
}
