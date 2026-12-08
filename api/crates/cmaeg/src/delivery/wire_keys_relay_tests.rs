use super::{
    custom::CustomDelivery,
    gate::recording::RecordingGate,
    intents::DeliveryOutcome,
    pacing::Pacing,
    relay_client::{RelayClient, RelayTransport},
    send::{SendContext, Sender},
    wire_keys::{self, WireContext},
};
use crate::{
    channels::{resolver::ResolvedChannel, routing_fixture},
    interactions::{self, InteractionStore},
    net::exchange::{HttpReply, TransportError},
    providers::{EventContextSnapshot, ProviderClient, ProviderRegistry},
    turns::observer::NoopObserver,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use cmaeg_core::{
    activity::{Activity, ActorKind, ConversationKind, SourceKind},
    channel::{Platform, Secret, Source},
    message::OutboundMessage,
    seal::{
        event_ref::activity_digest, ChannelPointer, EventRef, EventRefPayload, MasterKeyRing,
        ReplyAddress,
    },
};
use futures_util::future::BoxFuture;
use reqwest::{header::HeaderMap, StatusCode, Url};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};

struct RecordingRelay {
    calls: Mutex<Vec<(Url, HeaderMap, Value)>>,
    statuses: Mutex<VecDeque<StatusCode>>,
}
impl RecordingRelay {
    fn new(statuses: impl IntoIterator<Item = StatusCode>) -> Arc<Self> {
        Arc::new(Self {
            calls: Mutex::default(),
            statuses: Mutex::new(statuses.into_iter().collect()),
        })
    }
}
impl RelayTransport for RecordingRelay {
    fn post(
        &self,
        url: Url,
        headers: HeaderMap,
        body: Vec<u8>,
        _: Duration,
    ) -> BoxFuture<'_, Result<HttpReply, TransportError>> {
        self.calls
            .lock()
            .unwrap()
            .push((url, headers, serde_json::from_slice(&body).unwrap()));
        let status = self
            .statuses
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(StatusCode::OK);
        Box::pin(async move {
            let reply_body = if status == StatusCode::OK {
                br#"{"message_id":"out-1","platform_message_id":"p-1","upstream_message_id":"p-1","edited_at":"2023-11-14T22:13:20Z"}"#.to_vec()
            } else {
                Vec::new()
            };
            Ok(HttpReply::new(status, reply_body))
        })
    }
}

fn relay_activity(platform: Platform) -> Activity {
    let mut activity = crate::ingress::routing_plan::fixture::message("hi");
    activity.source = SourceKind::NyxidRelay {
        platform,
        route_id: "route-1".into(),
    };
    activity.actor.kind = ActorKind::Human;
    activity.actor.id = "15551234567".into();
    activity.conversation.kind = ConversationKind::Private;
    activity.conversation.id = "15551234567".into();
    activity.conversation.thread_id = None;
    activity.thread = None;
    activity
}

fn relay_channel(platform: Platform, verify_raw: bool) -> (Arc<ResolvedChannel>, EventRefPayload) {
    let activity = relay_activity(platform);
    let mut def = routing_fixture::definition(routing_fixture::routed());
    let Source::NyxidRelay {
        platform: current,
        route_ids,
        verify_raw_event,
        ..
    } = def
        .sources
        .iter_mut()
        .find(|s| matches!(s, Source::NyxidRelay { .. }))
        .expect("routed fixture has NyxidRelay source")
    else {
        unreachable!()
    };
    *current = platform;
    *route_ids = vec!["route-1".into()];
    *verify_raw_event = verify_raw;
    def.secrets.channel_key = Some(Secret::new("relay-channel-key"));
    let channel = Arc::new(ResolvedChannel {
        id: "cmaeg1.ch.relay-wire".parse().unwrap(),
        pointer: ChannelPointer {
            v: 1,
            record_id: def.record_id.clone(),
            record_url: "https://cma.example/record".into(),
        },
        definition: def,
        agent_key_hash: [0; 32],
        consumer_keys: vec![],
        loaded_at: std::time::Instant::now(),
        version: 1,
    });
    let event = EventRefPayload {
        telegram_admission: None,
        v: 1,
        activity_sha256: Some(activity_digest(&activity)),
        channel_id: channel.id.clone(),
        record_id: channel.pointer.record_id.clone(),
        event_id: activity.event_id.clone(),
        partition_key: "evt-relay-1".into(),
        conversation_id: "conv-relay-1".parse().unwrap(),
        expires_at: i64::MAX,
        reply: ReplyAddress::NyxidRelay {
            thread_reply: false,
            message_id: "in-msg-1".into(),
            route_id: "route-1".into(),
            platform,
            reply_token: Secret::new("reply-token-1"),
            reply_token_expires_at: i64::MAX,
        },
        consumer: None,
        lineage: None,
    };
    (channel, event)
}

