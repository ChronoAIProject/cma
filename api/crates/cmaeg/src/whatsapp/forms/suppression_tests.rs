use super::suppression_fixture::*;
use crate::{
    delivery::intents::DeliveryOutcome,
    interactions::whatsapp_flow::Phase as FormPhase,
    turns::routed::{
        scheduler::{Disposition, TargetExecutor},
        ExecutionError, FrameDelivery, Phase,
    },
};
use std::sync::{atomic::Ordering, Arc};

#[tokio::test]
async fn confirmed_form_on_instance_a_suppresses_auto_final_on_instance_b_with_empty_tracker() {
    for named in [false, true] {
        let mut h = SuppressionHarness::new(named).await;
        h.accept_turn().await;
        let (_card, selector) = h.prepare_ready().await;

        let receipt = h
            .commit_on(&h.instance_a, "commit-1", &selector)
            .await
            .unwrap();
        assert!(matches!(
            receipt.delivery,
            DeliveryOutcome::Confirmed { .. }
        ));
        assert!(receipt.message_ref.is_some());
        assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
        assert!(
            !h.instance_a.tracker.has_tool_reply(
                h.event_ref.as_str(),
                h.server.memory.clock.load(Ordering::SeqCst)
            ),
            "routed form commit must not rely on process-local TurnTracker"
        );

        let (executor_b, tracker_b, mut rx_b) = h.fresh_executor();
        assert!(!tracker_b.has_tool_reply(
            h.event_ref.as_str(),
            h.server.memory.clock.load(Ordering::SeqCst)
        ));
        assert!(matches!(
            executor_b.execute(&h.work()).await,
            Disposition::Settled
        ));
        assert!(
            rx_b.try_recv().is_err(),
            "confirmed form on Instance A must suppress auto_final on Instance B (named={named})"
        );
        assert!(matches!(
            h.stored_target_state().await.phase,
            Phase::Completed {
                durable_cursor: Some(3),
                ..
            }
        ));

        let replayed = h
            .commit_on(&h.instance_b, "commit-1", &selector)
            .await
            .unwrap();
        assert_eq!(replayed.message_ref, receipt.message_ref);
        assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
        assert!(h.instance_b.rx.try_recv().is_err());
    }
}

#[tokio::test]
async fn concurrent_form_wins_reservation_blocks_then_suppresses_auto_final() {
    let mut h = SuppressionHarness::new(false).await;
    h.accept_turn().await;
    let (_card, selector) = h.prepare_ready().await;

    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    *h.graph.pause.lock().unwrap() = Some((entered.clone(), release.clone()));

    let (mut lease, _) = h.claim_accepted().await;
    let frame = terminal_frame(1);
    let target_id = h.target().id.clone();
    let (tools_a, event_ref, caller) = (h.instance_a.tools.clone(), h.event_ref.clone(), h.caller);

    let (form_result, ()) = tokio::join!(
        tools_a.reply_with_preparation(
            caller,
            &event_ref,
            super::test_fixture::message(),
            Some("race-form"),
            Some(&selector),
        ),
        async {
            entered.notified().await;
            let blocked = h
                .instance_b
                .delivery
                .deliver_frame(
                    &h.plan.identity,
                    &target_id,
                    &mut lease,
                    &frame,
                    auto_final_effect(),
                )
                .await;
            assert!(matches!(blocked, Err(ExecutionError::Busy)));
            assert!(h.instance_b.rx.try_recv().is_err());
            release.notify_one();
        }
    );
    assert!(matches!(
        form_result.unwrap().delivery,
        DeliveryOutcome::Confirmed { .. }
    ));
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);

    let suppressed = h
        .instance_b
        .delivery
        .deliver_frame(
            &h.plan.identity,
            &h.target().id,
            &mut lease,
            &frame,
            auto_final_effect(),
        )
        .await
        .unwrap();
    assert!(matches!(
        suppressed,
        FrameDelivery::Settled { receipt: None, .. }
    ));
    assert!(h.instance_b.rx.try_recv().is_err());
}

