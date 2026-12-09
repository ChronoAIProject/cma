use super::{
    answer_dispatch::AnswerDispatch,
    deferred_test_hooks::{self, answer_frame, op_row_id, Point},
    delivery_gate::DeliveryGate,
    delivery_tests::{accepted, command, effect, lane, stored},
    live_scope::{Capture, Scope},
    test_support::{fixture, supported, Setup},
    tool_operation::OperationStore,
    tool_reply_gate::ReplyGate,
    tool_reply_store::{Admission, ReplyStore},
    *,
};
use crate::delivery::{
    durable::receipt_for,
    gate::SendGate,
    intents::{ConfirmedMessagePart, DeliveryOutcome},
    retained_receipt::StoredReceipt,
};
use cmaeg_core::{
    ids::MessageRef,
    seal::{MessageRefPayload, ReplyAddress},
};
use serde_json::json;
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

async fn claim_answer(
    setup: &Setup,
    store: &ReplyStore,
    item_id: &str,
) -> (
    AcceptedAnswerIdentity,
    String,
    String,
    Box<tool_reply_store::ReplyClaim>,
) {
    let target = setup.target();
    let ans = AcceptedAnswerIdentity {
        response_id: "resp_1".into(),
        item_id: item_id.into(),
    };
    let ReplayEffect::Reply(msg) = effect() else {
        unreachable!()
    };
    let (op, digest) = ans.operation(target, &msg).unwrap();
    let Admission::Claimed(claim) = store
        .admit_keyed_answer(
            &setup.plan,
            target,
            (op.clone(), digest.clone(), Some(&ans)),
        )
        .await
        .unwrap()
    else {
        panic!("expected claim for {item_id}");
    };
    (ans, op, digest, claim)
}

fn assert_answer_json(rendered: &serde_json::Value, dispatch: &str, outcome: &str, reason: &str) {
    assert_eq!(rendered["dispatch"], dispatch);
    assert_eq!(rendered["outcome"], outcome);
    assert_eq!(rendered["reason"], reason);
}