fn wire_ctx<'a>(
    trace: &'a tracing::Span,
    channel: &'a Arc<ResolvedChannel>,
    gate: &'a RecordingGate,
    op: Option<&'a str>,
) -> SendContext<'a> {
    SendContext {
        trace,
        channel,
        first_send_done: false,
        gate,
        wire: op.map(|operation| WireContext {
            operation,
            event_time: Some(1_700_000_000),
        }),
    }
}

fn relay_client(io: Arc<RecordingRelay>) -> RelayClient {
    RelayClient::new("https://nyx.example", Duration::from_secs(5))
        .unwrap()
        .with_transport(io)
}

fn make_sender(relay: RelayClient, keys: Arc<MasterKeyRing>) -> Sender {
    Sender {
        custom: CustomDelivery::new("https://gateway.example".into(), Arc::default()),
        keys,
        relay,
        pacing: Pacing::default(),
        consumed: Mutex::default(),
        observer: Arc::new(NoopObserver),
    }
}

#[tokio::test(start_paused = true)]
async fn relay_fallback_complete_and_exclusions_enforce_exact_header_contract() {
    let trace = tracing::Span::none();
    let op = "op-relay-send";
    let keys = Arc::new(MasterKeyRing::parse(&format!("1:{}", STANDARD.encode([7; 32]))).unwrap());

    // 1. Fallback part loop (send.rs): multi-part + definite-429 retry reuses part-0 key.
    let io = RecordingRelay::new([
        StatusCode::TOO_MANY_REQUESTS,
        StatusCode::OK,
        StatusCode::OK,
    ]);
    let relay = relay_client(io.clone()).with_complete_replies(false);
    let sender = make_sender(relay, keys.clone());
    let (channel, event) = relay_channel(Platform::Telegram, false);
    let long: OutboundMessage = serde_json::from_value(
        json!({"text": format!("{} {}", "a".repeat(3800), "b".repeat(500))}),
    )
    .unwrap();
    let (receipt, _) = sender
        .reply(
            &wire_ctx(&trace, &channel, &RecordingGate::new(true), Some(op)),
            &event,
            &long,
        )
        .await;
    assert!(matches!(
        receipt.delivery,
        DeliveryOutcome::Confirmed { .. }
    ));
    let calls = io.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 3);
    assert_eq!(
        calls[0].1["idempotency-key"],
        wire_keys::relay_idempotency_key(op, 0)
    );
    assert_eq!(
        calls[1].1["idempotency-key"],
        wire_keys::relay_idempotency_key(op, 0),
        "definite-429 retry reuses exact part-0 header"
    );
    assert_eq!(
        calls[2].1["idempotency-key"],
        wire_keys::relay_idempotency_key(op, 1)
    );

    // 2. Complete path (text, commonmark, thread, media, template) + uncertain 500 stays non-retryable.
    let cases = [
        (
            Platform::Telegram,
            json!({"text":"complete"}),
            false,
            StatusCode::OK,
        ),
        (
            Platform::Telegram,
            json!({"text":"**md**"}),
            true,
            StatusCode::OK,
        ),
        (
            Platform::Telegram,
            json!({"text":"in thread","thread_reply":true}),
            false,
            StatusCode::OK,
        ),
        (
            Platform::Telegram,
            json!({"text":"doc","native_attachments":[{"kind":"file","source":{"type":"base64","data":"AQID"},"filename":"a.bin"}]}),
            false,
            StatusCode::OK,
        ),
        (
            Platform::Whatsapp,
            json!({"whatsapp_template":{"name":"tpl","language":{"code":"en_US"},"components":[]}}),
            false,
            StatusCode::OK,
        ),
        (
            Platform::Telegram,
            json!({"text":"uncertain"}),
            false,
            StatusCode::BAD_GATEWAY,
        ),
    ];
    for (platform, msg, commonmark, status) in cases {
        let io = RecordingRelay::new([status]);
        let relay = relay_client(io.clone())
            .with_complete_replies(true)
            .with_commonmark_relay(commonmark)
            .with_native_media(true)
            .with_whatsapp_templates(true);
        let sender = make_sender(relay, keys.clone());
        let (channel, mut event) = relay_channel(platform, false);
        if msg.get("thread_reply") == Some(&json!(true)) {
            if let ReplyAddress::NyxidRelay { thread_reply, .. } = &mut event.reply {
                *thread_reply = true;
            }
        }
        let msg: OutboundMessage = serde_json::from_value(msg).unwrap();
        let (receipt, _) = sender
            .reply(
                &wire_ctx(&trace, &channel, &RecordingGate::new(true), Some(op)),
                &event,
                &msg,
            )
            .await;
        let calls = io.calls.lock().unwrap();
        assert_eq!(
            calls.len(),
            1,
            "uncertain 500 must not retry even with header"
        );
        assert_eq!(
            calls[0].1["idempotency-key"],
            wire_keys::relay_idempotency_key(op, 0)
        );
        if status == StatusCode::BAD_GATEWAY {
            assert!(matches!(receipt.delivery, DeliveryOutcome::Unknown { .. }));
        } else {
            assert!(matches!(
                receipt.delivery,
                DeliveryOutcome::Confirmed { .. }
            ));
        }
    }

    // 3. Legacy wire=None on fallback and complete paths omit HTTP Idempotency-Key.
    for complete in [false, true] {
        let io_none = RecordingRelay::new([StatusCode::OK]);
        let relay = relay_client(io_none.clone()).with_complete_replies(complete);
        let sender = make_sender(relay, keys.clone());
        let (ch, ev) = relay_channel(Platform::Telegram, false);
        let (r, _) = sender
            .reply(
                &wire_ctx(&trace, &ch, &RecordingGate::new(true), None),
                &ev,
                &serde_json::from_value(json!({"text":"legacy"})).unwrap(),
            )
            .await;
        assert!(matches!(r.delivery, DeliveryOutcome::Confirmed { .. }));
        assert!(!io_none.calls.lock().unwrap()[0]
            .1
            .contains_key("idempotency-key"));
    }

    // 4. Mutation endpoints (edit, edit_text, edit_lark_card) and send_initiated omit HTTP Idempotency-Key.
    let io_excl = RecordingRelay::new([StatusCode::OK; 4]);
    let relay = relay_client(io_excl.clone());
    let secret = Secret::new("relay-channel-key");
    let dest = interactions::Destination {
        outbound_id: "out-1".into(),
        platform_id: "p-1".into(),
    };
    let _ = relay.edit(&secret, &dest, "edited", &json!({})).await;
    let _ = relay.edit_text(&secret, "p-1", "out-1", "edited").await;
    let _ = relay.edit_lark_card(&secret, &dest, &json!({})).await;
    let (prep, _) = relay
        .prepare_initiated(
            Platform::Lark,
            "route-1",
            "initiated-body-key",
            &serde_json::from_value(json!({"text":"hi"})).unwrap(),
        )
        .unwrap();
    let _ = relay.send_initiated(&secret, prep).await;
    let excl_calls = io_excl.calls.lock().unwrap();
    assert_eq!(excl_calls.len(), 4);
    for (i, (_, headers, body)) in excl_calls.iter().enumerate() {
        assert!(
            !headers.contains_key("idempotency-key"),
            "mutation/initiated call {i} must omit HTTP Idempotency-Key"
        );
        if i == 3 {
            assert_eq!(body["idempotency_key"], "initiated-body-key");
        }
    }
}

