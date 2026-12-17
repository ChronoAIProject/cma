use super::{
    answer_identity::FrameOperation,
    delivery_state::DeliveryCheckpoint,
    delivery_tests::{accepted, command, lane},
    test_support::{supported, Setup},
    tool_reply_store::{Admission, ReplyStore},
    *,
};
use crate::{
    auth::AgentCaller,
    delivery::{
        durable::{receipt_for, DeliveryCoordinator},
        intents::DeliveryOutcome,
        router::ShardedScheduler,
        wire_keys::{self, WireIdentity},
    },
};
use cmaeg_core::message::OutboundMessage;
use serde_json::json;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

fn msg(text: &str) -> OutboundMessage {
    serde_json::from_value(json!({"text": text})).unwrap()
}

async fn next_command(
    rx: &mut mpsc::Receiver<crate::delivery::intents::DeliveryCommand>,
) -> Box<crate::delivery::durable::DurableReply> {
    tokio::time::timeout(std::time::Duration::from_secs(5), command(rx))
        .await
        .expect("timed out waiting for durable reply command")
}

fn primary_answer_frame(
    response_id: &str,
    item_id: &str,
    text: &str,
) -> crate::providers::RecoveryEvent {
    let raw = json!({
        "type": "response.output_item.done",
        "sequence_number": 0,
        "output_index": 0,
        "item": {
            "id": item_id,
            "type": "message",
            "role": "assistant",
            "cmaeg_delivery": "primary_v1",
            "content": [{"type": "output_text", "text": text}]
        }
    });
    crate::providers::RecoveryEvent {
        trace_contract: false,
        trace: None,
        response_id: response_id.into(),
        sequence_number: 0,
        event: crate::providers::ResponsesEvent::OutputItemDone {
            index: 0,
            item: crate::providers::OutputItem::Message {
                id: item_id.into(),
                text_so_far: text.into(),
            },
        },
        raw,
    }
}

fn tool_caller(setup: &Setup) -> AgentCaller {
    let mut current = setup.current.channel.lock().unwrap();
    Arc::get_mut(&mut current).unwrap().consumer_keys =
        vec![(setup.target().launch.consumer.clone(), [9; 32])];
    AgentCaller { key_hash: [9; 32] }
}

