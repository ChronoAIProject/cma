use super::{suppression_fixture::*, test_fixture::message};
use crate::{
    delivery::intents::DeliveryOutcome,
    ingress::routing_plan::fixture,
    interactions::whatsapp_flow::Phase as FormPhase,
    turns::routed::{
        scheduler::{Disposition, TargetExecutor},
        AnswerReceiptLookup, ExecutionError, FrameDelivery, Phase,
    },
};
use serde_json::json;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

fn primary_frame(sequence: u64, item_id: &str, text: &str) -> crate::providers::RecoveryEvent {
    let raw = json!({
        "type": "response.output_item.done",
        "sequence_number": sequence,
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
        response_id: "resp_accepted".into(),
        sequence_number: sequence,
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

fn mutate_channel(
    h: &SuppressionHarness,
    bump_version: bool,
    mutate: impl FnOnce(&mut serde_json::Value),
) {
    let keys = fixture::keys();
    let id = h.plan.identity.record_id.to_string();
    let mut channels = h.server.memory.channels.lock().unwrap();
    let row = channels.get_mut(&id).unwrap();
    let opened = cmaeg_core::seal::open_blob(&keys, &row.blob).unwrap();
    let mut value: serde_json::Value = serde_json::from_slice(&opened.payload).unwrap();
    mutate(&mut value);
    row.blob = cmaeg_core::seal::seal_blob(&keys, &serde_json::to_vec(&value).unwrap()).unwrap();
    if bump_version {
        row.version += 1;
    }
}

fn mark_timed_out(mem: &crate::ingress::routing_store::test_server::Memory, target_id: &str) {
    let keys = fixture::keys();
    let mut rows = mem.rows.lock().unwrap();
    let row = rows.get_mut(target_id).unwrap();
    let opened = cmaeg_core::seal::open_interaction(&keys, target_id, &row.blob).unwrap();
    let mut state: serde_json::Value = serde_json::from_slice(&opened.payload).unwrap();
    state["timed_out"] = json!(true);
    row.blob =
        cmaeg_core::seal::seal_interaction(&keys, target_id, &serde_json::to_vec(&state).unwrap())
            .unwrap();
    row.version += 1;
}

#[tokio::test]
async fn stale_preflight_different_and_same_keys_never_poison_settled_custody() {
    for declined in [true, false] {
        let h = SuppressionHarness::new(false).await;
        h.accept_turn().await;
        let (_card, selector) = h.prepare_ready().await;

        let entered = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        *h.management.inspect_pause.lock().unwrap() = Some((entered.clone(), release.clone()));
        let (tools_b, event_ref, caller, sel_b) = (
            h.instance_b.tools.clone(),
            h.event_ref.clone(),
            h.caller,
            selector.clone(),
        );
        let stale_b = tokio::spawn(async move {
            tools_b
                .reply_with_preparation(caller, &event_ref, message(), Some("key-b"), Some(&sel_b))
                .await
        });
        entered.notified().await;

        if declined {
            h.graph.reject.store(true, Ordering::SeqCst);
        }
        let res_a = h
            .commit_on(&h.instance_a, "key-a", &selector)
            .await
            .unwrap();
        assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
        assert!(matches!(
            (declined, &res_a.delivery),
            (true, DeliveryOutcome::Rejected { .. }) | (false, DeliveryOutcome::Confirmed { .. })
        ));
        let guard_version = h.server.memory.rows.lock().unwrap()[&h.guard_record_id()].version;

        // Stale Request B resumes with its old Prepared card and a different key.
        release.notify_one();
        let err_b = stale_b.await.unwrap().unwrap_err();
        assert_eq!(err_b.status, 409, "declined={declined}");
        assert_eq!(
            err_b.detail.as_deref(),
            Some("reply_idempotency_conflict"),
            "declined={declined}"
        );
        assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            h.server.memory.rows.lock().unwrap()[&h.guard_record_id()].version,
            guard_version,
            "competing different-key request must never create an unsettled claim"
        );

        let (executor_b, _, mut rx_b) = h.fresh_executor();
        let work = h.work();
        if declined {
            let (disposition, ()) = tokio::join!(executor_b.execute(&work), async {
                let reply = next_durable_reply(&mut rx_b).await;
                let _permit = reply.gate.attempt().await.unwrap();
                assert!(reply.gate.commit());
                reply
                    .receipt
                    .send(confirmed_receipt("auto-after-stale-b"))
                    .unwrap();
            });
            assert!(matches!(disposition, Disposition::Settled));
        } else {
            assert!(matches!(
                executor_b.execute(&work).await,
                Disposition::Settled
            ));
            assert!(rx_b.try_recv().is_err());
        }
        assert!(matches!(
            h.stored_target_state().await.phase,
            Phase::Completed {
                durable_cursor: Some(3),
                ..
            }
        ));
    }

    // Same-key and different-key concurrent submissions while Request A is in flight.
    let h = SuppressionHarness::new(false).await;
    h.accept_turn().await;
    let (_card, selector) = h.prepare_ready().await;
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    *h.graph.pause.lock().unwrap() = Some((entered.clone(), release.clone()));
    let (tools_a, event_ref, caller, sel_a) = (
        h.instance_a.tools.clone(),
        h.event_ref.clone(),
        h.caller,
        selector.clone(),
    );
    let inflight = tokio::spawn(async move {
        tools_a
            .reply_with_preparation(
                caller,
                &event_ref,
                message(),
                Some("same-key"),
                Some(&sel_a),
            )
            .await
    });
    entered.notified().await;

    let same_busy = h
        .commit_on(&h.instance_b, "same-key", &selector)
        .await
        .unwrap_err();
    assert_eq!(same_busy.status, 409);
    assert_eq!(
        same_busy.detail.as_deref(),
        Some("routed_reply_in_progress")
    );
    let diff_conflict = h
        .commit_on(&h.instance_b, "other-key", &selector)
        .await
        .unwrap_err();
    assert_eq!(diff_conflict.status, 409);
    assert_eq!(
        diff_conflict.detail.as_deref(),
        Some("reply_idempotency_conflict")
    );
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);

    release.notify_one();
    let winner = inflight.await.unwrap().unwrap();
    let replay = h
        .commit_on(&h.instance_b, "same-key", &selector)
        .await
        .unwrap();
    assert_eq!(replay.message_ref, winner.message_ref);
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn accepted_primary_answer_and_whatsapp_form_both_winner_orders() {
    // Order 1: Confirmed WhatsApp form wins first; marked primary_v1 auto-final is suppressed
    // and records a durable NotDispatched/Rejected accepted-answer receipt.
    let mut h = SuppressionHarness::new(false).await;
    h.enable_primary_answers();
    h.http.memory.lock().unwrap().config.replay_frames = Some(vec![
        json!({"type":"response.created","sequence_number":0,"response":{"id":"resp_accepted","object":"response","status":"queued","conversation":{"id":"agt_native"},"metadata":{},"output":[]}}),
        json!({"type":"response.output_item.done","sequence_number":1,"output_index":0,"item":{"id":"primary_1","type":"message","role":"assistant","cmaeg_delivery":"primary_v1","content":[{"type":"output_text","text":"primary answer"}]}}),
        json!({"type":"response.completed","sequence_number":2,"response":{"id":"resp_accepted","object":"response","status":"completed","conversation":{"id":"agt_native"},"metadata":{},"output":[]}}),
    ]);
    h.accept_turn().await;
    let (_card, selector) = h.prepare_ready().await;

    let form_receipt = h
        .commit_on(&h.instance_a, "form-wins", &selector)
        .await
        .unwrap();
    assert!(matches!(
        form_receipt.delivery,
        DeliveryOutcome::Confirmed { .. }
    ));
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);

    let (executor_b, _, mut rx_b) = h.fresh_executor();
    assert!(matches!(
        executor_b.execute(&h.work()).await,
        Disposition::Settled
    ));
    assert!(
        rx_b.try_recv().is_err(),
        "confirmed form must suppress marked primary_v1 answer"
    );
    assert!(matches!(
        h.stored_target_state().await.phase,
        Phase::Completed {
            durable_cursor: Some(2),
            ..
        }
    ));
    let channel = h
        .resolver
        .resolve_current(h.plan.identity.channel_id.as_str())
        .await
        .unwrap();
    let lookup = |item_id: &str| AnswerReceiptLookup {
        channel_id: channel.id.clone(),
        binding_id: h.target().launch.provider.binding_id.clone(),
        event_id: h.plan.identity.event_id.clone(),
        response_id: "resp_accepted".into(),
        item_id: item_id.into(),
    };
    let receipt = h
        .instance_b
        .routed
        .accepted_answer_receipt(h.caller, &channel, lookup("primary_1"))
        .await
        .unwrap()
        .expect("durable refusal receipt required");
    let rendered = serde_json::to_value(&receipt.result).unwrap();
    assert_eq!(rendered["dispatch"], "not_dispatched");
    assert_eq!(rendered["outcome"], "rejected");
    assert_eq!(rendered["reason"], "refused_before_dispatch");
    assert!(matches!(
        h.instance_b
            .routed
            .accepted_answer_receipt(h.caller, &channel, lookup("wrong_item"))
            .await,
        Err(ExecutionError::IdempotencyConflict)
    ));

    // Order 2: Marked primary_v1 wins first; form is blocked while in flight, after confirm
    // before close, and after terminal close (0 form HTTP, card remains Prepared).
    let mut h = SuppressionHarness::new(false).await;
    h.enable_primary_answers();
    h.accept_turn().await;
    let (card, selector) = h.prepare_ready().await;
    let (mut lease, _) = h.claim_accepted().await;
    let frame = primary_frame(1, "primary_2", "primary wins");
    let target_id = h.target().id.clone();
    let (tools_a, event_ref, caller, graph) = (
        h.instance_a.tools.clone(),
        h.event_ref.clone(),
        h.caller,
        h.graph.clone(),
    );
    let (auto_res, ()) = tokio::join!(
        h.instance_b.delivery.deliver_frame(
            &h.plan.identity,
            &target_id,
            &mut lease,
            &frame,
            auto_final_effect(),
        ),
        async {
            let reply = next_durable_reply(&mut h.instance_b.rx).await;
            let err = tools_a
                .reply_with_preparation(
                    caller,
                    &event_ref,
                    message(),
                    Some("form-loses-inflight"),
                    Some(&selector),
                )
                .await
                .unwrap_err();
            assert_eq!(err.status, 409);
            assert_eq!(graph.calls.load(Ordering::SeqCst), 0);
            let _permit = reply.gate.attempt().await.unwrap();
            assert!(reply.gate.commit());
            reply
                .receipt
                .send(confirmed_receipt("primary-msg-1"))
                .unwrap();
        }
    );
    assert!(matches!(
        auto_res.unwrap(),
        FrameDelivery::Settled {
            receipt: Some(_),
            ..
        }
    ));

    // Confirmed primary_v1 before terminal close still blocks form before HTTP.
    let err_before_close = h
        .commit_on(&h.instance_a, "form-loses-confirmed", &selector)
        .await
        .unwrap_err();
    assert_eq!(err_before_close.status, 400);
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 0);
    let (stored_card, _) = h.store.load_whatsapp_flow(&card.id).await.unwrap();
    assert!(matches!(
        stored_card.native_whatsapp_flow.as_ref().unwrap().phase,
        FormPhase::Prepared
    ));
    let channel = h
        .resolver
        .resolve_current(h.plan.identity.channel_id.as_str())
        .await
        .unwrap();
    let primary_receipt = h
        .instance_b
        .routed
        .accepted_answer_receipt(
            h.caller,
            &channel,
            AnswerReceiptLookup {
                channel_id: channel.id.clone(),
                binding_id: h.target().launch.provider.binding_id.clone(),
                event_id: h.plan.identity.event_id.clone(),
                response_id: "resp_accepted".into(),
                item_id: "primary_2".into(),
            },
        )
        .await
        .unwrap()
        .unwrap();
    let rendered = serde_json::to_value(&primary_receipt.result).unwrap();
    assert_eq!(rendered["dispatch"], "attempted");
    assert_eq!(rendered["outcome"], "confirmed");
    assert_eq!(rendered["reason"], "platform_confirmed");
}

