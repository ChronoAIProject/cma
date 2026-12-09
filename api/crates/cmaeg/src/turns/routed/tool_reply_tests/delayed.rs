use super::*;
use crate::{
    delivery::{
        durable::DurableReply,
        intents::{DeliveryCommand, IntentReceipt},
    },
    ingress::routing_store::test_server::{Row, Server},
    tools::{reply_targets::native_fixture::native_state, ToolsState},
};
use cmaeg_core::seal::{seal_blob, ReplyTargetPayload, ReplyTargetRef};
use tokio::sync::mpsc;

struct DelayedReply {
    tools: ToolsState,
    caller: AgentCaller,
    event: cmaeg_core::seal::EventRefPayload,
    target: ReplyTargetRef,
}

impl DelayedReply {
    async fn call(&self, key: &str) -> Result<IntentReceipt, cmaeg_core::problem::Problem> {
        self.tools
            .reply_to_target(self.caller, &self.target, key, message())
            .await
    }
}

async fn delayed_reply() -> (Setup, DelayedReply, mpsc::Receiver<DeliveryCommand>) {
    let server = Server::start().await;
    let keys = Arc::new(fixture::keys());
    let mut request = fixture::request(
        |definition| definition["record_id"] = uuid::Uuid::new_v4().to_string().into(),
        fixture::message("incoming"),
    );
    let channel = Arc::get_mut(&mut request.channel).unwrap();
    let id = channel.pointer.record_id.to_string();
    channel.pointer.record_url = server.records.record_url(&id).unwrap().to_string();
    channel.id = channel.pointer.seal_id(&keys).unwrap();
    let channel_id = channel.id.clone();
    server.memory.channels.lock().unwrap().insert(
        id,
        Row {
            owner: channel.definition.owner.subject.clone(),
            blob: seal_blob(
                &keys,
                &serde_json::to_vec(&channel.definition.to_blob_json()).unwrap(),
            )
            .unwrap(),
            expiry: fixture::NOW + 3600,
            version: 1,
        },
    );
    fixture::rewrite_ref(&mut request, |event| event.channel_id = channel_id.clone());
    let provider = adapter_test_server::HttpServer::start().await;
    let mut tools = native_state::state(server.records.clone(), keys.clone(), &provider);
    let channel = tools
        .resolver
        .resolve_current(channel_id.as_str())
        .await
        .unwrap();
    request.channel = channel.clone();
    let caller = AgentCaller {
        key_hash: *channel.consumer_key_hash(None).unwrap(),
    };
    let setup = Setup::with_server(supported(), request, b"raw-event", server).await;
    let lease = accepted(&setup).await;
    let event = event(&setup.journal().body(&lease).await.unwrap());
    let consumer = channel.consumer(event.consumer.as_ref()).unwrap();
    let issued_at = time::OffsetDateTime::now_utc().unix_timestamp();
    let target = ReplyTargetRef::seal(
        &ReplyTargetPayload {
            v: 1,
            provider: consumer.provider.slug.clone(),
            binding_id: consumer.provider.binding_id.clone(),
            agent_key_hash: caller.key_hash,
            issued_at,
            expires_at: issued_at + 600,
            event: event.clone(),
        },
        &keys,
    )
    .unwrap();
    let (delivery, rx) = lane(&setup);
    tools.routed_replies = Some(Arc::new(delivery.tool_replies()));
    (
        setup,
        DelayedReply {
            tools,
            caller,
            event,
            target,
        },
        rx,
    )
}

async fn next_send(rx: &mut mpsc::Receiver<DeliveryCommand>) -> Box<DurableReply> {
    tokio::time::timeout(std::time::Duration::from_secs(2), command(rx))
        .await
        .expect("expected one outbound send")
}

async fn confirm(send: Box<DurableReply>) {
    let _permit = send.gate.attempt().await.unwrap();
    assert!(send.gate.commit());
    send.receipt.send(receipt()).unwrap();
}

async fn send_delayed(
    delayed: &DelayedReply,
    rx: &mut mpsc::Receiver<DeliveryCommand>,
    key: &str,
) -> Result<IntentReceipt, cmaeg_core::problem::Problem> {
    let send = delayed.call(key);
    tokio::pin!(send);
    tokio::select! {
        result = &mut send => panic!("completed before dispatching: {:?}", result),
        reply = next_send(rx) => confirm(reply).await,
    }
    send.await
}

