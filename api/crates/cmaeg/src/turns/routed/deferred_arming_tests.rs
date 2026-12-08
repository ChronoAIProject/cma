use super::{
    answer_dispatch::AnswerDispatch,
    deferred_test_hooks::{self, answer_frame, op_row_id, Point},
    delivery_gate::{CancelSend, DeliveryGate},
    delivery_tests::{accepted, command, effect, lane, stored},
    live_scope::{Capture, Scope},
    test_support::{fixture, supported, Setup},
    tool_reply_gate::ReplyGate,
    tool_reply_store::{Admission, ReplyStore},
    *,
};
use crate::{
    auth::AgentCaller,
    delivery::{
        durable::receipt_for,
        gate::SendGate,
        intents::{ConfirmedMessagePart, DeliveryOutcome},
    },
};
use cmaeg_core::{ids::MessageRef, seal::MessageRefPayload};
use serde_json::json;
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::sync::Notify;

fn part_zero(setup: &Setup) -> ConfirmedMessagePart {
    let ev = &setup.target().launch.event;
    let payload: MessageRefPayload = serde_json::from_value(json!({
        "channel_id": ev.channel_id, "event_id": ev.event_id, "consumer": ev.consumer,
        "platform_message_id": "part-0-id", "route_id": "telegram:77:42"
    }))
    .unwrap();
    ConfirmedMessagePart {
        index: 0,
        message_ref: MessageRef::seal(&payload, &fixture::keys()).unwrap(),
    }
}

#[tokio::test]
async fn composed_reply_gate_commit_before_attempt_final_live_to_grant_both_orders() {
    for close_first in [true, false] {
        let setup = Setup::with_request(
            supported(),
            deferred_test_hooks::unique_request(if close_first {
                "reply-gate-close"
            } else {
                "reply-gate-grant"
            }),
        )
        .await;
        let lease = accepted(&setup).await;
        let target = setup.target();
        let store = ReplyStore(setup.journal().clone(), None);
        let answer = AcceptedAnswerIdentity {
            response_id: "resp_1".into(),
            item_id: if close_first { "rg_close" } else { "rg_grant" }.into(),
        };
        let ReplayEffect::Reply(message) = effect() else {
            unreachable!()
        };
        let (operation, digest) = answer.operation(target, &message).unwrap();
        let Admission::Claimed(claim) = store
            .admit_keyed_answer(
                &setup.plan,
                target,
                (operation.clone(), digest, Some(&answer)),
            )
            .await
            .unwrap()
        else {
            panic!("expected claim");
        };
        assert!(!setup
            .server
            .memory
            .rows
            .lock()
            .unwrap()
            .contains_key(&op_row_id(&target.id, &operation)));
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
        let rg = ReplyGate::automatic(
            store.clone(),
            &claim,
            dg.clone(),
            target.launch.event.expires_at,
        )
        .with_scope(scope);

        let provider_sends = Arc::new(AtomicUsize::new(0));
        if close_first {
            // Pause worker AFTER arm_once + final live()==true, IMMEDIATELY BEFORE grant_permit()!
            let hook = deferred_test_hooks::install(&operation, Point::BeforeGrantPermit);
            let worker = tokio::spawn({
                let (rg, sends) = (rg.clone(), provider_sends.clone());
                async move {
                    assert!(rg.commit(), "Category B commit succeeds before attempt");
                    let permit = rg.attempt().await?;
                    sends.fetch_add(1, Ordering::SeqCst);
                    Ok::<_, crate::delivery::gate::GateRefusal>(permit)
                }
            });
            tokio::time::timeout(Duration::from_secs(5), hook.reached.notified())
                .await
                .expect("worker reached BeforeGrantPermit after live()==true");
            // Operation(v1) is already durably armed and live() already returned true!
            assert_eq!(
                setup.server.memory.rows.lock().unwrap()[&op_row_id(&target.id, &operation)]
                    .version,
                1
            );
            let dispatch = dg.close_deferred();
            assert_eq!(dispatch, AnswerDispatch::NotDispatched);
            hook.release.notify_one();
            let attempt_res = tokio::time::timeout(Duration::from_secs(5), worker)
                .await
                .expect("worker exited")
                .unwrap();
            assert!(
                attempt_res.is_err(),
                "grant_permit must refuse CLOSED even after live()==true"
            );
            assert_eq!(provider_sends.load(Ordering::SeqCst), 0);
            let (eff, _) = store
                .finish_deferred(
                    &claim,
                    &receipt_for(DeliveryOutcome::Unknown {
                        reason: "delivery_deadline".into(),
                    }),
                    dispatch,
                )
                .await
                .unwrap();
            assert_eq!(
                eff.delivery,
                DeliveryOutcome::Rejected {
                    reason: "delivery_deadline_before_dispatch".into()
                }
            );
            assert_eq!(
                setup.server.memory.rows.lock().unwrap()[&op_row_id(&target.id, &operation)]
                    .version,
                2
            );
        } else {
            // Grant-first: worker passes commit() + attempt() (grant_permit wins), then owner closes.
            let granted = Arc::new(Notify::new());
            let release = Arc::new(Notify::new());
            let worker = tokio::spawn({
                let (rg, sends, granted, release) = (
                    rg.clone(),
                    provider_sends.clone(),
                    granted.clone(),
                    release.clone(),
                );
                async move {
                    assert!(rg.commit());
                    let _permit = rg.attempt().await.unwrap();
                    granted.notify_one();
                    release.notified().await;
                    sends.fetch_add(1, Ordering::SeqCst);
                }
            });
            tokio::time::timeout(Duration::from_secs(5), granted.notified())
                .await
                .expect("worker granted permit");
            assert_eq!(dg.close_deferred(), AnswerDispatch::Attempted);
            release.notify_one();
            tokio::time::timeout(Duration::from_secs(5), worker)
                .await
                .expect("worker finished")
                .unwrap();
            assert_eq!(provider_sends.load(Ordering::SeqCst), 1);
        }
    }
}

