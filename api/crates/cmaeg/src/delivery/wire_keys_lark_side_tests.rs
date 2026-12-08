use super::{
    discord_tests::setup as discord_setup,
    engine::DeliveryEngine,
    gate::{recording::RecordingGate, Ungated},
    intents::DeliveryOutcome,
    pacing::Pacing,
    relay_client::{RelayClient, RelayTransport},
    send::{SendContext, Sender},
    wire_keys::{self, WireContext},
};
use crate::{
    discord::rest_fixture::Fixture as DiscordFixture,
    ingress::routing_plan::fixture as routed,
    interactions::native_lark::fixture::{now, outbound as lark_outbound, Fixture as LarkFixture},
    native_lark::{
        self, message as lark_message,
        outbound::tests::fixture::{
            attachment as lark_attachment, confirmed, uploaded, Api as LarkApi,
        },
        receipts::Store as LarkReceiptStore,
        test_support as lark_support,
    },
    net::exchange::{HttpReply, TransportError},
    turns::observer::NoopObserver,
};
use axum::http::StatusCode;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use cmaeg_core::{
    channel::{LarkRegion, Platform, Secret, Source},
    message::OutboundMessage,
    seal::{MasterKeyRing, ReplyAddress},
};
use futures_util::future::BoxFuture;
use reqwest::{header::HeaderMap, Method, Url};
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

fn wire_ctx<'a>(
    trace: &'a tracing::Span,
    channel: &'a Arc<crate::channels::resolver::ResolvedChannel>,
    gate: &'a RecordingGate,
    operation: Option<&'a str>,
) -> SendContext<'a> {
    SendContext {
        trace,
        channel,
        first_send_done: false,
        gate,
        wire: operation.map(|operation| WireContext {
            operation,
            event_time: Some(1_700_000_000),
        }),
    }
}

struct CapturingLark {
    calls: Mutex<Vec<(Method, Url, Value)>>,
    anchor: Value,
    sent: Value,
    fail_post: bool,
}
impl native_lark::Transport for CapturingLark {
    fn exchange(
        &self,
        method: Method,
        url: Url,
        _: HeaderMap,
        body: Vec<u8>,
    ) -> BoxFuture<'_, Result<HttpReply, TransportError>> {
        let parsed = serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);
        self.calls
            .lock()
            .unwrap()
            .push((method.clone(), url.clone(), parsed));
        let data = if url.path().contains("tenant_access_token") {
            json!({"code":0,"tenant_access_token":"fixture-lark-access-token","expire":3600})
        } else if url.path().ends_with("/bot/v3/info") {
            json!({"code":0,"bot":{"open_id":"ou_native_bot"}})
        } else if method == Method::GET {
            json!({"code":0,"data":{"items":[self.anchor.clone()]}})
        } else if self.fail_post {
            return Box::pin(async { Err(TransportError::Unavailable) });
        } else {
            json!({"code":0,"data":self.sent.clone()})
        };
        Box::pin(async move {
            Ok(HttpReply::new(
                StatusCode::OK,
                serde_json::to_vec(&data).unwrap(),
            ))
        })
    }
}

fn lark_sender(f: &LarkFixture, io: Arc<dyn native_lark::Transport>) -> Sender {
    let keys = Arc::new(routed::keys());
    let relay = RelayClient::new("https://nyx.example", Duration::from_secs(5))
        .unwrap()
        .with_native_lark(
            native_lark::Client::production()
                .unwrap()
                .with_transport(io),
            Arc::new(LarkReceiptStore::new(
                f.server.records.clone(),
                keys.clone(),
            )),
        )
        .with_native_lark_controls(true, true)
        .with_native_lark_sticker_replies(true)
        .with_native_lark_thread_start_readiness(true)
        .with_interactions(f.store.clone());
    Sender {
        custom: super::custom::CustomDelivery::new(
            "https://gateway.example".into(),
            Arc::default(),
        ),
        keys,
        relay,
        pacing: Pacing::default(),
        consumed: Mutex::default(),
        observer: Arc::new(NoopObserver),
    }
}