#[tokio::test]
async fn automatic_and_delayed_accepted_answers_share_identical_wire_identity_and_arbitrate_once() {
    let answer = AcceptedAnswerIdentity {
        response_id: "resp_1".into(),
        item_id: "item_primary".into(),
    };
    let answer_msg = msg("canonical accepted answer");
    let frame = primary_answer_frame("resp_1", "item_primary", "canonical accepted answer");

    // 1. Automatic path via RoutedDelivery::deliver_frame.
    let mut setup_auto = Setup::new(supported()).await;
    let mut journal = setup_auto.journal().clone();
    journal.accepted_answer_receipts = true;
    setup_auto.dispatcher = Dispatcher::new(
        setup_auto.server.store(),
        journal.clone(),
        setup_auto.current.clone(),
        setup_auto.port.clone(),
    );
    let mut lease = accepted(&setup_auto).await;
    let (tx, mut rx) = mpsc::channel(2);
    let delivery = RoutedDelivery::new(
        setup_auto.server.store(),
        journal.clone(),
        setup_auto.current.clone(),
        DeliveryCoordinator::new(Arc::new(ShardedScheduler::new(tx))),
    );
    let auto_wire = Arc::new(Mutex::new(None));
    let auto_wire_capture = auto_wire.clone();
    let (res, ()) = tokio::join!(
        delivery.deliver_frame(
            &setup_auto.plan.identity,
            &setup_auto.target().id,
            &mut lease,
            &frame,
            ReplayEffect::Reply(Box::new(answer_msg.clone())),
        ),
        async move {
            let reply = next_command(&mut rx).await;
            *auto_wire_capture.lock().unwrap() = reply.wire.clone();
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

    // 2. Automatic wire identity matches the shared accepted-answer operation key (used by both
    // automatic delivery and delayed executor via root.operation, distinct from work_id).
    let (operation, _) = answer.operation(setup_auto.target(), &answer_msg).unwrap();
    let work_id = storage::hash(&storage::bytes(&("routed-delayed-reply-v1", &operation)).unwrap());
    assert_ne!(work_id, operation, "work_id must differ from operation");
    assert_eq!(
        auto_wire,
        WireIdentity::new(operation.clone(), Some(setup_auto.plan.admitted_at))
    );
    assert_ne!(
        wire_keys::discord_nonce(&auto_wire.operation, 0),
        wire_keys::discord_nonce(&work_id, 0)
    );

    // 3. Test automatic & delayed admission sequentially in both orders against the same ReplyStore:
    // only one winning sender claims transport, and same-key/different-payload conflicts reject.
    for delayed_first in [false, true] {
        let setup = Setup::new(supported()).await;
        let mut journal = setup.journal().clone();
        journal.accepted_answer_receipts = true;
        let store = ReplyStore(journal, None);
        let target = setup.target();
        let effect_val = ReplayEffect::Reply(Box::new(answer_msg.clone()));
        let checkpoint = DeliveryCheckpoint {
            cursor: 0,
            response_id: "resp_1".into(),
            frame_hash: storage::hash(&storage::bytes(&frame.raw).unwrap()),
            effect_hash: storage::hash(&storage::bytes(&effect_val).unwrap()),
            terminal: false,
            status: DeliveryStatus::Intent,
            custom: None,
            execution_attribution: None,
            trace_contract: false,
        };
        let frame_op = FrameOperation::new(
            target,
            &frame,
            &effect_val,
            &checkpoint,
            cmaeg_core::channel::ReplyChoice::Origin,
            true,
        )
        .unwrap();
        let (op, hash) = answer.operation(target, &answer_msg).unwrap();
        assert_eq!(frame_op.id, op);

        let mut winners = 0;
        let winner_claim = if delayed_first {
            match store
                .admit_delayed_answer(&setup.plan, target, op.clone(), hash.clone(), &answer)
                .await
                .unwrap()
            {
                Admission::Claimed(claim) => {
                    winners += 1;
                    claim
                }
                _ => panic!("delayed should win first"),
            }
        } else {
            match frame_op.admit(&store, &setup.plan, target).await.unwrap() {
                Admission::Claimed(claim) => {
                    winners += 1;
                    claim
                }
                _ => panic!("automatic should win first"),
            }
        };
        let (_, different_hash) = answer.operation(target, &msg("mutated payload")).unwrap();
        assert_eq!(
            store
                .admit_delayed_answer(&setup.plan, target, op.clone(), different_hash, &answer)
                .await
                .err(),
            Some(ExecutionError::IdempotencyConflict)
        );
        let rival_in_flight = if delayed_first {
            frame_op.admit(&store, &setup.plan, target).await.unwrap()
        } else {
            store
                .admit_delayed_answer(&setup.plan, target, op.clone(), hash.clone(), &answer)
                .await
                .unwrap()
        };
        assert!(matches!(rival_in_flight, Admission::Pending));
        super::tool_operation::OperationStore(store.0.clone())
            .prepare_claim(&winner_claim)
            .await
            .unwrap();
        store
            .finish(
                &winner_claim,
                &receipt_for(DeliveryOutcome::Confirmed {
                    platform_message_id: Some("single-win".into()),
                }),
            )
            .await
            .unwrap();
        let rival_after = if delayed_first {
            frame_op.admit(&store, &setup.plan, target).await.unwrap()
        } else {
            store
                .admit_delayed_answer(&setup.plan, target, op, hash, &answer)
                .await
                .unwrap()
        };
        assert!(matches!(rival_after, Admission::Replay(_)));
        assert_eq!(winners, 1);
    }
}

#[tokio::test]
async fn unkeyed_tool_replies_preserve_none_across_a_b_a_while_keyed_tool_replies_propagate_wire() {
    let setup = Setup::new(supported()).await;
    let caller = tool_caller(&setup);
    let lease = accepted(&setup).await;
    let body = setup.journal().body(&lease).await.unwrap();
    let event = super::test_support::event(&body);
    let channel = setup.current.channel.lock().unwrap().clone();
    let (delivery, mut rx) = lane(&setup);
    let tools = delivery.tool_replies();

    // Unkeyed A -> B -> A must all execute with wire == None (no platform suppression on repeat A).
    let mut unkeyed_wires = Vec::new();
    for text in ["A", "B", "A"] {
        let captured = Arc::new(Mutex::new(Some(WireIdentity::new("sentinel".into(), None))));
        let cap_clone = captured.clone();
        let (res, ()) = tokio::join!(
            tools.reply_with_idempotency(caller, &channel, &event, msg(text), false, None),
            async {
                let reply = next_command(&mut rx).await;
                *cap_clone.lock().unwrap() = reply.wire.clone();
                let _permit = reply.gate.attempt().await.unwrap();
                assert!(reply.gate.commit());
                reply
                    .receipt
                    .send(receipt_for(DeliveryOutcome::Confirmed {
                        platform_message_id: Some(format!("sent-{text}")),
                    }))
                    .unwrap();
            }
        );
        assert!(matches!(
            res.unwrap().unwrap().delivery,
            DeliveryOutcome::Confirmed { .. }
        ));
        unkeyed_wires.push(captured.lock().unwrap().clone());
    }
    assert_eq!(unkeyed_wires, vec![None, None, None]);

    // Keyed tool reply propagates deterministic WireIdentity derived from idempotency_key.
    let expected_op = storage::hash(
        &storage::bytes(&("reply-operation-v1", &setup.target().id, "tool-key-1")).unwrap(),
    );
    let captured = Arc::new(Mutex::new(None));
    let cap_clone = captured.clone();
    let (res, ()) = tokio::join!(
        tools.reply_with_idempotency(
            caller,
            &channel,
            &event,
            msg("keyed"),
            false,
            Some("tool-key-1")
        ),
        async {
            let reply = next_command(&mut rx).await;
            *cap_clone.lock().unwrap() = reply.wire.clone();
            let _permit = reply.gate.attempt().await.unwrap();
            assert!(reply.gate.commit());
            reply
                .receipt
                .send(receipt_for(DeliveryOutcome::Confirmed {
                    platform_message_id: Some("sent-keyed".into()),
                }))
                .unwrap();
        }
    );
    assert!(matches!(
        res.unwrap().unwrap().delivery,
        DeliveryOutcome::Confirmed { .. }
    ));
    assert_eq!(
        *captured.lock().unwrap(),
        Some(WireIdentity::new(expected_op, Some(setup.plan.admitted_at)))
    );
}