#[tokio::test]
async fn actual_owner_timeout_post_arm_and_surviving_worker_late_commit_refused() {
    let setup = Setup::with_request(
        supported(),
        deferred_test_hooks::unique_request("cat-a-timeout"),
    )
    .await;
    let mut lease = accepted(&setup).await;
    let target = setup.target();
    let (mut delivery, mut rx) = lane(&setup);
    delivery.journal.accepted_answer_receipts = true;
    let answer = AcceptedAnswerIdentity {
        response_id: "resp_1".into(),
        item_id: "cat_a_timeout".into(),
    };
    let ReplayEffect::Reply(message) = effect() else {
        unreachable!()
    };
    let frame = answer_frame("resp_1", &answer.item_id, message.text.as_deref().unwrap());
    let (operation, _) = answer.operation(target, &message).unwrap();
    let deadline = deferred_test_hooks::arm_deadline(&operation);

    let armed = Arc::new(Notify::new());
    let resume = Arc::new(Notify::new());
    let provider_sends = Arc::new(AtomicUsize::new(0));
    let worker = tokio::spawn({
        let (armed, resume, sends) = (armed.clone(), resume.clone(), provider_sends.clone());
        async move {
            let reply = tokio::time::timeout(Duration::from_secs(5), command(&mut rx))
                .await
                .expect("command arrived");
            let _permit = reply.gate.attempt().await.unwrap();
            armed.notify_one();
            // Park surviving worker BEFORE commit() while deliver_frame's real timeout fires!
            resume.notified().await;
            let committed = reply.gate.commit();
            if committed {
                sends.fetch_add(1, Ordering::SeqCst);
            }
            committed
        }
    });

    let ((), outcome) = tokio::join!(
        async {
            tokio::time::timeout(Duration::from_secs(5), armed.notified())
                .await
                .expect("worker armed before timeout");
            deadline.fire();
        },
        delivery.deliver_frame(
            &setup.plan.identity,
            &target.id,
            &mut lease,
            &frame,
            effect(),
        ),
    );
    let outcome = outcome.unwrap();
    let FrameDelivery::Settled { receipt, .. } = outcome else {
        panic!("pre-commit timeout must settle as normalized rejection");
    };
    assert_eq!(
        receipt.unwrap().delivery,
        DeliveryOutcome::Rejected {
            reason: "delivery_deadline_before_dispatch".into()
        }
    );
    assert!(matches!(
        stored(&setup).await.delivery.unwrap().status,
        DeliveryStatus::Settled { receipt: Some(r) }
            if r.delivery == DeliveryOutcome::Rejected {
                reason: "delivery_deadline_before_dispatch".into()
            }
    ));
    let channel = setup.current.channel.lock().unwrap().clone();
    let lookup = delivery
        .tool_replies()
        .accepted_answer_receipt(
            AgentCaller {
                key_hash: channel.agent_key_hash,
            },
            &channel,
            AnswerReceiptLookup {
                channel_id: channel.id.clone(),
                binding_id: target.launch.provider.binding_id.clone(),
                event_id: setup.plan.identity.event_id.clone(),
                response_id: answer.response_id.clone(),
                item_id: answer.item_id.clone(),
            },
        )
        .await
        .unwrap()
        .unwrap()
        .result;
    let rendered = serde_json::to_value(lookup).unwrap();
    assert_eq!(rendered["dispatch"], "not_dispatched");
    assert_eq!(rendered["outcome"], "rejected");
    assert_eq!(rendered["reason"], "refused_before_dispatch");

    // Resume surviving worker after owner closure: late commit() MUST fail and 0 HTTP sent!
    resume.notify_one();
    let committed = tokio::time::timeout(Duration::from_secs(5), worker)
        .await
        .expect("surviving worker finished")
        .unwrap();
    assert!(!committed, "surviving worker late commit() must be refused");
    assert_eq!(provider_sends.load(Ordering::SeqCst), 0);

    // Positive controls: committed timeout and multipart part-1 failure stay Attempted.
    for multipart in [false, true] {
        let setup = Setup::with_request(
            supported(),
            fixture::request(
                |v| v["routing"]["default_targets"] = json!(["default"]),
                fixture::message("cat-a-pos"),
            ),
        )
        .await;
        let mut lease = accepted(&setup).await;
        let target = setup.target();
        let (mut delivery, mut rx) = lane(&setup);
        delivery.journal.accepted_answer_receipts = true;
        let ans = AcceptedAnswerIdentity {
            response_id: "resp_1".into(),
            item_id: if multipart { "pos_mp" } else { "pos_dl" }.into(),
        };
        let frame = answer_frame("resp_1", &ans.item_id, message.text.as_deref().unwrap());
        let (res, ()) = tokio::join!(
            delivery.deliver_frame(
                &setup.plan.identity,
                &target.id,
                &mut lease,
                &frame,
                effect()
            ),
            async {
                let reply = tokio::time::timeout(Duration::from_secs(5), command(&mut rx))
                    .await
                    .expect("command");
                let _p0 = reply.gate.attempt().await.unwrap();
                assert!(reply.gate.commit());
                if multipart {
                    let _p1 = reply.gate.attempt().await.unwrap();
                    let mut partial = receipt_for(DeliveryOutcome::Rejected {
                        reason: "part_1_rejected".into(),
                    });
                    partial.message_parts = vec![part_zero(&setup)];
                    reply.receipt.send(partial).unwrap();
                } else {
                    reply
                        .receipt
                        .send(receipt_for(DeliveryOutcome::Unknown {
                            reason: "delivery_deadline".into(),
                        }))
                        .unwrap();
                }
            }
        );
        assert!(matches!(res.unwrap(), FrameDelivery::Unknown));
        let channel = setup.current.channel.lock().unwrap().clone();
        let rendered = serde_json::to_value(
            delivery
                .tool_replies()
                .accepted_answer_receipt(
                    AgentCaller {
                        key_hash: channel.agent_key_hash,
                    },
                    &channel,
                    AnswerReceiptLookup {
                        channel_id: channel.id.clone(),
                        binding_id: target.launch.provider.binding_id.clone(),
                        event_id: setup.plan.identity.event_id.clone(),
                        response_id: ans.response_id.clone(),
                        item_id: ans.item_id.clone(),
                    },
                )
                .await
                .unwrap()
                .unwrap()
                .result,
        )
        .unwrap();
        assert_eq!(rendered["dispatch"], "attempted");
        assert_eq!(rendered["outcome"], "unknown");
        assert_eq!(
            rendered["reason"],
            if multipart {
                "partial_delivery"
            } else {
                "delivery_unconfirmed"
            }
        );
    }
}

