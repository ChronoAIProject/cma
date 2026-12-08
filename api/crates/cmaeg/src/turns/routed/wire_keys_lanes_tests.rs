use super::{
    adapter_test_server::HttpServer,
    delivery_tests::{accepted, command, effect, lane},
    media_delivery::MediaDelivery,
    media_obligations::{MediaContinuationReceipt, MediaObligationStore, MediaUploadReceipt},
    media_worker::MediaResponseDelivery,
    test_support::{fixture, recovery_frame, supported, Setup},
    *,
};
use crate::{
    auth::webhook,
    delivery::{
        custom::CustomDelivery,
        durable::{receipt_for, DeliveryCoordinator},
        intents::DeliveryOutcome,
        router::ShardedScheduler,
        sync::SyncRegistry,
        webhook_client::{TransportError, WebhookClient, WebhookTransport},
        wire_keys::{self, WireIdentity},
    },
};
use cmaeg_core::{
    channel::Secret,
    media_continuation::{sha256, MediaArtifactClaim, MediaContinuationKind},
    seal::ReplyAddress,
};
use futures_util::future::BoxFuture;
use reqwest::{header::HeaderMap, Url};
use serde_json::{json, Value};
use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::mpsc;

#[derive(Default)]
struct CapturedHooks(Mutex<Vec<(Url, HeaderMap, Vec<u8>)>>);
impl WebhookTransport for CapturedHooks {
    fn resolve(&self, _: Url) -> BoxFuture<'_, Result<Vec<SocketAddr>, TransportError>> {
        Box::pin(async { Ok(vec!["8.8.8.8:443".parse().unwrap()]) })
    }
    fn post(
        &self,
        url: Url,
        _: Vec<SocketAddr>,
        headers: HeaderMap,
        body: Arc<Vec<u8>>,
    ) -> BoxFuture<'_, Result<u16, TransportError>> {
        self.0
            .lock()
            .unwrap()
            .push((url, headers, body.as_ref().clone()));
        Box::pin(async { Ok(200) })
    }
}

async fn next_command(
    rx: &mut mpsc::Receiver<crate::delivery::intents::DeliveryCommand>,
) -> Box<crate::delivery::durable::DurableReply> {
    tokio::time::timeout(Duration::from_secs(5), command(rx))
        .await
        .expect("timed out waiting for durable reply command")
}