fn lark_post_bodies(io: &CapturingLark) -> Vec<Value> {
    io.calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(m, u, _)| *m == Method::POST && u.path().starts_with("/open-apis/im/v1/messages"))
        .map(|(_, _, body)| body.clone())
        .collect()
}

#[tokio::test]
async fn native_lark_upload_expansion_preserves_fixed_logical_ordinals_and_fail_closed() {
    let op = "op-lark-mixed-media";
    let mut mixed: OutboundMessage = serde_json::from_value(json!({"text":"first part"})).unwrap();
    mixed.native_attachments = vec![
        lark_attachment("image/png"),
        lark_attachment("application/pdf"),
    ];
    let mut runs = Vec::new();
    for keyed in [true, true, false] {
        let io = LarkApi::new(vec![
            confirmed("om_text", false),
            uploaded(true),
            confirmed("om_img", false),
            uploaded(false),
            confirmed("om_pdf", false),
        ]);
        let f = LarkFixture::new(false, false, LarkRegion::Feishu).await;
        let sender = lark_sender(&f, io.clone());
        let gate = RecordingGate::new(true);
        let trace = tracing::Span::none();
        let (receipt, _) = sender
            .reply(
                &wire_ctx(&trace, &f.channel, &gate, keyed.then_some(op)),
                &f.event,
                &mixed,
            )
            .await;
        assert!(matches!(
            receipt.delivery,
            DeliveryOutcome::Confirmed { .. }
        ));
        let writes = io.writes.lock().unwrap();
        assert_eq!(
            writes.len(),
            5,
            "text + upload0 + media0 + upload1 + media1"
        );
        let msg_bodies: Vec<Value> = [0, 2, 4]
            .into_iter()
            .map(|i| serde_json::from_slice(&writes[i].2).unwrap())
            .collect();
        if keyed {
            for (ordinal, body) in msg_bodies.iter().enumerate() {
                assert_eq!(body["uuid"], wire_keys::lark_uuid(op, ordinal as u32));
            }
            runs.push(msg_bodies);
        } else {
            for body in &msg_bodies {
                assert!(body.get("uuid").is_none());
            }
        }
    }
    assert_eq!(runs[0], runs[1]);

    // Uncertain media send after upload stays strictly fail-closed (no retry / no re-upload).
    let io = LarkApi::new(vec![uploaded(true), Err(TransportError::Unavailable)]);
    let f = LarkFixture::new(false, false, LarkRegion::Feishu).await;
    let sender = lark_sender(&f, io.clone());
    let mut img_only: OutboundMessage = serde_json::from_value(json!({})).unwrap();
    img_only.native_attachments = vec![lark_attachment("image/png")];
    let gate = RecordingGate::new(true);
    let trace = tracing::Span::none();
    let (receipt, _) = sender
        .reply(
            &wire_ctx(&trace, &f.channel, &gate, Some("op-lark-uncertain-media")),
            &f.event,
            &img_only,
        )
        .await;
    assert!(matches!(receipt.delivery, DeliveryOutcome::Unknown { .. }));
    assert_eq!(
        io.writes.lock().unwrap().len(),
        2,
        "1 upload + 1 send, no retry"
    );
}