async fn refuse_while_immediate_pending(
    setup: &Setup,
    delayed: &DelayedReply,
    rx: &mut mpsc::Receiver<DeliveryCommand>,
) {
    let channel = setup.current.channel.lock().unwrap().clone();
    let routed = delayed.tools.routed_replies.as_ref().unwrap();
    let (immediate, ()) = tokio::join!(
        routed.reply_with_idempotency(
            delayed.caller,
            &channel,
            &delayed.event,
            message(),
            false,
            Some("first"),
        ),
        async {
            let send = next_send(rx).await;
            let busy = delayed.call("first").await.unwrap_err();
            assert_eq!(busy.detail.as_deref(), Some("routed_reply_in_progress"));
            confirm(send).await;
        }
    );
    assert!(matches!(
        immediate.unwrap().unwrap().delivery,
        DeliveryOutcome::Confirmed { .. }
    ));
}

#[tokio::test]
async fn delayed_target_retries_presend_busy_with_the_same_key() {
    let (setup, delayed, mut rx) = delayed_reply().await;
    refuse_while_immediate_pending(&setup, &delayed, &mut rx).await;
    let retry = send_delayed(&delayed, &mut rx, "first").await;
    assert!(matches!(
        retry.unwrap().delivery,
        DeliveryOutcome::Confirmed { .. }
    ));
    assert!(matches!(
        delayed.call("first").await.unwrap().delivery,
        DeliveryOutcome::Confirmed { .. }
    ));
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn delayed_target_sends_identical_text_for_each_fresh_key() {
    let (_setup, delayed, mut rx) = delayed_reply().await;
    for key in ["first", "second"] {
        let result = send_delayed(&delayed, &mut rx, key).await;
        assert!(matches!(
            result.unwrap().delivery,
            DeliveryOutcome::Confirmed { .. }
        ));
    }
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn delayed_target_competing_retries_consume_the_presend_proof_once() {
    let (setup, delayed, mut rx) = delayed_reply().await;
    refuse_while_immediate_pending(&setup, &delayed, &mut rx).await;
    setup.server.synchronize_next_two_writes();
    let (first, second, ()) = tokio::join!(delayed.call("first"), delayed.call("first"), async {
        confirm(next_send(&mut rx).await).await;
    });
    let deliveries = [first.unwrap().delivery, second.unwrap().delivery];
    assert_eq!(
        deliveries
            .iter()
            .filter(|result| matches!(result, DeliveryOutcome::Confirmed { .. }))
            .count(),
        1
    );
    assert!(deliveries.iter().any(|result| matches!(
        result, DeliveryOutcome::Unknown { reason } if reason == "delivery_in_progress_or_uncertain"
    )));
    assert!(matches!(
        delayed.call("first").await.unwrap().delivery,
        DeliveryOutcome::Confirmed { .. }
    ));
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn delayed_target_cancelled_retry_and_unknown_delivery_keep_the_fence() {
    for cancel in [true, false] {
        let (setup, delayed, mut rx) = delayed_reply().await;
        refuse_while_immediate_pending(&setup, &delayed, &mut rx).await;
        let reason = if cancel {
            let send = {
                let call = delayed.call("first");
                tokio::pin!(call);
                let send = tokio::select! {
                    result = &mut call => panic!("completed before dispatching: {:?}", result),
                    reply = next_send(&mut rx) => reply,
                };
                let _permit = send.gate.attempt().await.unwrap();
                assert!(send.gate.commit());
                send
            };
            assert!(send.receipt.is_closed());
            "delivery_in_progress_or_uncertain"
        } else {
            let (result, ()) = tokio::join!(delayed.call("first"), async {
                let send = next_send(&mut rx).await;
                let _permit = send.gate.attempt().await.unwrap();
                assert!(send.gate.commit());
                send.receipt
                    .send(receipt_for(DeliveryOutcome::Unknown {
                        reason: "network_lost".into(),
                    }))
                    .unwrap();
            });
            assert!(matches!(
                result.unwrap().delivery,
                DeliveryOutcome::Unknown { reason } if reason == "network_lost"
            ));
            "network_lost"
        };
        // An elapsed inner guard does not prove whether the send reached its destination.
        setup.server.memory.clock.fetch_add(31, Ordering::SeqCst);
        assert!(matches!(
            delayed.call("first").await.unwrap().delivery,
            DeliveryOutcome::Unknown { reason: saved } if saved == reason
        ));
        assert!(matches!(
            delayed.call("fresh").await.unwrap().delivery,
            DeliveryOutcome::Unknown { reason } if reason == "reply_target_delivery_uncertain"
        ));
        assert!(rx.try_recv().is_err());
    }
}