fn arm_after_write(
    mem: Arc<crate::ingress::routing_store::test_server::Memory>,
    remaining: usize,
    action: Arc<dyn Fn() + Send + Sync>,
) {
    let mem_inner = mem.clone();
    *mem.after_write.lock().unwrap() = Some(Arc::new(move || {
        if remaining <= 1 {
            action();
        } else {
            arm_after_write(mem_inner.clone(), remaining - 1, action.clone());
        }
    }));
}

#[tokio::test]
async fn revocation_and_turn_timeout_after_preflight_refuse_before_http() {
    for (case, trigger_at_write, expected_status) in [
        ("version_after_admit", 2usize, 403u16),
        ("version_after_attempted", 3usize, 403u16),
        ("caller_revoked_after_admit", 2usize, 403u16),
        ("timeout_after_admit", 2usize, 410u16),
        ("timeout_after_attempted", 3usize, 410u16),
    ] {
        let h = SuppressionHarness::new(false).await;
        h.accept_turn().await;
        let (_card, selector) = h.prepare_ready().await;

        let fired = Arc::new(AtomicBool::new(false));
        let mem = h.server.memory.clone();
        let chan_id = h.plan.identity.record_id.to_string();
        let target_id = h.target().id.clone();
        let f = fired.clone();
        let action: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            if !f.swap(true, Ordering::SeqCst) {
                let keys = fixture::keys();
                match case {
                    "version_after_admit" | "version_after_attempted" => {
                        let mut channels = mem.channels.lock().unwrap();
                        channels.get_mut(&chan_id).unwrap().version += 1;
                    }
                    "caller_revoked_after_admit" => {
                        let mut channels = mem.channels.lock().unwrap();
                        let row = channels.get_mut(&chan_id).unwrap();
                        let opened = cmaeg_core::seal::open_blob(&keys, &row.blob).unwrap();
                        let mut v: serde_json::Value =
                            serde_json::from_slice(&opened.payload).unwrap();
                        v["secrets"]["agent_key"] = json!("rotated-secret-key-revoking-caller");
                        row.blob =
                            cmaeg_core::seal::seal_blob(&keys, &serde_json::to_vec(&v).unwrap())
                                .unwrap();
                        row.version += 1;
                    }
                    "timeout_after_admit" | "timeout_after_attempted" => {
                        mark_timed_out(&mem, &target_id);
                    }
                    _ => unreachable!(),
                }
            }
        });
        arm_after_write(h.server.memory.clone(), trigger_at_write, action);

        let err = h
            .commit_on(&h.instance_a, &format!("k-{case}"), &selector)
            .await
            .unwrap_err();
        *h.server.memory.after_write.lock().unwrap() = None;
        assert!(fired.load(Ordering::SeqCst), "hook must fire for {case}");
        assert_eq!(err.status, expected_status, "case={case} err={err:?}");
        assert_eq!(
            h.graph.calls.load(Ordering::SeqCst),
            0,
            "ReplyGate must block customer HTTP for {case}"
        );
    }

    let h = SuppressionHarness::new(false).await;
    h.accept_turn().await;
    mutate_channel(&h, true, |_| {});
}