#[tokio::test]
async fn scope_renewal_and_post_await_live_check_enforce_fresh_claim_and_expiry() {
    let setup = Setup::new(supported()).await;
    let lease = accepted(&setup).await;
    let target = setup.target();
    let store = ReplyStore(setup.journal().clone(), None);
    let answer = AcceptedAnswerIdentity {
        response_id: "resp_1".into(),
        item_id: "item_renew".into(),
    };
    let ReplayEffect::Reply(message) = effect() else {
        unreachable!()
    };
    let (operation, digest) = answer.operation(target, &message).unwrap();
    let Admission::Claimed(old_claim) = store
        .admit_keyed_answer(
            &setup.plan,
            target,
            (operation.clone(), digest, Some(&answer)),
        )
        .await
        .unwrap()
    else {
        panic!("expected claim");
    };
    let mut renewed = (*old_claim).clone();
    setup.server.memory.clock.fetch_add(10, Ordering::SeqCst);
    store.renew(&mut renewed).await.unwrap();
    assert!(renewed.until() > old_claim.until());
    let scope = Scope::new(
        setup.journal().clone(),
        Capture::execution((*lease).clone(), Some(renewed)),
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
    let _cancel = CancelSend(dg.clone());
    let rg = ReplyGate::automatic(
        store,
        &old_claim,
        dg.clone(),
        target.launch.event.expires_at,
    )
    .with_scope(scope);

    let clock = setup.server.memory.clock.clone();
    *setup.server.memory.after_write.lock().unwrap() = Some(Arc::new(move || {
        clock.fetch_add(60, Ordering::SeqCst);
    }));
    assert!(rg.attempt().await.is_err());
    *setup.server.memory.after_write.lock().unwrap() = None;
    assert_eq!(dg.close_deferred(), AnswerDispatch::NotDispatched);
}