fn snapshot(
    channel: &ResolvedChannel,
    event: &EventRefPayload,
    platform: Platform,
    keys: &MasterKeyRing,
) -> EventContextSnapshot {
    EventContextSnapshot {
        schema_version: 1,
        channel_id: channel.id.clone(),
        event_ref: EventRef::seal(event, keys).unwrap(),
        conversation_id: event.conversation_id.clone(),
        activity: relay_activity(platform),
    }
}

#[tokio::test]
async fn relay_interactive_paths_enforce_exact_header_contract() {
    let trace = tracing::Span::none();
    let op = "op-relay-send";
    let keys = Arc::new(MasterKeyRing::parse(&format!("1:{}", STANDARD.encode([7; 32]))).unwrap());
    let server = crate::ingress::routing_store::test_server::Server::start_realtime().await;
    let reg = ProviderRegistry::parse(
        &json!([{"slug":"cma_codex","base_url":"http://127.0.0.1:1","kind":"responses_http",
        "paths":{"agent_card":"/.well-known/agent-card.json","binding":"/api/v1/cmaeg/bindings/{binding_id}",
        "conversation":"/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}","responses":"/api/v2/responses"},"max_inflight":8}])
        .to_string(),
    )
    .unwrap();
    let providers = Arc::new(
        ProviderClient::new(reg, Duration::from_secs(1), Duration::from_secs(2), 8).unwrap(),
    );
    let store = Arc::new(InteractionStore::new(
        server.records.clone(),
        keys.clone(),
        providers,
    ));
    let buttons: OutboundMessage = serde_json::from_value(json!({
        "text":"Choose",
        "blocks":[{"type":"buttons","id":"act","options":[{"id":"a","label":"A"},{"id":"b","label":"B"}]}]
    }))
    .unwrap();

    for keyed in [true, false] {
        let io = RecordingRelay::new([StatusCode::OK]);
        let relay = relay_client(io.clone()).with_interactions(store.clone());
        let sender = make_sender(relay, keys.clone());
        let (ch, ev) = relay_channel(Platform::Telegram, false);
        let ctx = snapshot(&ch, &ev, Platform::Telegram, &keys);
        let gate = RecordingGate::new(true);
        let (receipt, _) = sender
            .interactive_reply(
                &wire_ctx(&trace, &ch, &gate, keyed.then_some(op)),
                &ev,
                &buttons,
                Some(ctx),
            )
            .await;
        assert!(matches!(
            receipt.delivery,
            DeliveryOutcome::Confirmed { .. }
        ));
        let calls = io.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(
            calls[0]
                .1
                .get("idempotency-key")
                .and_then(|v| v.to_str().ok()),
            keyed
                .then(|| wire_keys::relay_idempotency_key(op, 0))
                .as_deref()
        );
    }

    let io_wa = RecordingRelay::new([
        StatusCode::TOO_MANY_REQUESTS,
        StatusCode::OK,
        StatusCode::BAD_GATEWAY,
        StatusCode::OK,
    ]);
    let relay = relay_client(io_wa.clone())
        .with_lark_cards(true)
        .with_whatsapp_interactions(true)
        .with_interactions(store.clone());
    let sender = make_sender(relay, keys.clone());
    let (wa_ch, wa_ev) = relay_channel(Platform::Whatsapp, true);
    let wa_ctx = snapshot(&wa_ch, &wa_ev, Platform::Whatsapp, &keys);
    let (g1, g2, g3) = (
        RecordingGate::new(true),
        RecordingGate::new(true),
        RecordingGate::new(true),
    );
    let (wa_ok, _) = sender
        .interactive_reply(
            &wire_ctx(&trace, &wa_ch, &g1, Some("op-wa-card")),
            &wa_ev,
            &buttons,
            Some(wa_ctx.clone()),
        )
        .await;
    assert!(matches!(wa_ok.delivery, DeliveryOutcome::Confirmed { .. }));
    let (wa_unk, _) = sender
        .interactive_reply(
            &wire_ctx(&trace, &wa_ch, &g2, Some("op-wa-uncertain")),
            &wa_ev,
            &buttons,
            Some(wa_ctx),
        )
        .await;
    assert!(matches!(wa_unk.delivery, DeliveryOutcome::Unknown { .. }));
    let (lk_ch, lk_ev) = relay_channel(Platform::Lark, false);
    let lk_ctx = snapshot(&lk_ch, &lk_ev, Platform::Lark, &keys);
    let (lk_ok, _) = sender
        .interactive_reply(
            &wire_ctx(&trace, &lk_ch, &g3, Some("op-lark-relay-card")),
            &lk_ev,
            &buttons,
            Some(lk_ctx),
        )
        .await;
    assert!(matches!(lk_ok.delivery, DeliveryOutcome::Confirmed { .. }));
    let calls = io_wa.calls.lock().unwrap();
    let expected = [
        wire_keys::relay_idempotency_key("op-wa-card", 0),
        wire_keys::relay_idempotency_key("op-wa-card", 0),
        wire_keys::relay_idempotency_key("op-wa-uncertain", 0),
        wire_keys::relay_idempotency_key("op-lark-relay-card", 0),
    ];
    let actual: Vec<_> = calls
        .iter()
        .map(|c| c.1["idempotency-key"].to_str().unwrap())
        .collect();
    assert_eq!(actual, expected);
}
