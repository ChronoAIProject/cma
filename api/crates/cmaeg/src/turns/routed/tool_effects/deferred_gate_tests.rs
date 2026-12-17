use super::{
    gate::Gate,
    model::{Payload, State},
    *,
};
use crate::{
    delivery::{durable::receipt_for, gate::SendGate, intents::DeliveryOutcome},
    turns::routed::{
        answer_dispatch::{AnswerDispatch, ArmGuard},
        deferred_test_hooks::{self, Point},
        delivery_tests::{accepted, command, effect, lane},
        live_scope::{Capture, Scope},
        storage,
        test_support::{fixture, recovery_frame, supported, Setup},
        tool_reply_store::{Admission, ReplyStore},
        FrameDelivery, ReplayEffect,
    },
};
use cmaeg_core::seal::ReplyTargetPayload;
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::sync::Notify;

fn op_row_id(target_id: &str, operation: &str) -> String {
    storage::identifier(&("ordinary_route_tool_operation_v1", target_id, operation))
}

async fn setup_delayed_gate(item_id: &str, key_byte: u8) -> (Setup, Arc<Gate>, String) {
    let setup = Setup::with_request(
        supported(),
        deferred_test_hooks::unique_request(&format!("delayed-gate-{item_id}")),
    )
    .await;
    let lease = accepted(&setup).await;
    let body = setup.journal().body(&lease).await.unwrap();
    let event = super::super::test_support::event(&body);
    let target = setup.target();
    let caller = {
        let mut cur = setup.current.channel.lock().unwrap();
        Arc::get_mut(&mut cur).unwrap().consumer_keys =
            vec![(target.launch.consumer.clone(), [key_byte; 32])];
        AgentCaller {
            key_hash: [key_byte; 32],
        }
    };
    let (delivery, _rx) = lane(&setup);
    let mut tools = delivery.tool_replies();
    tools.journal.accepted_answer_receipts = true;
    let tools = Arc::new(tools);
    let ReplayEffect::Reply(msg) = effect() else {
        unreachable!()
    };
    let answer = AcceptedAnswerIdentity {
        response_id: "resp_1".into(),
        item_id: item_id.into(),
    };
    let payload = Payload {
        capability: ReplyTargetPayload {
            v: 1,
            provider: target.launch.provider.slug.clone(),
            binding_id: target.launch.provider.binding_id.clone(),
            agent_key_hash: caller.key_hash,
            issued_at: fixture::NOW,
            expires_at: fixture::NOW + 600,
            event,
        },
        caller: caller.key_hash,
        message: (*msg).clone(),
    };
    let (operation, content_hash) = answer.operation(target, &msg).unwrap();
    let bytes = storage::bytes(&payload).unwrap();
    let mut root = model::Root {
        kind: model::KIND.into(),
        id: model::work_id(&operation),
        identity: setup.plan.identity.clone(),
        admission: setup.plan.admission_id.clone(),
        target: target.id.clone(),
        request_hash: setup.plan.request_hash.clone(),
        retained_until: setup.plan.retained_until,
        operation,
        content_hash,
        payload_hash: storage::hash(&bytes),
        bytes: bytes.len(),
        expires_at: payload.capability.expires_at,
        answer: Some(answer.clone()),
        state: State::Sending,
        version: 1,
    };
    root.version = tools
        .journal
        .write(
            &root.id,
            &root.identity.owner,
            root.retained_until,
            &root,
            None,
        )
        .await
        .unwrap();
    let replies = ReplyStore(tools.journal.clone(), None);
    let Admission::Claimed(claim) = replies
        .admit_delayed_answer(
            &setup.plan,
            target,
            root.operation.clone(),
            root.content_hash.clone(),
            &answer,
        )
        .await
        .unwrap()
    else {
        panic!("expected delayed answer claim");
    };
    assert!(!setup
        .server
        .memory
        .rows
        .lock()
        .unwrap()
        .contains_key(&op_row_id(&target.id, &root.operation)));
    let op = root.operation.clone();
    let scope = Scope::new(tools.journal.clone(), Capture::reply(*claim));
    let gate = Arc::new(Gate {
        tools,
        plan: setup.plan.clone(),
        target: target.clone(),
        payload,
        root,
        scope,
        channel_version: setup.current.channel.lock().unwrap().version,
        deadline: tokio::time::Instant::now() + Duration::from_secs(20),
        boundary: Default::default(),
        arm_guard: Some(ArmGuard::default()),
    });
    (setup, gate, op)
}