#[tokio::test]
async fn ordinary_frame_readiness_ack_and_terminal_notice_propagate_wire_identity() {
    // 1. Ordinary automatic frame propagates FrameOperation.id + plan.admitted_at.
    let setup = Setup::new(supported()).await;
    let mut lease = accepted(&setup).await;
    let (delivery, mut rx) = lane(&setup);
    let frame = recovery_frame("resp_1", 0, false);
    let frame_wire = Arc::new(Mutex::new(None));
    let fw_cap = frame_wire.clone();
    let (res, ()) = tokio::join!(
        delivery.deliver_frame(
            &setup.plan.identity,
            &setup.target().id,
            &mut lease,
            &frame,
            effect()
        ),
        async {
            let reply = next_command(&mut rx).await;
            *fw_cap.lock().unwrap() = reply.wire.clone();
            let _permit = reply.gate.attempt().await.unwrap();
            assert!(reply.gate.commit());
            reply
                .receipt
                .send(receipt_for(DeliveryOutcome::Confirmed {
                    platform_message_id: Some("ord-1".into()),
                }))
                .unwrap();
        }
    );
    assert!(matches!(res.unwrap(), FrameDelivery::Settled { .. }));
    let frame_wire = frame_wire
        .lock()
        .unwrap()
        .clone()
        .expect("ordinary frame wire");
    assert_eq!(frame_wire.event_time, Some(setup.plan.admitted_at));

    // 2. Readiness acknowledgement via acknowledge_progress + terminal notice.
    let setup_notice = Setup::with_request(
        supported(),
        fixture::request(
            |v| {
                v["routing"]["default_targets"] = json!(["default"]);
                v["reply"]["ack_after_ms"] = json!(1000);
                v["reply"]["sinks"] = json!([{"type":"source"}]);
            },
            fixture::message("need ack"),
        ),
    )
    .await;
    let lease_ack = accepted(&setup_notice).await;
    let (delivery_n, mut rx_n) = lane(&setup_notice);
    let disp = Dispatcher::new(
        setup_notice.server.store(),
        setup_notice.journal().clone(),
        setup_notice.current.clone(),
        setup_notice.port.clone(),
    )
    .with_readiness_acknowledgement(delivery_n.coordinator, "Working...", false)
    .with_failure_text("Failed.");
    let ack_wire = Arc::new(Mutex::new(None));
    let aw_cap = ack_wire.clone();
    let (ack_res, ()) = tokio::join!(
        disp.acknowledge_progress(
            &setup_notice.plan.identity,
            &setup_notice.target().id,
            &lease_ack
        ),
        async {
            let reply = next_command(&mut rx_n).await;
            *aw_cap.lock().unwrap() = reply.wire.clone();
            let _permit = reply.gate.attempt().await.unwrap();
            assert!(reply.gate.commit());
            reply
                .receipt
                .send(receipt_for(DeliveryOutcome::Confirmed {
                    platform_message_id: Some("ack-1".into()),
                }))
                .unwrap();
        }
    );
    ack_res.unwrap();
    let expected_ack_id = storage::identifier(&(
        "routed_readiness_acknowledgement_v1",
        &setup_notice.target().id,
    ));
    assert_eq!(
        *ack_wire.lock().unwrap(),
        Some(WireIdentity::new(
            expected_ack_id,
            Some(setup_notice.plan.admitted_at)
        ))
    );

    // Terminal notice propagates operation + plan.admitted_at.
    let setup_term = Setup::new(supported()).await;
    let mut lease_term = setup_term.prepared().await;
    setup_term
        .journal()
        .transition(
            &mut lease_term,
            Phase::Refused {
                code: "provider_refused".into(),
            },
        )
        .await
        .unwrap();
    let (delivery_t, mut rx_t) = lane(&setup_term);
    let disp_t = Dispatcher::new(
        setup_term.server.store(),
        setup_term.journal().clone(),
        setup_term.current.clone(),
        setup_term.port.clone(),
    )
    .with_readiness_acknowledgement(delivery_t.coordinator, "Working...", false)
    .with_failure_text("Failed.");
    let term_wire = Arc::new(Mutex::new(None));
    let tw_cap = term_wire.clone();
    let (term_res, ()) = tokio::join!(
        disp_t.deliver_terminal_notice(
            &setup_term.plan,
            setup_term.target(),
            &mut lease_term,
            "provider_refused",
        ),
        async {
            let reply = next_command(&mut rx_t).await;
            *tw_cap.lock().unwrap() = reply.wire.clone();
            let _permit = reply.gate.attempt().await.unwrap();
            assert!(reply.gate.commit());
            reply
                .receipt
                .send(receipt_for(DeliveryOutcome::Confirmed {
                    platform_message_id: Some("term-1".into()),
                }))
                .unwrap();
        }
    );
    term_res.unwrap();
    let expected_term_op = storage::hash(
        &storage::bytes(&("routed-terminal-notice-v1", &setup_term.target().id)).unwrap(),
    );
    assert_eq!(
        *term_wire.lock().unwrap(),
        Some(WireIdentity::new(
            expected_term_op,
            Some(setup_term.plan.admitted_at)
        ))
    );
}