#[tokio::test]
async fn concurrent_inflight_and_closed_auto_final_blocks_form_commit_before_send() {
    let mut h = SuppressionHarness::new(false).await;
    h.accept_turn().await;
    let (card, selector) = h.prepare_ready().await;

    let (mut lease, _) = h.claim_accepted().await;
    let frame = terminal_frame(1);
    let target_id = h.target().id.clone();
    let (auto_result, ()) = tokio::join!(
        h.instance_b.delivery.deliver_frame(
            &h.plan.identity,
            &target_id,
            &mut lease,
            &frame,
            auto_final_effect()
        ),
        async {
            let reply = next_durable_reply(&mut h.instance_b.rx).await;
            let err = h
                .instance_a
                .tools
                .reply_with_preparation(
                    h.caller,
                    &h.event_ref,
                    super::test_fixture::message(),
                    Some("after-auto-inflight"),
                    Some(&selector),
                )
                .await
                .unwrap_err();
            assert_eq!(err.status, 409);
            assert_eq!(err.detail.as_deref(), Some("routed_reply_in_progress"));
            assert_eq!(h.graph.calls.load(Ordering::SeqCst), 0);
            let (stored_card, _) = h.store.load_whatsapp_flow(&card.id).await.unwrap();
            assert!(matches!(
                stored_card.native_whatsapp_flow.as_ref().unwrap().phase,
                FormPhase::Prepared
            ));
            let _permit = reply.gate.attempt().await.unwrap();
            assert!(reply.gate.commit());
            reply.receipt.send(confirmed_receipt("auto-1")).unwrap();
        }
    );
    assert!(matches!(
        auto_result.unwrap(),
        FrameDelivery::Settled {
            receipt: Some(_),
            ..
        }
    ));

    // Turn is now closed after auto_final settled; form commit must refuse before send.
    let err = h
        .commit_on(&h.instance_a, "after-auto-closed", &selector)
        .await
        .unwrap_err();
    assert_eq!(err.status, 400);
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 0);
    let (stored_card, _) = h.store.load_whatsapp_flow(&card.id).await.unwrap();
    assert!(matches!(
        stored_card.native_whatsapp_flow.as_ref().unwrap().phase,
        FormPhase::Prepared
    ));
}

#[tokio::test]
async fn confirmed_auto_final_before_close_refuses_form_commit_before_send() {
    let mut h = SuppressionHarness::new(false).await;
    h.accept_turn().await;
    let (card, selector) = h.prepare_ready().await;

    let (mut lease, _) = h.claim_accepted().await;
    let non_terminal =
        crate::turns::routed::test_support::recovery_frame("resp_accepted", 1, false);
    let target_id = h.target().id.clone();
    let (auto_result, ()) = tokio::join!(
        h.instance_b.delivery.deliver_frame(
            &h.plan.identity,
            &target_id,
            &mut lease,
            &non_terminal,
            auto_final_effect(),
        ),
        async {
            let reply = next_durable_reply(&mut h.instance_b.rx).await;
            let _permit = reply.gate.attempt().await.unwrap();
            assert!(reply.gate.commit());
            reply
                .receipt
                .send(confirmed_receipt("auto-nonterminal"))
                .unwrap();
        }
    );
    assert!(matches!(
        auto_result.unwrap(),
        FrameDelivery::Settled {
            receipt: Some(_),
            ..
        }
    ));

    let err = h
        .commit_on(&h.instance_a, "after-auto-confirmed", &selector)
        .await
        .unwrap_err();
    assert_eq!(err.status, 400);
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 0);
    let (stored_card, _) = h.store.load_whatsapp_flow(&card.id).await.unwrap();
    assert!(matches!(
        stored_card.native_whatsapp_flow.as_ref().unwrap().phase,
        FormPhase::Prepared
    ));
}

