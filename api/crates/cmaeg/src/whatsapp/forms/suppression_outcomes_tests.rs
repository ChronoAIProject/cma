use super::{suppression_fixture::*, test_fixture::message};
use crate::{
    delivery::intents::DeliveryOutcome,
    turns::routed::{
        scheduler::{Disposition, TargetExecutor},
        FrameDelivery, Phase, ToolReplyStatus,
    },
};
use cmaeg_core::problem::ProblemCode;
use std::sync::atomic::Ordering;

#[tokio::test]
async fn binding_and_tampering_rejections_occur_before_reservation_or_send() {
    let h = SuppressionHarness::new(false).await;
    h.accept_turn().await;

    // Missing preparation fails before ReplyStore reservation.
    let missing = h
        .commit_on(
            &h.instance_a,
            "k-missing",
            &uuid::Uuid::new_v4().to_string(),
        )
        .await
        .unwrap_err();
    assert_eq!(missing.status, 403);
    assert_eq!(
        missing.detail.as_deref(),
        Some("whatsapp_form_authority_revoked")
    );
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 0);

    // Prepare form without advancing asset -> Pending fails before reservation.
    let prep = h
        .instance_a
        .tools
        .prepare_form_reply(h.caller, &h.event_ref, message(), "prep-key")
        .await
        .unwrap();
    let (card, _) = h
        .store
        .load_whatsapp_flow(&prep.preparation_id)
        .await
        .unwrap();
    let selector = card
        .native_whatsapp_flow
        .as_ref()
        .unwrap()
        .preparation_ref
        .clone();
    let pending = h
        .commit_on(&h.instance_a, "k-pending", &selector)
        .await
        .unwrap_err();
    assert_eq!(pending.status, 409);
    assert_eq!(
        pending.detail.as_deref(),
        Some("whatsapp_form_preparation_pending")
    );
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 0);

    // Advance asset to Ready.
    let asset_id = &card.native_whatsapp_flow.as_ref().unwrap().asset_registry;
    for _ in 0..5 {
        h.forms.provisioner.advance(asset_id).await.unwrap();
    }

    // Changed selector rejected before send.
    let wrong_selector = h
        .commit_on(&h.instance_a, "k-1", &uuid::Uuid::new_v4().to_string())
        .await
        .unwrap_err();
    assert_eq!(wrong_selector.status, 409);
    assert_eq!(
        wrong_selector.detail.as_deref(),
        Some("whatsapp_form_preparation_conflict")
    );

    // Changed message content rejected before send.
    let changed_msg = serde_json::from_value(serde_json::json!({"text":"Changed form body","blocks":[{"type":"form","id":"survey","fields":[{"id":"business/name","label":"Name","required":true,"kind":{"type":"text"}}]}]})).unwrap();
    let wrong_msg = h
        .instance_a
        .tools
        .reply_with_preparation(
            h.caller,
            &h.event_ref,
            changed_msg,
            Some("k-1"),
            Some(&selector),
        )
        .await
        .unwrap_err();
    assert_eq!(wrong_msg.status, 409);
    assert_eq!(
        wrong_msg.detail.as_deref(),
        Some("whatsapp_form_preparation_conflict")
    );

    // Changed consumer caller rejected before send.
    let wrong_caller = h
        .instance_a
        .tools
        .reply_with_preparation(
            h.other_caller,
            &h.event_ref,
            message(),
            Some("k-1"),
            Some(&selector),
        )
        .await
        .unwrap_err();
    assert_eq!(wrong_caller.status, 403);
    assert_eq!(wrong_caller.code, ProblemCode::Forbidden);

    // Other consumer using first consumer's selector rejected before send.
    let cross_consumer = h
        .instance_a
        .tools
        .reply_with_preparation(
            h.other_caller,
            &h.other_event_ref,
            message(),
            Some("k-1"),
            Some(&selector),
        )
        .await
        .unwrap_err();
    assert_eq!(cross_consumer.status, 403);
    assert_eq!(
        cross_consumer.detail.as_deref(),
        Some("whatsapp_form_authority_revoked")
    );
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 0);

    // Valid commit succeeds once; changed commit key conflicts with 0 additional sends.
    let ok = h.commit_on(&h.instance_a, "k-1", &selector).await.unwrap();
    assert!(matches!(ok.delivery, DeliveryOutcome::Confirmed { .. }));
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);

    let wrong_key = h
        .commit_on(&h.instance_b, "k-2", &selector)
        .await
        .unwrap_err();
    assert_eq!(wrong_key.status, 409);
    assert_eq!(
        wrong_key.detail.as_deref(),
        Some("reply_idempotency_conflict")
    );
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn declined_form_does_not_suppress_auto_final_and_replays_without_resending() {
    let h = SuppressionHarness::new(false).await;
    h.accept_turn().await;
    let (_card, selector) = h.prepare_ready().await;
    h.graph.reject.store(true, Ordering::SeqCst);

    let receipt = h
        .commit_on(&h.instance_a, "k-dec", &selector)
        .await
        .unwrap();
    assert!(matches!(receipt.delivery, DeliveryOutcome::Rejected { .. }));
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);

    let replay = h
        .commit_on(&h.instance_b, "k-dec", &selector)
        .await
        .unwrap();
    assert!(matches!(replay.delivery, DeliveryOutcome::Rejected { .. }));
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);

    let (executor_b, _, mut rx_b) = h.fresh_executor();
    let work = h.work();
    let (disposition, ()) = tokio::join!(executor_b.execute(&work), async {
        let reply = next_durable_reply(&mut rx_b).await;
        let _permit = reply.gate.attempt().await.unwrap();
        assert!(reply.gate.commit());
        reply
            .receipt
            .send(confirmed_receipt("auto-after-declined"))
            .unwrap();
    });
    assert!(matches!(disposition, Disposition::Settled));
    assert!(matches!(
        h.stored_target_state().await.phase,
        Phase::Completed {
            durable_cursor: Some(3),
            ..
        }
    ));
}