#[tokio::test]
async fn owner_timeout_while_worker_holds_arm_guard_both_winners_and_faults() {
    let ReplayEffect::Reply(message) = effect() else {
        unreachable!()
    };
    // 1. Both deterministic Mongo create-only winners while a real worker task holds ArmGuard
    // inside ReplyGate::attempt() across an actual deliver_frame owner timeout!
    for worker_commits_v1_first in [false, true] {
        let setup = Setup::with_request(
            supported(),
            deferred_test_hooks::unique_request(if worker_commits_v1_first {
                "arm-worker-v1-first"
            } else {
                "arm-owner-v1-first"
            }),
        )
        .await;
        let mut lease = accepted(&setup).await;
        let target = setup.target();
        let (mut delivery, mut rx) = lane(&setup);
        delivery.journal.accepted_answer_receipts = true;
        let ans = AcceptedAnswerIdentity {
            response_id: "resp_1".into(),
            item_id: if worker_commits_v1_first {
                "arm_worker_v1"
            } else {
                "arm_owner_v1"
            }
            .into(),
        };
        let frame = answer_frame("resp_1", &ans.item_id, message.text.as_deref().unwrap());
        let (op, _) = ans.operation(target, &message).unwrap();
        let deadline = deferred_test_hooks::arm_deadline(&op);
        let point = if worker_commits_v1_first {
            Point::AfterPrepare
        } else {
            Point::BeforePrepare
        };
        let hook = deferred_test_hooks::install(&op, point);
        let provider_sends = Arc::new(AtomicUsize::new(0));
        let worker = tokio::spawn({
            let sends = provider_sends.clone();
            async move {
                let reply = tokio::time::timeout(Duration::from_secs(5), command(&mut rx))
                    .await
                    .expect("command arrived");
                let permit = reply.gate.attempt().await?;
                if reply.gate.commit() {
                    sends.fetch_add(1, Ordering::SeqCst);
                }
                Ok::<_, crate::delivery::gate::GateRefusal>(permit)
            }
        });
        // Run deliver_frame; fire deadline only after worker enters arm_once holding ArmGuard!
        let ((), delivered) = tokio::join!(
            async {
                tokio::time::timeout(Duration::from_secs(5), hook.reached.notified())
                    .await
                    .expect("worker entered arm_once holding ArmGuard");
                deadline.fire();
            },
            delivery.deliver_frame(
                &setup.plan.identity,
                &target.id,
                &mut lease,
                &frame,
                effect()
            ),
        );
        let FrameDelivery::Settled { receipt, .. } = delivered.unwrap() else {
            panic!("owner timeout must settle without blocking on worker's ArmGuard");
        };
        assert_eq!(
            receipt.unwrap().delivery,
            DeliveryOutcome::Rejected {
                reason: "delivery_deadline_before_dispatch".into()
            }
        );
        // Check exact Operation version proves WHICH side won create-only!
        let version = setup.server.memory.rows.lock().unwrap()[&op_row_id(&target.id, &op)].version;
        assert_eq!(
            version,
            if worker_commits_v1_first { 2 } else { 1 },
            "worker v1 -> owner settles v2; owner create-only -> v1 closed_without_prepare"
        );
        // Release surviving worker: late attempt MUST refuse and provider_sends MUST stay 0!
        hook.release.notify_one();
        let worker_res = tokio::time::timeout(Duration::from_secs(5), worker)
            .await
            .expect("worker finished")
            .unwrap();
        assert!(worker_res.is_err(), "late worker must refuse after close");
        assert_eq!(provider_sends.load(Ordering::SeqCst), 0);
        let record = ReplyStore(setup.journal().clone(), None)
            .load(&setup.plan, target)
            .await
            .unwrap();
        let rendered = serde_json::to_value(
            OperationStore(setup.journal().clone())
                .answer(&record, &ans)
                .await
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_answer_json(
            &rendered,
            "not_dispatched",
            "rejected",
            "refused_before_dispatch",
        );
    }

    // 2. Composed ReplyGate: failed write, lost ACK, and real Tokio worker abort poison ArmGuard.
    for mode in ["write_fail", "lost_ack", "abort"] {
        let setup = Setup::with_request(
            supported(),
            deferred_test_hooks::unique_request(&format!("arm-fault-mode-{mode}")),
        )
        .await;
        let lease = accepted(&setup).await;
        let target = setup.target();
        let store = ReplyStore(setup.journal().clone(), None);
        let (_, op, _, claim) = claim_answer(&setup, &store, mode).await;
        let scope = Scope::new(
            setup.journal().clone(),
            Capture::execution((*lease).clone(), Some((*claim).clone())),
        );
        let dg = DeliveryGate::new(
            setup.journal().clone(),
            &lease,
            setup.current.clone(),
            setup.plan.clone(),
            target.clone(),
            setup.current.channel.lock().unwrap().version,
            None,
        )
        .with_scope(scope.clone());
        let rg = ReplyGate::automatic(store, &claim, dg, target.launch.event.expires_at)
            .with_scope(scope);
        if mode == "abort" {
            let hook = deferred_test_hooks::install(&op, Point::BeforePrepare);
            let w = tokio::spawn({
                let rg = rg.clone();
                async move { rg.attempt().await }
            });
            tokio::time::timeout(Duration::from_secs(5), hook.reached.notified())
                .await
                .expect("worker parked in arm_once");
            w.abort();
            let _ = w.await;
        } else {
            let store_written = mode == "lost_ack";
            setup
                .server
                .fault(op_row_id(&target.id, &op), store_written, store_written);
            assert!(rg.attempt().await.is_err());
        }
        assert!(
            rg.attempt().await.is_err(),
            "{mode}: poisoned ReplyGate ArmGuard must refuse retry"
        );
    }

    // 3. Store-level lost create-only write fails closed & different claim.id returns LostLease.
    let setup = Setup::new(supported()).await;
    let store = ReplyStore(setup.journal().clone(), None);
    let (_, op, _, claim) = claim_answer(&setup, &store, "fault_item").await;
    setup
        .server
        .fault(op_row_id(&setup.target().id, &op), false, true);
    let err = store
        .finish_deferred(
            &claim,
            &receipt_for(DeliveryOutcome::Rejected {
                reason: "pre_send_refusal".into(),
            }),
            AnswerDispatch::NotDispatched,
        )
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        ExecutionError::Unavailable | ExecutionError::Uncertain
    ));

    let setup2 = Setup::new(supported()).await;
    let store2 = ReplyStore(setup2.journal().clone(), None);
    let ops2 = OperationStore(setup2.journal().clone());
    let (_, op2, _, claim2) = claim_answer(&setup2, &store2, "stale_claim").await;
    ops2.prepare_claim(&claim2).await.unwrap();
    setup2
        .server
        .change(&op_row_id(&setup2.target().id, &op2), |val| {
            val["claim"] = json!(uuid::Uuid::new_v4().to_string());
        });
    assert_eq!(
        store2
            .finish_deferred(
                &claim2,
                &receipt_for(DeliveryOutcome::Rejected {
                    reason: "stale".into()
                }),
                AnswerDispatch::NotDispatched,
            )
            .await
            .unwrap_err(),
        ExecutionError::LostLease
    );
}

