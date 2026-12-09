use super::{suppression_fixture::*, test_fixture::message, worker};
use crate::{
    delivery::intents::DeliveryOutcome,
    ingress::{launch::TurnLauncher, routing_plan::fixture, IngressState},
    interactions::whatsapp_flow::Phase as FormPhase,
    turns::routed::{
        operator,
        scheduler::{Disposition, TargetExecutor},
        AnswerReceiptLookup, Phase,
    },
};
use serde_json::json;
use std::sync::{atomic::Ordering, Arc};

fn ingress_state(h: &SuppressionHarness) -> IngressState {
    struct NoopLauncher;
    impl TurnLauncher for NoopLauncher {
        fn launch(
            &self,
            _: crate::ingress::launch::LaunchRequest,
        ) -> futures_util::future::BoxFuture<'_, crate::ingress::launch::LaunchOutcome> {
            Box::pin(async { unreachable!("worker scan test does not launch callbacks") })
        }
    }
    let mut state = IngressState::new(
        h.resolver.clone(),
        Arc::new(fixture::keys()),
        crate::IngressConfig::default(),
        Arc::new(NoopLauncher),
    )
    .unwrap();
    state.interactions = Some(h.store.clone());
    state
}

async fn seed_unrelated_guard(h: &mut SuppressionHarness) {
    let channel = h
        .resolver
        .resolve_current(h.plan.identity.channel_id.as_str())
        .await
        .unwrap();
    let event = h
        .event_ref
        .open(
            &fixture::keys(),
            h.server.memory.clock.load(Ordering::SeqCst),
        )
        .unwrap()
        .payload;
    let text_msg = serde_json::from_value(json!({"text":"unrelated text reply"})).unwrap();
    let routed = h.instance_a.routed.clone();
    let caller = h.caller;
    let (res, ()) = tokio::join!(
        routed.reply_with_idempotency(
            caller,
            &channel,
            &event,
            text_msg,
            false,
            Some("unrelated-op"),
        ),
        async {
            let reply = next_durable_reply(&mut h.instance_a.rx).await;
            reply
                .receipt
                .send(crate::delivery::durable::receipt_for(
                    DeliveryOutcome::Rejected {
                        reason: "unrelated_rejected".into(),
                    },
                ))
                .unwrap();
        }
    );
    assert!(matches!(
        res.unwrap().unwrap().delivery,
        DeliveryOutcome::Rejected { .. }
    ));
    assert!(h
        .server
        .memory
        .rows
        .lock()
        .unwrap()
        .contains_key(&h.guard_record_id()));
}

pub(super) async fn seed_legacy_commit(
    h: &SuppressionHarness,
    selector: &str,
    key: &str,
) -> Result<crate::delivery::intents::IntentReceipt, super::Error> {
    let channel = h
        .resolver
        .resolve_current(h.plan.identity.channel_id.as_str())
        .await
        .unwrap();
    let event = h
        .event_ref
        .open(
            &fixture::keys(),
            h.server.memory.clock.load(Ordering::SeqCst),
        )
        .unwrap()
        .payload;
    // Simulates the pre-upgrade writer that called Forms::commit outside ReplyStore.
    h.forms
        .commit(
            &channel,
            &event,
            &message(),
            selector,
            key,
            tokio::time::Instant::now() + std::time::Duration::from_secs(8),
        )
        .await
}