#[tokio::test]
async fn unknown_form_preserves_unresolved_custody_without_suppression_or_retry() {
    let h = SuppressionHarness::new(false).await;
    h.accept_turn().await;
    let (_card, selector) = h.prepare_ready().await;
    h.graph.unknown.store(true, Ordering::SeqCst);

    let receipt = h
        .commit_on(&h.instance_a, "k-unk", &selector)
        .await
        .unwrap();
    assert!(matches!(receipt.delivery, DeliveryOutcome::Unknown { .. }));
    assert!(receipt.message_ref.is_none());
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);

    let (mut lease, body) = h.claim_accepted().await;
    assert_eq!(
        h.instance_b
            .delivery
            .tool_reply_status(&h.plan.identity, &h.target().id, &lease, &body)
            .await
            .unwrap(),
        ToolReplyStatus::Unknown
    );
    let outcome = h
        .instance_b
        .delivery
        .deliver_frame(
            &h.plan.identity,
            &h.target().id,
            &mut lease,
            &terminal_frame(1),
            auto_final_effect(),
        )
        .await
        .unwrap();
    assert!(matches!(outcome, FrameDelivery::Unknown));
    h.journal().release(&mut lease).await.unwrap();

    let (executor_b, _, mut rx_b) = h.fresh_executor();
    assert!(matches!(
        executor_b.execute(&h.work()).await,
        Disposition::Settled
    ));
    assert!(rx_b.try_recv().is_err());
    assert!(matches!(
        h.stored_target_state().await.phase,
        Phase::Accepted {
            durable_cursor: Some(0),
            ..
        }
    ));

    let retry = h
        .commit_on(&h.instance_b, "k-unk", &selector)
        .await
        .unwrap();
    assert!(matches!(retry.delivery, DeliveryOutcome::Unknown { .. }));
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn unreadable_or_invalid_legacy_slot_fails_closed_while_absent_slot_allows_auto_final() {
    use super::suppression_legacy_worker_tests::seed_legacy_commit;
    use crate::{
        ingress::routing_plan::fixture,
        turns::routed::{operator, AnswerReceiptLookup},
    };
    use serde_json::json;

    // 1. Contrasting allowed case: genuinely absent form slot permits ordinary and primary_v1.
    for primary in [false, true] {
        let mut h = SuppressionHarness::new(false).await;
        if primary {
            h.enable_primary_answers();
            h.http.memory.lock().unwrap().config.replay_frames = Some(vec![
                json!({"type":"response.created","sequence_number":0,"response":{"id":"resp_accepted","object":"response","status":"queued","conversation":{"id":"agt_native"},"metadata":{},"output":[]}}),
                json!({"type":"response.output_item.done","sequence_number":1,"output_index":0,"item":{"id":"absent_primary","type":"message","role":"assistant","cmaeg_delivery":"primary_v1","content":[{"type":"output_text","text":"primary answer"}]}}),
                json!({"type":"response.completed","sequence_number":2,"response":{"id":"resp_accepted","object":"response","status":"completed","conversation":{"id":"agt_native"},"metadata":{},"output":[]}}),
            ]);
        }
        h.accept_turn().await;
        let (exec, _, mut rx) = h.fresh_executor();
        let work = h.work();
        let (disp, ()) = tokio::join!(exec.execute(&work), async {
            let reply = next_durable_reply(&mut rx).await;
            let _p = reply.gate.attempt().await.unwrap();
            assert!(reply.gate.commit());
            reply
                .receipt
                .send(confirmed_receipt("auto-absent"))
                .unwrap();
        });
        assert!(matches!(disp, Disposition::Settled));
    }

    // 2. Existing but unreadable/invalid deterministic-slot card MUST fail closed (Unknown),
    // never permitting ordinary or marked primary_v1 auto_final.
    for corruption in ["corrupt_blob", "invalid_card"] {
        for primary in [false, true] {
            let mut h = SuppressionHarness::new(false).await;
            if primary {
                h.enable_primary_answers();
                h.http.memory.lock().unwrap().config.replay_frames = Some(vec![
                    json!({"type":"response.created","sequence_number":0,"response":{"id":"resp_accepted","object":"response","status":"queued","conversation":{"id":"agt_native"},"metadata":{},"output":[]}}),
                    json!({"type":"response.output_item.done","sequence_number":1,"output_index":0,"item":{"id":"corrupt_primary","type":"message","role":"assistant","cmaeg_delivery":"primary_v1","content":[{"type":"output_text","text":"primary answer"}]}}),
                    json!({"type":"response.completed","sequence_number":2,"response":{"id":"resp_accepted","object":"response","status":"completed","conversation":{"id":"agt_native"},"metadata":{},"output":[]}}),
                ]);
            }
            h.accept_turn().await;
            let (card, selector) = h.prepare_ready().await;
            seed_legacy_commit(&h, &selector, "legacy-corrupt")
                .await
                .unwrap();
            assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
            assert!(!h
                .server
                .memory
                .rows
                .lock()
                .unwrap()
                .contains_key(&h.guard_record_id()));

            // Corrupt the existing row at the deterministic slot.
            {
                let mut flows = h.server.memory.flows.lock().unwrap();
                let row = flows.get_mut(&card.id).unwrap();
                row.blob = if corruption == "corrupt_blob" {
                    b"not-a-valid-sealed-blob".to_vec()
                } else {
                    cmaeg_core::seal::seal_interaction(
                        &fixture::keys(),
                        &card.id,
                        br#"{"id":"broken","invalid":true}"#,
                    )
                    .unwrap()
                };
            }

            let writes_before = h.server.memory.writes.load(Ordering::SeqCst);
            let evidence = operator::inspect(&h.journal(), &h.plan, h.target())
                .await
                .unwrap();
            assert_eq!(evidence.state, "accepted_guard_unknown");
            assert!(evidence.eligible);
            assert_eq!(h.server.memory.writes.load(Ordering::SeqCst), writes_before);

            let (exec, _, mut rx) = h.fresh_executor();
            assert!(matches!(
                exec.execute(&h.work()).await,
                Disposition::Settled
            ));
            assert!(
                rx.try_recv().is_err(),
                "unreadable slot must block automatic send (corruption={corruption} primary={primary})"
            );
            assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
            if primary {
                let channel = h
                    .resolver
                    .resolve_current(h.plan.identity.channel_id.as_str())
                    .await
                    .unwrap();
                let ans = h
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
                            item_id: "corrupt_primary".into(),
                        },
                    )
                    .await
                    .unwrap()
                    .unwrap();
                let v = serde_json::to_value(&ans.result).unwrap();
                assert_eq!(v["dispatch"], "not_dispatched");
                assert_eq!(v["outcome"], "rejected");
                assert_eq!(v["reason"], "refused_before_dispatch");
            } else {
                assert!(matches!(
                    h.stored_target_state().await.phase,
                    Phase::Accepted {
                        durable_cursor: Some(0),
                        ..
                    }
                ));
            }
        }
    }
}