#[tokio::test]
async fn automatic_custom_webhooks_and_media_continuations_propagate_deterministic_wire_keys() {
    let secret = Secret::new("custom-routed-secret");

    // 1. Automatic routed custom webhooks (2 sinks with duplicate URL).
    let waiters = Arc::new(SyncRegistry::default());
    let (waiter_id, _w) = waiters.register().unwrap();
    let mut req = fixture::request(
        |v| {
            fixture::targets(v);
            v["reply"]["sinks"] = json!([
                {"type":"sync"},
                {"type":"result_webhook","url":"https://receiver.example/dup","hmac_key_id":"result"},
                {"type":"result_webhook","url":"https://receiver.example/dup","hmac_key_id":"result"}
            ]);
            v["secrets"]["hmac_secrets"] = json!([["result", secret.as_str()]]);
        },
        fixture::custom(None),
    );
    fixture::rewrite_ref(&mut req, |ev| {
        ev.reply = ReplyAddress::Sync {
            waiter: waiter_id.clone(),
        }
    });
    let setup_c = Setup::with_request(supported(), req).await;
    let mut lease_c = accepted(&setup_c).await;
    let hooks = Arc::new(CapturedHooks::default());
    let mut custom = CustomDelivery::new("https://gateway.example".into(), waiters);
    custom.webhooks = WebhookClient::with_transport(hooks.clone());
    let (tx_c, _rx_c) = mpsc::channel(1);
    let delivery_c = RoutedDelivery::new(
        setup_c.server.store(),
        setup_c.journal().clone(),
        setup_c.current.clone(),
        DeliveryCoordinator::new(Arc::new(ShardedScheduler::new(tx_c))).with_custom_stream(custom),
    );
    let done_frame = recovery_frame("resp_1", 0, true);
    let res_c = delivery_c
        .deliver_frame(
            &setup_c.plan.identity,
            &setup_c.target().id,
            &mut lease_c,
            &done_frame,
            ReplayEffect::Custom(
                crate::delivery::local_stream::CustomStreamEffect::Completed {
                    final_text: Some("done".into()),
                },
            ),
        )
        .await
        .unwrap();
    assert!(matches!(res_c, FrameDelivery::Settled { .. }));
    let posted = hooks.0.lock().unwrap().clone();
    assert_eq!(posted.len(), 2);
    assert_ne!(posted[0].1["webhook-id"], posted[1].1["webhook-id"]);
    for (_, headers, body) in posted.iter() {
        assert!(!headers.contains_key("idempotency-key"));
        let id = headers["webhook-id"].to_str().unwrap();
        let ts = headers["webhook-timestamp"].to_str().unwrap();
        assert_eq!(
            headers["webhook-signature"],
            webhook::signature(&secret, id, ts, body)
        );
        let parsed: Value = serde_json::from_slice(body).unwrap();
        assert_eq!(parsed["id"], id);
        assert_eq!(
            parsed["time"].as_str(),
            wire_keys::format_rfc3339_utc(setup_c.plan.admitted_at).as_deref()
        );
    }

    // 2. Media continuations: origin, default webhooks, and custom media webhook (2 duplicate sinks).
    for mode in ["origin", "default_webhooks", "custom_webhooks"] {
        let waiters = Arc::new(SyncRegistry::default());
        let (wid, _w) = waiters.register_with_media_responses(true).unwrap();
        let is_custom = mode == "custom_webhooks";
        let mut activity = if is_custom {
            fixture::custom(None)
        } else {
            fixture::message("media input")
        };
        let attachments = match &mut activity.kind {
            cmaeg_core::activity::ActivityKind::Event { attachments, .. }
            | cmaeg_core::activity::ActivityKind::Message { attachments, .. } => attachments,
            _ => unreachable!(),
        };
        attachments.push(
            serde_json::from_value(json!({
                "reference":"file","kind":"file","filename":"file.txt",
                "source": if is_custom {
                    json!({"type":"inline","pointer":"/file"})
                } else {
                    json!({"type":"telegram","file_id":"f1","file_unique_id":"u1"})
                }
            }))
            .unwrap(),
        );
        let mut req = fixture::request(
            |v| {
                v["provider"]["target"] = json!({"type":"existing_agent","agent_id":"agt_1"});
                if is_custom || mode == "default_webhooks" {
                    v["reply"]["sinks"] = json!([
                        {"type":"result_webhook","url":"https://receiver.example/m","hmac_key_id":"result"},
                        {"type":"result_webhook","url":"https://receiver.example/m","hmac_key_id":"result"}
                    ]);
                    v["secrets"]["hmac_secrets"] = json!([["result", secret.as_str()]]);
                }
                if is_custom {
                    v["reply"]["sinks"]
                        .as_array_mut()
                        .unwrap()
                        .insert(0, json!({"type":"sync"}));
                }
                if mode == "default_webhooks" {
                    fixture::targets(v);
                    v["routing"]["default_reply"] = json!({"type":"sinks"});
                    let consumers = v["routing"]["consumers"].as_array_mut().unwrap();
                    consumers[0]["provider"]["target"] =
                        json!({"type":"existing_agent","agent_id":"agt_c0"});
                    for c in consumers {
                        c["reply"] = json!({"auto_final":true,"destination":"default"});
                    }
                }
            },
            activity,
        );
        if is_custom {
            fixture::rewrite_ref(&mut req, |ev| {
                ev.reply = ReplyAddress::Sync {
                    waiter: wid.clone(),
                }
            });
        }
        let setup_m = Setup::with_request(supported(), req).await;
        let _orig = accepted(&setup_m).await;
        let store = MediaObligationStore(setup_m.journal().clone());
        store
            .initialize(&setup_m.plan, setup_m.target(), 0, None, None)
            .await
            .unwrap();
        let mut mlease = store
            .claim(&setup_m.plan, setup_m.target(), 0, "media-wire-test")
            .await
            .unwrap();
        let art = MediaArtifactClaim {
            attachment_index: 0,
            kind: MediaContinuationKind::Original,
            content_sha256: sha256(b"file"),
            source_sha256: sha256(b"file"),
            name: "file.txt".into(),
            media_type: "text/plain".into(),
            size_bytes: 4,
            text_sha256: None,
        };
        store
            .freeze_original(&mut mlease, art.clone())
            .await
            .unwrap();
        let agent_id = if mode == "default_webhooks" {
            "agt_c0"
        } else {
            "agt_1"
        };
        store
            .record_upload(
                &mut mlease,
                MediaUploadReceipt {
                    id: "att_1".into(),
                    agent_id: agent_id.into(),
                    name: "file.txt".into(),
                    path: format!("/home/attachments/{agent_id}/att_1/file.txt"),
                    size_bytes: 4,
                    media_type: "text/plain".into(),
                    sha256: sha256(b"file"),
                },
            )
            .await
            .unwrap();
        store.freeze_supplement(&mut mlease, art, "").await.unwrap();
        let mreceipt = MediaContinuationReceipt {
            command_id: "cmd_m".into(),
            response_id: "resp_m".into(),
            metadata: [
                ("cma_parent_command_id", "cmd_parent"),
                ("cma_parent_response_id", "resp_1"),
                ("cma_parent_fingerprint", "parent_fingerprint"),
                ("cma_artifact_id", "0:original"),
                ("cma_command_fingerprint", "command_fingerprint"),
            ]
            .into_iter()
            .map(|(k, v)| (k.into(), v.into()))
            .collect(),
        };
        store
            .record_submission(
                &mut mlease,
                MediaContinuationKind::Original,
                mreceipt.clone(),
            )
            .await
            .unwrap();
        let http = HttpServer::start().await;
        http.memory.lock().unwrap().config.snapshot_body = Some(json!({
            "id":"resp_m","object":"response","status":"completed",
            "conversation":{"id":agent_id},"metadata":mreceipt.metadata,
            "output":[{"type":"message","content":[{"type":"output_text","text":"Media answer."}]}]
        }));
        let hooks = Arc::new(CapturedHooks::default());
        let mut custom = CustomDelivery::new("https://gateway.example".into(), waiters);
        custom.webhooks = WebhookClient::with_transport(hooks.clone());
        let (mtx, mut mrx) = mpsc::channel(2);
        let mdelivery = MediaDelivery {
            store: store.clone(),
            authority: setup_m.current.clone(),
            providers: http.client(true, Duration::from_secs(2)),
            coordinator: DeliveryCoordinator::new(Arc::new(ShardedScheduler::new(mtx)))
                .with_custom_stream(custom),
        };
        if is_custom {
            mdelivery
                .deliver(&setup_m.plan, setup_m.target(), &mut mlease)
                .await
                .unwrap();
            let posted = hooks.0.lock().unwrap().clone();
            assert_eq!(posted.len(), 2);
            let state = store
                .media_response(&mlease, MediaContinuationKind::Original)
                .await
                .unwrap()
                .unwrap();
            for (ordinal, (_, headers, body)) in posted.iter().enumerate() {
                assert!(!headers.contains_key("idempotency-key"));
                let expected_id = wire_keys::custom_webhook_id(
                    &state.id,
                    "https://receiver.example/m",
                    ordinal as u32,
                );
                assert_eq!(headers["webhook-id"], expected_id);
                let parsed: Value = serde_json::from_slice(body).unwrap();
                assert_eq!(parsed["id"], expected_id);
                assert_eq!(
                    parsed["time"].as_str(),
                    wire_keys::format_rfc3339_utc(setup_m.plan.admitted_at).as_deref()
                );
            }
        } else {
            let captured = Arc::new(Mutex::new(None));
            let cap_c = captured.clone();
            let (mres, ()) = tokio::join!(
                mdelivery.deliver(&setup_m.plan, setup_m.target(), &mut mlease),
                async {
                    let reply = next_command(&mut mrx).await;
                    *cap_c.lock().unwrap() =
                        Some((reply.wire.clone(), reply.default_destination.is_some()));
                    let _permit = reply.gate.attempt().await.unwrap();
                    assert!(reply.gate.commit());
                    reply
                        .receipt
                        .send(receipt_for(DeliveryOutcome::Confirmed {
                            platform_message_id: Some("media-sent".into()),
                        }))
                        .unwrap();
                }
            );
            mres.unwrap();
            let state = store
                .media_response(&mlease, MediaContinuationKind::Original)
                .await
                .unwrap()
                .unwrap();
            let (wire, is_default) = captured.lock().unwrap().clone().unwrap();
            assert_eq!(is_default, mode == "default_webhooks");
            assert_eq!(
                wire,
                Some(WireIdentity::new(state.id, Some(setup_m.plan.admitted_at)))
            );
        }
    }
}