#[tokio::test]
async fn native_lark_card_sticker_and_thread_start_carry_part_zero_uuid_or_omit_when_none() {
    let trace = tracing::Span::none();

    // Card (keyed + uncertain fail-closed).
    let f = LarkFixture::new(false, true, LarkRegion::Lark).await;
    for fail_post in [false, true] {
        let io = Arc::new(CapturingLark {
            calls: Mutex::default(),
            anchor: Value::Null,
            sent: json!({"message_id":"om_card","chat_id":"oc_native_chat","thread_id":"omt_original"}),
            fail_post,
        });
        let sender = lark_sender(&f, io.clone());
        let gate = RecordingGate::new(true);
        let (receipt, _) = sender
            .reply(
                &wire_ctx(&trace, &f.channel, &gate, Some("op-lark-card")),
                &f.event,
                &lark_outbound(false),
            )
            .await;
        let posts = lark_post_bodies(&io);
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0]["uuid"], wire_keys::lark_uuid("op-lark-card", 0));
        if fail_post {
            assert!(matches!(receipt.delivery, DeliveryOutcome::Unknown { .. }));
        } else {
            assert!(matches!(
                receipt.delivery,
                DeliveryOutcome::Confirmed { .. }
            ));
        }
    }

    // Received sticker (keyed + None).
    let mut f = LarkFixture::new(false, false, LarkRegion::Lark).await;
    let Source::NativeLark(source) = &f.channel.definition.sources[0] else {
        panic!()
    };
    let mut raw = lark_support::text("om_sticker", "", now());
    raw["event"]["message"]["message_type"] = "sticker".into();
    raw["event"]["message"]["content"] = json!({"file_key":"retained-sticker-key"})
        .to_string()
        .into();
    let msg = lark_message::extract(source, &raw, now()).unwrap().unwrap();
    let request = lark_message::launch(
        f.channel.clone(),
        source,
        &msg,
        None,
        &routed::keys(),
        std::time::Instant::now(),
        now(),
    )
    .unwrap();
    (f.context.activity, f.event) =
        crate::turns::routed::bind_received_message_fixture_with_source(
            f.server.records.clone(),
            Arc::new(routed::keys()),
            &request,
            f.event.consumer.as_ref(),
            &serde_json::to_vec(&msg).unwrap(),
        )
        .await;
    let sticker_msg: OutboundMessage =
        serde_json::from_value(json!({"reply_with_received_sticker":true})).unwrap();
    for op in [Some("op-lark-sticker"), None] {
        let msg_id = if op.is_some() {
            "om_sticker_sent_keyed"
        } else {
            "om_sticker_sent_none"
        };
        let io = Arc::new(CapturingLark {
            calls: Mutex::default(),
            anchor: Value::Null,
            sent: json!({"message_id":msg_id,"chat_id":f.context.activity.conversation.id}),
            fail_post: false,
        });
        let sender = lark_sender(&f, io.clone());
        let gate = RecordingGate::new(true);
        let (receipt, _) = sender
            .reply(
                &wire_ctx(&trace, &f.channel, &gate, op),
                &f.event,
                &sticker_msg,
            )
            .await;
        assert!(matches!(
            receipt.delivery,
            DeliveryOutcome::Confirmed { .. }
        ));
        let posts = lark_post_bodies(&io);
        assert_eq!(posts.len(), 1);
        assert_eq!(
            posts[0].get("uuid").and_then(Value::as_str),
            op.map(|o| wire_keys::lark_uuid(o, 0)).as_deref()
        );
    }

    // Thread start (keyed + None).
    let f = LarkFixture::new_group(false, LarkRegion::Lark).await;
    let created = time::OffsetDateTime::parse(
        &f.context.activity.occurred_at,
        &time::format_description::well_known::Rfc3339,
    )
    .unwrap()
    .unix_timestamp_nanos()
        / 1_000_000;
    let anchor = json!({"message_id":"om_original","chat_id":f.context.activity.conversation.id,"deleted":false,"create_time":created.to_string(),"msg_type":"text","sender":{"sender_type":"user","id_type":"open_id","id":f.context.activity.actor.id,"tenant_key":"native_tenant"}});
    let sent = json!({"message_id":"om_thread_reply","chat_id":f.context.activity.conversation.id,"thread_id":"omt_started","root_id":"om_original","parent_id":"om_original","msg_type":"text","deleted":false,"sender":{"sender_type":"app","id_type":"app_id","id":"cli_native_app","tenant_key":"native_tenant"}});
    let thread_msg: OutboundMessage =
        serde_json::from_value(json!({"text":"Start thread","thread_reply":true})).unwrap();
    for op in [Some("op-lark-thread"), None] {
        let mut sent_case = sent.clone();
        sent_case["message_id"] = if op.is_some() {
            "om_thread_reply_keyed"
        } else {
            "om_thread_reply_none"
        }
        .into();
        let io = Arc::new(CapturingLark {
            calls: Mutex::default(),
            anchor: anchor.clone(),
            sent: sent_case,
            fail_post: false,
        });
        let sender = lark_sender(&f, io.clone());
        let gate = RecordingGate::new(true);
        let (receipt, _) = sender
            .reply(
                &wire_ctx(&trace, &f.channel, &gate, op),
                &f.event,
                &thread_msg,
            )
            .await;
        assert!(matches!(
            receipt.delivery,
            DeliveryOutcome::Confirmed { .. }
        ));
        let posts = lark_post_bodies(&io);
        assert_eq!(posts.len(), 1);
        assert_eq!(
            posts[0].get("uuid").and_then(Value::as_str),
            op.map(|o| wire_keys::lark_uuid(o, 0)).as_deref()
        );
    }
}