#[tokio::test]
async fn unexpected_unknown_oversized_and_80_part_paged_winner_adoption() {
    // 1. Unexpected Unknown & oversized receipt (>16 KiB) stay Unknown + Indeterminate in AnswerReceiptResult!
    for (item_id, input, expected_reason) in [
        (
            "unexpected_unknown",
            receipt_for(DeliveryOutcome::Unknown {
                reason: "delivery_receipt_lost".into(),
            }),
            "delivery_receipt_lost",
        ),
        (
            "oversized_rejected",
            receipt_for(DeliveryOutcome::Rejected {
                reason: "x".repeat(20 * 1024),
            }),
            "reply_receipt_too_large",
        ),
    ] {
        let setup = Setup::new(supported()).await;
        let store = ReplyStore(setup.journal().clone(), None);
        let ops = OperationStore(setup.journal().clone());
        let (ans, _, _, claim) = claim_answer(&setup, &store, item_id).await;
        let (eff, _) = store
            .finish_deferred(&claim, &input, AnswerDispatch::NotDispatched)
            .await
            .unwrap();
        assert_eq!(
            eff.delivery,
            DeliveryOutcome::Unknown {
                reason: expected_reason.into()
            }
        );
        let record = store.load(&setup.plan, setup.target()).await.unwrap();
        let rendered =
            serde_json::to_value(ops.answer(&record, &ans).await.unwrap().unwrap()).unwrap();
        assert_answer_json(
            &rendered,
            "indeterminate",
            "unknown",
            "delivery_unconfirmed",
        );
    }

    // 2. Conflict readback adopts a prior 80-part PAGED terminal winner verbatim!
    let setup = Setup::new(supported()).await;
    let target = setup.target();
    let store = ReplyStore(setup.journal().clone(), None);
    let ops = OperationStore(setup.journal().clone());
    let (_, op, _, claim) = claim_answer(&setup, &store, "paged_winner").await;
    let ev = &target.launch.event;
    let mut big_winner = receipt_for(DeliveryOutcome::Confirmed {
        platform_message_id: Some("part-0".into()),
    });
    big_winner.message_parts = (0..80)
        .map(|index| {
            let payload: MessageRefPayload = serde_json::from_value(json!({
                "channel_id": ev.channel_id, "event_id": ev.event_id, "consumer": ev.consumer,
                "platform_message_id": (800 + index).to_string(), "route_id": "telegram:77:42"
            }))
            .unwrap();
            ConfirmedMessagePart {
                index,
                message_ref: MessageRef::seal(&payload, &fixture::keys()).unwrap(),
            }
        })
        .collect();
    let retained_winner = setup
        .journal()
        .receipts(&op, &setup.plan.identity.owner, setup.plan.retained_until)
        .retain(&big_winner)
        .await
        .unwrap();
    assert!(matches!(retained_winner, StoredReceipt::Paged { .. }));
    ops.prepare_claim(&claim).await.unwrap();
    let (partition, record, attempt) = claim.operation_parts();
    ops.finish(
        partition,
        record,
        attempt,
        &retained_winner,
        AnswerDispatch::Attempted,
    )
    .await
    .unwrap();
    let (adopted, adopted_stored) = store
        .finish_deferred(
            &claim,
            &receipt_for(DeliveryOutcome::Rejected {
                reason: "late_refusal".into(),
            }),
            AnswerDispatch::NotDispatched,
        )
        .await
        .unwrap();
    assert_eq!(adopted.delivery, big_winner.delivery);
    assert_eq!(adopted.message_parts.len(), 80);
    assert_eq!(
        storage::bytes(&adopted).unwrap(),
        storage::bytes(&big_winner).unwrap()
    );
    assert!(matches!(adopted_stored, StoredReceipt::Paged { .. }));
}