#[tokio::test]
async fn feature_off_read_count_invariance_and_readonly_inspect_zero_writes() {
    use super::suppression_legacy_worker_tests::seed_legacy_commit;
    use crate::ingress::routing_plan::fixture;

    // Part 1: Feature OFF (whatsapp_flow_cards == None) executes 0 flow reads and skips
    // the second Unknown observation in executor_tools.
    let h = SuppressionHarness::new(false).await;
    h.accept_turn().await;
    let (_card, selector) = h.prepare_ready().await;
    let event = h
        .event_ref
        .open(
            &fixture::keys(),
            h.server.memory.clock.load(Ordering::SeqCst),
        )
        .unwrap()
        .payload;
    let slot = crate::interactions::whatsapp_flow::slot_for(&h.plan.identity.owner, &event);
    h.server.fault(slot, false, false);
    assert!(h
        .commit_on(&h.instance_a, "k-off-unk", &selector)
        .await
        .is_err());
    h.advance_clock(31);

    h.server.memory.flow_reads.lock().unwrap().clear();
    h.server.memory.interaction_reads.lock().unwrap().clear();
    let (exec_off, _, mut rx_off) = h.fresh_executor_with(h.journal_with_cards(None));
    assert!(matches!(
        exec_off.execute(&h.work()).await,
        Disposition::Settled
    ));
    assert!(rx_off.try_recv().is_err());
    assert!(
        h.server.memory.flow_reads.lock().unwrap().is_empty(),
        "feature OFF must perform zero whatsapp-flow reads"
    );
    let off_guard_reads = h
        .server
        .memory
        .interaction_reads
        .lock()
        .unwrap()
        .get(&h.guard_record_id())
        .copied()
        .unwrap_or(0);
    // Exact pre-existing executor_replay Unknown check (status + captured_tool_reply_status).
    assert_eq!(off_guard_reads, 2);
    // And direct wait_for_tool with feature OFF performs a single guard read (no second Unknown read).
    let (mut lease, _) = h.claim_accepted().await;
    let off_journal = h.journal_with_cards(None);
    let (exec_off2, _, _) = h.fresh_executor_with(off_journal.clone());
    h.server.memory.flow_reads.lock().unwrap().clear();
    h.server.memory.interaction_reads.lock().unwrap().clear();
    assert_eq!(
        exec_off2
            .wait_for_tool(&h.work(), &off_journal, &mut lease)
            .await
            .unwrap(),
        crate::turns::routed::ToolReplyStatus::Unknown
    );
    assert!(h.server.memory.flow_reads.lock().unwrap().is_empty());
    assert_eq!(
        h.server
            .memory
            .interaction_reads
            .lock()
            .unwrap()
            .get(&h.guard_record_id())
            .copied()
            .unwrap_or(0),
        1
    );
    h.journal().release(&mut lease).await.unwrap();

    // Part 2: Read-only operator::inspect performs zero writes on Bound, ConfirmedUnbound,
    // and MessageAttempted (both legacy and routed).
    for mode in ["legacy_bound", "legacy_cu", "legacy_attempted", "routed_cu"] {
        let h = SuppressionHarness::new(false).await;
        h.accept_turn().await;
        let (card, selector) = h.prepare_ready().await;
        match mode {
            "legacy_bound" => {
                seed_legacy_commit(&h, &selector, "insp-1").await.unwrap();
            }
            "legacy_cu" => {
                h.server.fault_after(card.id.clone(), false, false, 2);
                assert!(seed_legacy_commit(&h, &selector, "insp-2").await.is_err());
            }
            "legacy_attempted" => {
                h.graph.unknown.store(true, Ordering::SeqCst);
                seed_legacy_commit(&h, &selector, "insp-3").await.unwrap();
            }
            "routed_cu" => {
                h.server.fault_after(card.id.clone(), false, false, 2);
                assert!(h
                    .commit_on(&h.instance_a, "insp-4", &selector)
                    .await
                    .is_err());
                h.advance_clock(31);
            }
            _ => unreachable!(),
        }
        let before = h.server.memory.writes.load(Ordering::SeqCst);
        let evidence = crate::turns::routed::operator::inspect(&h.journal(), &h.plan, h.target())
            .await
            .unwrap();
        assert_eq!(
            h.server.memory.writes.load(Ordering::SeqCst),
            before,
            "operator::inspect must perform zero writes for {mode}"
        );
        if mode == "legacy_bound" {
            assert_eq!(evidence.state, "accepted");
            assert!(!evidence.eligible);
        } else {
            assert_eq!(evidence.state, "accepted_guard_unknown", "mode={mode}");
            assert!(evidence.eligible, "mode={mode}");
        }
    }
}
