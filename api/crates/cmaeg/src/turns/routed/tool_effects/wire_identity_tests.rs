use super::{
    super::model::{operation as delayed_operation, work_id, Payload, KIND},
    *,
};
use crate::{
    delivery::{
        durable::{receipt_for, DeliveryCoordinator, DurableReply},
        gate::recording::RecordingGate,
        intents::{DeliveryCommand, DeliveryOutcome},
        router::ShardedScheduler,
        wire_keys::{self, WireIdentity},
    },
    turns::routed::{
        delivery_tests::{accepted, command},
        model::delivery_event,
        storage,
        test_support::{supported, Setup},
        AcceptedAnswerIdentity, Dispatcher, FrameDelivery, ReplayEffect, RoutedDelivery,
    },
};
use cmaeg_core::{message::OutboundMessage, seal::ReplyTargetPayload};
use serde_json::json;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

async fn next_command(rx: &mut mpsc::Receiver<DeliveryCommand>) -> Box<DurableReply> {
    tokio::time::timeout(Duration::from_secs(5), command(rx))
        .await
        .expect("timed out waiting for durable reply command")
}

#[tokio::test]
async fn delayed_handler_emits_same_durable_wire_identity_as_automatic_accepted_answer() {
    let answer = AcceptedAnswerIdentity {
        response_id: "resp_1".into(),
        item_id: "item_primary".into(),
    };
    let msg: OutboundMessage = serde_json::from_value(json!({"text":"canonical answer"})).unwrap();
    let raw = json!({
        "type": "response.output_item.done",
        "sequence_number": 0,
        "output_index": 0,
        "item": {
            "id": "item_primary",
            "type": "message",
            "role": "assistant",
            "cmaeg_delivery": "primary_v1",
            "content": [{"type": "output_text", "text": "canonical answer"}]
        }
    });
    let frame = crate::providers::RecoveryEvent {
        trace_contract: false,
        trace: None,
        response_id: "resp_1".into(),
        sequence_number: 0,
        event: crate::providers::ResponsesEvent::OutputItemDone {
            index: 0,
            item: crate::providers::OutputItem::Message {
                id: "item_primary".into(),
                text_so_far: "canonical answer".into(),
            },
        },
        raw,
    };

    // 1. Real automatic delivery path captures DurableReply.wire from the coordinator channel.
    let mut setup = Setup::new(supported()).await;
    let mut journal = setup.journal().clone();
    journal.accepted_answer_receipts = true;
    setup.dispatcher = Dispatcher::new(
        setup.server.store(),
        journal.clone(),
        setup.current.clone(),
        setup.port.clone(),
    );
    let mut lease = accepted(&setup).await;
    let (atx, mut arx) = mpsc::channel(2);
    let delivery = RoutedDelivery::new(
        setup.server.store(),
        journal,
        setup.current.clone(),
        DeliveryCoordinator::new(Arc::new(ShardedScheduler::new(atx))),
    );
    let auto_wire = Arc::new(Mutex::new(None));
    let auto_capture = auto_wire.clone();
    let (res, ()) = tokio::join!(
        delivery.deliver_frame(
            &setup.plan.identity,
            &setup.target().id,
            &mut lease,
            &frame,
            ReplayEffect::Reply(Box::new(msg.clone())),
        ),
        async move {
            let reply = next_command(&mut arx).await;
            *auto_capture.lock().unwrap() = reply.wire.clone();
            let _permit = reply.gate.attempt().await.unwrap();
            assert!(reply.gate.commit());
            reply
                .receipt
                .send(receipt_for(DeliveryOutcome::Confirmed {
                    platform_message_id: Some("auto-sent".into()),
                }))
                .unwrap();
        }
    );
    assert!(matches!(res.unwrap(), FrameDelivery::Settled { .. }));
    let auto_wire = auto_wire.lock().unwrap().clone().expect("automatic wire");

    // 2. Real delayed Handler::send_reply emits DurableReply.wire from root.operation (not root.id)
    // for BOTH an accepted-answer Root and an ordinary keyed delayed tool-effect Root.
    let (dtx, mut drx) = mpsc::channel(4);
    let delayed_delivery = RoutedDelivery::new(
        setup.server.store(),
        setup.journal().clone(),
        setup.current.clone(),
        DeliveryCoordinator::new(Arc::new(ShardedScheduler::new(dtx))),
    );
    let handler = Handler(Arc::new(delayed_delivery.tool_replies()));
    let current = setup.current.channel.lock().unwrap().clone();
    let capability = ReplyTargetPayload {
        v: 1,
        provider: setup.target().launch.provider.slug.clone(),
        binding_id: setup.target().launch.provider.binding_id.clone(),
        agent_key_hash: [9; 32],
        issued_at: setup.plan.admitted_at,
        expires_at: setup.plan.retained_until,
        event: delivery_event(&setup.plan, setup.target()),
    };
    let payload = Payload {
        capability,
        caller: [9; 32],
        message: msg.clone(),
    };
    let payload_bytes = storage::bytes(&payload).unwrap();
    let payload_hash = storage::hash(&payload_bytes);

    let (answer_op, answer_hash) = answer.operation(setup.target(), &msg).unwrap();
    let tool_op = delayed_operation(setup.target(), &payload, "delayed-tool-key-1").unwrap();
    let tool_hash = storage::hash(&storage::bytes(&msg).unwrap());

    for (label, op, content_hash, root_answer) in [
        (
            "accepted_answer",
            answer_op.clone(),
            answer_hash,
            Some(answer),
        ),
        ("delayed_tool", tool_op.clone(), tool_hash, None),
    ] {
        let root = Root {
            kind: KIND.into(),
            id: work_id(&op),
            identity: setup.plan.identity.clone(),
            admission: setup.plan.admission_id.clone(),
            target: setup.target().id.clone(),
            request_hash: setup.plan.request_hash.clone(),
            retained_until: setup.plan.retained_until,
            operation: op.clone(),
            content_hash,
            payload_hash: payload_hash.clone(),
            bytes: payload_bytes.len(),
            expires_at: setup.plan.retained_until,
            answer: root_answer,
            state: State::Queued,
            version: 1,
        };
        root.validate(&setup.plan, setup.target()).unwrap();
        assert_ne!(root.id, root.operation);
        let captured = Arc::new(Mutex::new(None));
        let cap_clone = captured.clone();
        let (receipt, ()) = tokio::join!(
            handler.send_reply(
                current.clone(),
                &setup.plan,
                &root,
                payload.clone(),
                Arc::new(RecordingGate::new(true)),
            ),
            async {
                let reply = next_command(&mut drx).await;
                *cap_clone.lock().unwrap() = reply.wire.clone();
                reply
                    .receipt
                    .send(receipt_for(DeliveryOutcome::Confirmed {
                        platform_message_id: Some(format!("sent-{label}")),
                    }))
                    .unwrap();
            }
        );
        assert!(matches!(
            receipt.delivery,
            DeliveryOutcome::Confirmed { .. }
        ));
        let delayed_wire = captured.lock().unwrap().clone().expect("delayed wire");
        assert_eq!(
            delayed_wire,
            WireIdentity::new(op.clone(), Some(setup.plan.admitted_at))
        );
        assert_ne!(delayed_wire.operation, root.id);
        assert_ne!(
            wire_keys::discord_nonce(&delayed_wire.operation, 0),
            wire_keys::discord_nonce(&root.id, 0)
        );
        if label == "accepted_answer" {
            assert_eq!(delayed_wire, auto_wire);
        }
    }
}