#[tokio::test]
async fn delayed_tool_gate_commit_before_attempt_final_live_to_grant_both_orders_and_poison() {
    for close_first in [true, false] {
        let (setup, gate, op) = setup_delayed_gate(
            if close_first {
                "delayed_rg_close"
            } else {
                "delayed_rg_grant"
            },
            7,
        )
        .await;
        let provider_sends = Arc::new(AtomicUsize::new(0));
        if close_first {
            // Pause delayed Gate AFTER arm_once + final live()==true, IMMEDIATELY BEFORE grant_permit()!
            let hook = deferred_test_hooks::install(&op, Point::BeforeGrantPermit);
            let worker = tokio::spawn({
                let (gate, sends) = (gate.clone(), provider_sends.clone());
                async move {
                    assert!(gate.commit(), "Category B commit succeeds before attempt");
                    let permit = gate.attempt().await?;
                    sends.fetch_add(1, Ordering::SeqCst);
                    Ok::<_, crate::delivery::gate::GateRefusal>(permit)
                }
            });
            tokio::time::timeout(Duration::from_secs(5), hook.reached.notified())
                .await
                .expect("delayed Gate reached BeforeGrantPermit after live()==true");
            assert_eq!(
                setup.server.memory.rows.lock().unwrap()[&op_row_id(&setup.target().id, &op)]
                    .version,
                1
            );
            assert_eq!(
                gate.boundary.close_deferred(),
                AnswerDispatch::NotDispatched
            );
            hook.release.notify_one();
            let res = tokio::time::timeout(Duration::from_secs(5), worker)
                .await
                .expect("worker finished")
                .unwrap();
            assert!(
                res.is_err(),
                "delayed Gate grant_permit must refuse CLOSED after live()==true"
            );
            assert_eq!(provider_sends.load(Ordering::SeqCst), 0);
        } else {
            let granted = Arc::new(Notify::new());
            let release = Arc::new(Notify::new());
            let worker = tokio::spawn({
                let (gate, sends, granted, release) = (
                    gate.clone(),
                    provider_sends.clone(),
                    granted.clone(),
                    release.clone(),
                );
                async move {
                    assert!(gate.commit());
                    let _permit = gate.attempt().await.unwrap();
                    granted.notify_one();
                    release.notified().await;
                    sends.fetch_add(1, Ordering::SeqCst);
                }
            });
            tokio::time::timeout(Duration::from_secs(5), granted.notified())
                .await
                .expect("delayed Gate granted permit");
            assert_eq!(gate.boundary.close_deferred(), AnswerDispatch::Attempted);
            release.notify_one();
            tokio::time::timeout(Duration::from_secs(5), worker)
                .await
                .expect("worker finished")
                .unwrap();
            assert_eq!(provider_sends.load(Ordering::SeqCst), 1);
        }
    }

    // Fault during delayed Gate::attempt() poisons ArmGuard so retries refuse.
    let (setup, gate, op) = setup_delayed_gate("delayed_gate_poison", 8).await;
    setup
        .server
        .fault(op_row_id(&setup.target().id, &op), false, true);
    assert!(gate.attempt().await.is_err());
    assert!(gate.attempt().await.is_err());
    assert_eq!(
        gate.boundary.close_deferred(),
        AnswerDispatch::NotDispatched
    );
}

#[tokio::test]
async fn exclusions_non_answer_keyed_tools_and_flag_off_auto_reply_stay_unchanged() {
    let setup = Setup::new(supported()).await;
    let target = setup.target();
    let store = ReplyStore(setup.journal().clone(), None);
    for (delayed, label) in [
        (false, b"imm-non-ans".as_slice()),
        (true, b"del-non-ans".as_slice()),
    ] {
        let op = storage::hash(label);
        let hash = storage::hash(b"payload");
        let adm = if delayed {
            store
                .admit_delayed(&setup.plan, target, op.clone(), hash)
                .await
                .unwrap()
        } else {
            store
                .admit_keyed(&setup.plan, target, op.clone(), hash)
                .await
                .unwrap()
        };
        let Admission::Claimed(c) = adm else {
            panic!("expected claim");
        };
        assert!(!c.is_accepted_answer());
        assert_eq!(
            setup.server.memory.rows.lock().unwrap()[&op_row_id(&target.id, &op)].version,
            1
        );
        store
            .finish(
                &c,
                &receipt_for(DeliveryOutcome::Rejected {
                    reason: "done".into(),
                }),
            )
            .await
            .unwrap();
    }

    let setup_off = Setup::new(supported()).await;
    let mut lease = accepted(&setup_off).await;
    let (delivery, mut rx) = lane(&setup_off);
    assert!(!delivery.journal.accepted_answer_receipts);
    let frame = recovery_frame("resp_1", 0, false);
    let (done_tx, done_rx) = tokio::sync::oneshot::channel();
    let (res, ()) = tokio::join!(
        async {
            let r = delivery
                .deliver_frame(
                    &setup_off.plan.identity,
                    &setup_off.target().id,
                    &mut lease,
                    &frame,
                    effect(),
                )
                .await;
            let _ = done_tx.send(());
            r
        },
        async {
            tokio::select! {
                reply = command(&mut rx) => {
                    let _permit = reply.gate.attempt().await.unwrap();
                    assert!(reply.gate.commit());
                    reply.receipt.send(receipt_for(DeliveryOutcome::Confirmed {
                        platform_message_id: Some("flag-off-ok".into()),
                    })).unwrap();
                }
                _ = done_rx => {}
            }
        }
    );
    assert!(matches!(res.unwrap(), FrameDelivery::Settled { .. }));
}