#[tokio::test]
async fn mixed_version_overlap_requires_drain_and_drained_handoff_suppresses_duplicates() {
    use super::suppression_legacy_worker_tests::seed_legacy_commit;
    use std::sync::Arc;

    // 1. Unsafe mixed-version overlap: an active pre-change writer (calling Forms::commit
    // directly without ReplyStore) paused during preflight can still send after a new-binary
    // automatic reply claims ReplyStore — documenting why quiescent drain is required.
    let h = SuppressionHarness::new(false).await;
    h.accept_turn().await;
    let (_card, selector) = h.prepare_ready().await;
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    *h.management.inspect_pause.lock().unwrap() = Some((entered.clone(), release.clone()));
    let forms = h.forms.clone();
    let resolver = h.resolver.clone();
    let chan_id = h.plan.identity.channel_id.clone();
    let ev = h
        .event_ref
        .open(
            &crate::ingress::routing_plan::fixture::keys(),
            h.server.memory.clock.load(Ordering::SeqCst),
        )
        .unwrap()
        .payload;
    let sel = selector.clone();
    let old_writer = tokio::spawn(async move {
        let ch = resolver.resolve_current(chan_id.as_str()).await.unwrap();
        forms
            .commit(
                &ch,
                &ev,
                &message(),
                &sel,
                "old-overlap",
                tokio::time::Instant::now() + std::time::Duration::from_secs(8),
            )
            .await
    });
    entered.notified().await;

    let (exec, _, mut rx) = h.fresh_executor();
    let work = h.work();
    let (disp, ()) = tokio::join!(exec.execute(&work), async {
        let reply = next_durable_reply(&mut rx).await;
        let _p = reply.gate.attempt().await.unwrap();
        assert!(reply.gate.commit());
        reply
            .receipt
            .send(confirmed_receipt("auto-overlap"))
            .unwrap();
    });
    assert!(matches!(disp, Disposition::Settled));
    release.notify_one();
    assert!(matches!(
        old_writer.await.unwrap().unwrap().delivery,
        DeliveryOutcome::Confirmed { .. }
    ));
    // Both paths sent during active mixed-version overlap.
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);

    // 2. Safe drained sequence: after old writers drain to completion, the new binary
    // observes the retained Bound card and suppresses auto_final with zero duplicates.
    let h = SuppressionHarness::new(false).await;
    h.accept_turn().await;
    let (_card, selector) = h.prepare_ready().await;
    seed_legacy_commit(&h, &selector, "old-drained")
        .await
        .unwrap();
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
    let (exec, _, mut rx) = h.fresh_executor();
    assert!(matches!(
        exec.execute(&h.work()).await,
        Disposition::Settled
    ));
    assert!(rx.try_recv().is_err());
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
}