#[derive(Default)]
struct RecordingRelay(Mutex<Vec<HeaderMap>>);
impl RelayTransport for RecordingRelay {
    fn post(
        &self,
        _: Url,
        headers: HeaderMap,
        _: Vec<u8>,
        _: Duration,
    ) -> BoxFuture<'_, Result<HttpReply, TransportError>> {
        self.0.lock().unwrap().push(headers);
        Box::pin(async {
            Ok(HttpReply::new(
                StatusCode::OK,
                br#"{"message_id":"out-side","platform_message_id":"p-side"}"#.to_vec(),
            ))
        })
    }
}

#[tokio::test]
async fn side_message_delivery_propagates_identical_wire_key_across_reconstructed_instances() {
    let effect_id = "side-effect-deterministic-1";
    let mut keys_captured = Vec::new();
    for _ in 0..2 {
        let f = DiscordFixture::new().await;
        let (sender, mut channel, mut event) = discord_setup(&f);
        Arc::get_mut(&mut channel)
            .unwrap()
            .definition
            .secrets
            .channel_key = Some(Secret::new("side-channel-key"));
        event.reply = ReplyAddress::NyxidRelay {
            thread_reply: false,
            message_id: "in-1".into(),
            route_id: "route-1".into(),
            platform: Platform::Telegram,
            reply_token: Secret::new("tok"),
            reply_token_expires_at: i64::MAX,
        };
        let transport = Arc::new(RecordingRelay::default());
        let relay = RelayClient::new("https://nyx.example", Duration::from_secs(5))
            .unwrap()
            .with_complete_replies(true)
            .with_transport(transport.clone());
        let (_tx, rx) = tokio::sync::mpsc::channel(2);
        let engine = DeliveryEngine::start(
            rx,
            Arc::new(MasterKeyRing::parse(&format!("1:{}", STANDARD.encode([7; 32]))).unwrap()),
            relay,
            crate::DeliveryConfig::default(),
            crate::turns::TurnTracker::new(Default::default()),
            sender.custom,
        );
        let side = engine.side_messages_if(true).unwrap();
        let notice: OutboundMessage = serde_json::from_value(json!({"text":"working"})).unwrap();
        let receipt = side
            .send(&channel, &event, &notice, &Ungated, effect_id)
            .await;
        assert!(matches!(
            receipt.delivery,
            DeliveryOutcome::Confirmed { .. }
        ));
        let hdr = transport.0.lock().unwrap()[0]
            .get("idempotency-key")
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        assert_eq!(hdr, wire_keys::relay_idempotency_key(effect_id, 0));
        keys_captured.push(hdr);
    }
    assert_eq!(keys_captured[0], keys_captured[1]);
}