#[tokio::test]
async fn pre_gate_accepted_answers_settle_cleanly_for_expired_event_and_origin_sync() {
    for sync_origin in [false, true] {
        let mut request = deferred_test_hooks::unique_request(if sync_origin {
            "pre-gate-sync"
        } else {
            "pre-gate-exp"
        });
        if sync_origin {
            fixture::rewrite_ref(&mut request, |ev| {
                ev.reply = ReplyAddress::Sync {
                    waiter: "sync-origin-waiter".into(),
                };
            });
        }
        let setup = Setup::with_request(supported(), request)
            .await
            .with_turn_timeout(Duration::from_secs(3600));
        let target = setup.target();
        if !sync_origin {
            setup
                .server
                .memory
                .clock
                .store(target.launch.event.expires_at - 1, Ordering::SeqCst);
        }
        let mut lease = accepted(&setup).await;
        let (mut delivery, mut rx) = lane(&setup);
        delivery.journal.accepted_answer_receipts = true;
        if !sync_origin {
            let expires = target.launch.event.expires_at;
            let memory = setup.server.memory.clone();
            let id = target.id.clone();
            delivery.journal.clock = Arc::new(move || {
                let blob = memory.rows.lock().unwrap().get(&id).unwrap().blob.clone();
                let opened =
                    cmaeg_core::seal::open_interaction(&fixture::keys(), &id, &blob).unwrap();
                let state: TargetState = serde_json::from_slice(&opened.payload).unwrap();
                if state
                    .delivery
                    .is_some_and(|cp| matches!(cp.status, DeliveryStatus::Intent))
                {
                    memory.clock.store(expires, Ordering::SeqCst);
                    expires
                } else {
                    memory.clock.load(Ordering::SeqCst)
                }
            });
        }
        let ans = AcceptedAnswerIdentity {
            response_id: "resp_1".into(),
            item_id: if sync_origin { "sync_item" } else { "exp_item" }.into(),
        };
        let ReplayEffect::Reply(message) = effect() else {
            unreachable!()
        };
        let frame = answer_frame("resp_1", &ans.item_id, message.text.as_deref().unwrap());
        let (op, _) = ans.operation(target, &message).unwrap();
        let FrameDelivery::Settled { receipt, .. } = delivery
            .deliver_frame(
                &setup.plan.identity,
                &target.id,
                &mut lease,
                &frame,
                effect(),
            )
            .await
            .unwrap()
        else {
            panic!("pre-gate accepted answer must settle");
        };
        let row_version =
            setup.server.memory.rows.lock().unwrap()[&op_row_id(&target.id, &op)].version;
        if sync_origin {
            assert_eq!(receipt.unwrap().delivery, DeliveryOutcome::Unsupported);
            assert_eq!(row_version, 2);
        } else {
            assert_eq!(
                receipt.unwrap().delivery,
                DeliveryOutcome::Rejected {
                    reason: "event_ref_expired".into()
                }
            );
            assert_eq!(row_version, 1);
        }
        assert!(matches!(
            stored(&setup).await.delivery.unwrap().status,
            DeliveryStatus::Settled { receipt: Some(_) }
        ));
        let rendered = deferred_test_hooks::lookup_answer(&setup, &delivery, &ans).await;
        assert_answer_json(
            &rendered,
            "not_dispatched",
            "rejected",
            "refused_before_dispatch",
        );
        assert!(rx.try_recv().is_err());
    }
}