#[tokio::test]
async fn legacy_cards_without_guard_and_with_unrelated_guard_preserve_suppression_and_unknown() {
    for unrelated_guard in [false, true] {
        // 1. Legacy Bound card (no guard or unrelated guard): suppresses auto_final AND primary_v1.
        for primary in [false, true] {
            let mut h = SuppressionHarness::new(false).await;
            if primary {
                h.enable_primary_answers();
                h.http.memory.lock().unwrap().config.replay_frames = Some(vec![
                    json!({"type":"response.created","sequence_number":0,"response":{"id":"resp_accepted","object":"response","status":"queued","conversation":{"id":"agt_native"},"metadata":{},"output":[]}}),
                    json!({"type":"response.output_item.done","sequence_number":1,"output_index":0,"item":{"id":"legacy_primary","type":"message","role":"assistant","cmaeg_delivery":"primary_v1","content":[{"type":"output_text","text":"primary answer"}]}}),
                    json!({"type":"response.completed","sequence_number":2,"response":{"id":"resp_accepted","object":"response","status":"completed","conversation":{"id":"agt_native"},"metadata":{},"output":[]}}),
                ]);
            }
            h.accept_turn().await;
            let (_card, selector) = h.prepare_ready().await;
            if unrelated_guard {
                seed_unrelated_guard(&mut h).await;
            } else {
                assert!(!h
                    .server
                    .memory
                    .rows
                    .lock()
                    .unwrap()
                    .contains_key(&h.guard_record_id()));
            }
            let legacy = seed_legacy_commit(&h, &selector, "legacy-bound")
                .await
                .unwrap();
            assert!(matches!(legacy.delivery, DeliveryOutcome::Confirmed { .. }));
            assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);

            // Concurrent read-only inspect/observation projects Confirmed with zero writes.
            let writes_before = h.server.memory.writes.load(Ordering::SeqCst);
            let (j1, j2) = (h.journal(), h.journal());
            let (ev1, ev2) = tokio::join!(
                operator::inspect(&j1, &h.plan, h.target()),
                operator::inspect(&j2, &h.plan, h.target()),
            );
            for evidence in [ev1.unwrap(), ev2.unwrap()] {
                assert_eq!(evidence.state, "accepted");
                assert!(!evidence.eligible);
            }
            assert_eq!(h.server.memory.writes.load(Ordering::SeqCst), writes_before);

            // Fresh executor (empty tracker) suppresses auto_final / refuses primary_v1 with 0 sends.
            let (executor_b, _, mut rx_b) = h.fresh_executor();
            assert!(matches!(
                executor_b.execute(&h.work()).await,
                Disposition::Settled
            ));
            assert!(
                rx_b.try_recv().is_err(),
                "unrelated={unrelated_guard} primary={primary}"
            );
            assert!(h
                .server
                .memory
                .rows
                .lock()
                .unwrap()
                .contains_key(&h.guard_record_id()));
            if primary {
                let channel = h
                    .resolver
                    .resolve_current(h.plan.identity.channel_id.as_str())
                    .await
                    .unwrap();
                let receipt = h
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
                            item_id: "legacy_primary".into(),
                        },
                    )
                    .await
                    .unwrap()
                    .unwrap();
                let rendered = serde_json::to_value(&receipt.result).unwrap();
                assert_eq!(rendered["dispatch"], "not_dispatched");
                assert_eq!(rendered["outcome"], "rejected");
                assert_eq!(rendered["reason"], "refused_before_dispatch");
            }
            // Retry on new service returns canonical receipt; changed key conflicts (0 resends).
            let retry = h
                .commit_on(&h.instance_b, "legacy-bound", &selector)
                .await
                .unwrap();
            assert_eq!(retry.message_ref, legacy.message_ref);
            let conflict = h
                .commit_on(&h.instance_b, "legacy-other-key", &selector)
                .await
                .unwrap_err();
            assert_eq!(conflict.status, 409);
            assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
        }

        // 2. Legacy ConfirmedUnbound card: read-only is Unknown (0 writes); executor/worker/retry bind & import.
        for path in ["executor", "worker", "retry"] {
            let mut h = SuppressionHarness::new(false).await;
            h.accept_turn().await;
            let (card, selector) = h.prepare_ready().await;
            if unrelated_guard {
                seed_unrelated_guard(&mut h).await;
            }
            h.server.fault_after(card.id.clone(), false, false, 2);
            assert!(seed_legacy_commit(&h, &selector, "legacy-cu")
                .await
                .is_err());
            assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);

            let writes_before = h.server.memory.writes.load(Ordering::SeqCst);
            let evidence = operator::inspect(&h.journal(), &h.plan, h.target())
                .await
                .unwrap();
            assert_eq!(evidence.state, "accepted_guard_unknown");
            assert!(evidence.eligible);
            assert_eq!(h.server.memory.writes.load(Ordering::SeqCst), writes_before);

            match path {
                "worker" => {
                    worker::recover_page(
                        &ingress_state(&h),
                        Some(&h.instance_b.routed),
                        None,
                        None,
                    )
                    .await
                    .unwrap();
                }
                "retry" => {
                    let r = h
                        .commit_on(&h.instance_b, "legacy-cu", &selector)
                        .await
                        .unwrap();
                    assert!(matches!(r.delivery, DeliveryOutcome::Confirmed { .. }));
                }
                "executor" => {}
                _ => unreachable!(),
            }
            let (executor_b, _, mut rx_b) = h.fresh_executor();
            assert!(matches!(
                executor_b.execute(&h.work()).await,
                Disposition::Settled
            ));
            assert!(
                rx_b.try_recv().is_err(),
                "unrelated={unrelated_guard} path={path}"
            );
            assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
        }

        // 3. Legacy MessageAttempted card: remains Unknown across read-only, executor, worker & retry.
        let mut h = SuppressionHarness::new(false).await;
        h.accept_turn().await;
        let (_card, selector) = h.prepare_ready().await;
        if unrelated_guard {
            seed_unrelated_guard(&mut h).await;
        }
        h.graph.unknown.store(true, Ordering::SeqCst);
        let legacy = seed_legacy_commit(&h, &selector, "legacy-att")
            .await
            .unwrap();
        assert!(matches!(legacy.delivery, DeliveryOutcome::Unknown { .. }));
        assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);

        let writes_before = h.server.memory.writes.load(Ordering::SeqCst);
        let evidence = operator::inspect(&h.journal(), &h.plan, h.target())
            .await
            .unwrap();
        assert_eq!(evidence.state, "accepted_guard_unknown");
        assert!(evidence.eligible);
        assert_eq!(h.server.memory.writes.load(Ordering::SeqCst), writes_before);

        let (executor_b, _, mut rx_b) = h.fresh_executor();
        assert!(matches!(
            executor_b.execute(&h.work()).await,
            Disposition::Settled
        ));
        assert!(rx_b.try_recv().is_err(), "unrelated={unrelated_guard}");
        assert!(matches!(
            h.stored_target_state().await.phase,
            Phase::Accepted {
                durable_cursor: Some(0),
                ..
            }
        ));
        let retry = h
            .commit_on(&h.instance_b, "legacy-att", &selector)
            .await
            .unwrap();
        assert!(matches!(retry.delivery, DeliveryOutcome::Unknown { .. }));
        assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);

        // 4. Legacy Declined card: no false block; auto_final proceeds.
        let mut h = SuppressionHarness::new(false).await;
        h.accept_turn().await;
        let (_card, selector) = h.prepare_ready().await;
        if unrelated_guard {
            seed_unrelated_guard(&mut h).await;
        }
        h.graph.reject.store(true, Ordering::SeqCst);
        let legacy = seed_legacy_commit(&h, &selector, "legacy-dec")
            .await
            .unwrap();
        assert!(matches!(legacy.delivery, DeliveryOutcome::Rejected { .. }));
        let (executor_b, _, mut rx_b) = h.fresh_executor();
        let work = h.work();
        let (disp, ()) = tokio::join!(executor_b.execute(&work), async {
            let reply = next_durable_reply(&mut rx_b).await;
            let _permit = reply.gate.attempt().await.unwrap();
            assert!(reply.gate.commit());
            reply
                .receipt
                .send(confirmed_receipt("auto-legacy-declined"))
                .unwrap();
        });
        assert!(matches!(disp, Disposition::Settled));
    }

    // Legacy Bound card still suppresses even when the reply guard is at the 64-operation cap.
    let mut h = SuppressionHarness::new(false).await;
    h.enable_primary_answers();
    h.http.memory.lock().unwrap().config.replay_frames = Some(vec![
        json!({"type":"response.created","sequence_number":0,"response":{"id":"resp_accepted","object":"response","status":"queued","conversation":{"id":"agt_native"},"metadata":{},"output":[]}}),
        json!({"type":"response.output_item.done","sequence_number":1,"output_index":0,"item":{"id":"cap_primary","type":"message","role":"assistant","cmaeg_delivery":"primary_v1","content":[{"type":"output_text","text":"primary answer"}]}}),
        json!({"type":"response.completed","sequence_number":2,"response":{"id":"resp_accepted","object":"response","status":"completed","conversation":{"id":"agt_native"},"metadata":{},"output":[]}}),
    ]);
    h.accept_turn().await;
    let (_card, selector) = h.prepare_ready().await;
    seed_unrelated_guard(&mut h).await;
    // Pad guard operation_keys to the 64-operation limit directly in stored record.
    {
        let keys = fixture::keys();
        let guard_id = h.guard_record_id();
        let mut rows = h.server.memory.rows.lock().unwrap();
        let row = rows.get_mut(&guard_id).unwrap();
        let opened = cmaeg_core::seal::open_interaction(&keys, &guard_id, &row.blob).unwrap();
        let mut val: serde_json::Value = serde_json::from_slice(&opened.payload).unwrap();
        let ops = val["operation_keys"].as_array_mut().unwrap();
        for idx in 0..63u32 {
            ops.push(json!(super::hash(&("cap-op", idx))));
        }
        row.blob = cmaeg_core::seal::seal_interaction(
            &keys,
            &guard_id,
            &serde_json::to_vec(&val).unwrap(),
        )
        .unwrap();
        row.version += 1;
    }
    seed_legacy_commit(&h, &selector, "legacy-cap")
        .await
        .unwrap();
    let (exec, _, mut rx) = h.fresh_executor();
    assert!(matches!(
        exec.execute(&h.work()).await,
        Disposition::Settled
    ));
    assert!(rx.try_recv().is_err());
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn worker_recovery_page_survives_restart_and_transient_settlement_error_after_bind() {
    // Subcase A: ConfirmedUnbound -> worker binds -> transient settlement failure -> restart ->
    // second worker scan still discovers Bound card, repairs ReplyStore, clears pending flag.
    let h = SuppressionHarness::new(false).await;
    h.accept_turn().await;
    let (card, selector) = h.prepare_ready().await;

    h.server.fault_after(card.id.clone(), false, false, 2);
    assert!(h
        .commit_on(&h.instance_a, "k-wkr", &selector)
        .await
        .is_err());
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
    let page1 = h.store.whatsapp_flow_recovery_page(None).await.unwrap();
    assert_eq!(page1.cards.len(), 1);
    assert_eq!(page1.cards[0].0, card.id);

    // One-time fault on OperationStore settlement right after bind_whatsapp_flow succeeds.
    h.server
        .fault(h.operation_record_id(&selector), false, false);
    worker::recover_page(&ingress_state(&h), Some(&h.instance_b.routed), None, None)
        .await
        .unwrap();
    let (after_bind, _) = h.store.load_whatsapp_flow(&card.id).await.unwrap();
    assert!(matches!(
        after_bind.native_whatsapp_flow.as_ref().unwrap().phase,
        FormPhase::Bound { .. }
    ));
    assert!(after_bind.whatsapp_flow_reply_pending);
    assert_eq!(
        h.server.memory.rows.lock().unwrap()[&h.guard_record_id()].version,
        1
    );

    // Restarted worker scan discovers the Bound card without any caller retry.
    let page2 = h.store.whatsapp_flow_recovery_page(None).await.unwrap();
    assert_eq!(page2.cards.len(), 1);
    assert_eq!(page2.cards[0].0, card.id);
    let restarted = h.new_instance();
    worker::recover_page(&ingress_state(&h), Some(&restarted.routed), None, None)
        .await
        .unwrap();
    let (after_repair, _) = h.store.load_whatsapp_flow(&card.id).await.unwrap();
    assert!(!after_repair.whatsapp_flow_reply_pending);
    assert_eq!(
        h.server.memory.rows.lock().unwrap()[&h.guard_record_id()].version,
        2
    );
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);

    // Third scan finds zero cards to recover.
    let page3 = h.store.whatsapp_flow_recovery_page(None).await.unwrap();
    assert!(page3.cards.is_empty());

    let (executor_b, _, mut rx_b) = h.fresh_executor();
    assert!(matches!(
        executor_b.execute(&h.work()).await,
        Disposition::Settled
    ));
    assert!(rx_b.try_recv().is_err());

    // Subcase B: Declined card crashed before ReplyStore::finish is discovered and cleared.
    let h = SuppressionHarness::new(false).await;
    h.accept_turn().await;
    let (card, selector) = h.prepare_ready().await;
    h.graph.reject.store(true, Ordering::SeqCst);
    h.server
        .fault_after(h.operation_record_id(&selector), false, false, 1);
    assert!(h
        .commit_on(&h.instance_a, "k-wkr-dec", &selector)
        .await
        .is_err());
    let (declined, _) = h.store.load_whatsapp_flow(&card.id).await.unwrap();
    assert!(declined.whatsapp_flow_reply_pending);
    let page = h.store.whatsapp_flow_recovery_page(None).await.unwrap();
    assert_eq!(page.cards.len(), 1);
    worker::recover_page(&ingress_state(&h), Some(&h.instance_b.routed), None, None)
        .await
        .unwrap();
    let (cleared, _) = h.store.load_whatsapp_flow(&card.id).await.unwrap();
    assert!(!cleared.whatsapp_flow_reply_pending);
    assert!(h
        .store
        .whatsapp_flow_recovery_page(None)
        .await
        .unwrap()
        .cards
        .is_empty());
}
