use super::suppression_fixture::*;
use crate::{
    delivery::intents::DeliveryOutcome,
    interactions::whatsapp_flow::Phase as FormPhase,
    turns::routed::{
        scheduler::{Disposition, TargetExecutor},
        FrameDelivery, Phase, ToolReplyStatus,
    },
};
use std::sync::{atomic::Ordering, Arc};

#[tokio::test]
async fn crash_after_reply_store_reservation_before_message_attempted_stays_fail_closed() {
    for subcase in ["before_operation_prepare", "before_message_attempted"] {
        let h = SuppressionHarness::new(false).await;
        h.accept_turn().await;
        let (card, selector) = h.prepare_ready().await;
        let key = format!("k-{subcase}");
        let fault_id = if subcase == "before_operation_prepare" {
            h.operation_record_id(&selector)
        } else {
            card.id.clone()
        };
        h.server.fault(fault_id, false, false);
        assert!(h.commit_on(&h.instance_a, &key, &selector).await.is_err());
        assert_eq!(h.graph.calls.load(Ordering::SeqCst), 0);
        let (stored_card, _) = h.store.load_whatsapp_flow(&card.id).await.unwrap();
        assert!(matches!(
            stored_card.native_whatsapp_flow.as_ref().unwrap().phase,
            FormPhase::Prepared
        ));

        // Before claim expiry, concurrent retry observes Pending (409).
        assert_eq!(
            h.commit_on(&h.instance_b, &key, &selector)
                .await
                .unwrap_err()
                .status,
            409
        );

        // After restart and claim expiry, Prepared stays strictly fail-closed (Unknown):
        // no auto_final suppression, no unsafe resend, and OperationStore is not burned to Rejected.
        h.advance_clock(31);
        let (mut lease, body) = h.claim_accepted().await;
        assert_eq!(
            h.instance_b
                .delivery
                .tool_reply_status(&h.plan.identity, &h.target().id, &lease, &body)
                .await
                .unwrap(),
            ToolReplyStatus::Unknown,
            "subcase={subcase}"
        );
        assert!(matches!(
            h.instance_b
                .delivery
                .deliver_frame(
                    &h.plan.identity,
                    &h.target().id,
                    &mut lease,
                    &terminal_frame(1),
                    auto_final_effect()
                )
                .await
                .unwrap(),
            FrameDelivery::Unknown
        ));
        h.journal().release(&mut lease).await.unwrap();

        let (executor_b, _, mut rx_b) = h.fresh_executor();
        assert!(matches!(
            executor_b.execute(&h.work()).await,
            Disposition::Settled
        ));
        assert!(rx_b.try_recv().is_err(), "subcase={subcase}");
        assert!(matches!(
            h.stored_target_state().await.phase,
            Phase::Accepted {
                durable_cursor: Some(0),
                ..
            }
        ));

        let retry = h.commit_on(&h.instance_b, &key, &selector).await.unwrap();
        assert!(
            matches!(retry.delivery, DeliveryOutcome::Unknown { .. }),
            "subcase={subcase}"
        );
        assert!(retry.message_ref.is_none());
        let different = h
            .commit_on(&h.instance_b, "k-fresh", &selector)
            .await
            .unwrap_err();
        assert_eq!(different.status, 409, "subcase={subcase}");
        assert_eq!(
            different.detail.as_deref(),
            Some("reply_idempotency_conflict")
        );
        assert_eq!(h.graph.calls.load(Ordering::SeqCst), 0, "subcase={subcase}");
        let (stored_card, _) = h.store.load_whatsapp_flow(&card.id).await.unwrap();
        assert!(matches!(
            stored_card.native_whatsapp_flow.as_ref().unwrap().phase,
            FormPhase::Prepared
        ));
        if subcase == "before_message_attempted" {
            assert_eq!(
                h.server.memory.rows.lock().unwrap()[&h.operation_record_id(&selector)].version,
                1
            );
        }
    }
}

#[tokio::test]
async fn crash_after_message_attempted_before_http_response_stays_unknown_without_retry() {
    let h = SuppressionHarness::new(false).await;
    h.accept_turn().await;
    let (card, selector) = h.prepare_ready().await;

    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    *h.graph.pause.lock().unwrap() = Some((entered.clone(), release.clone()));
    let mut inflight = Box::pin(h.commit_on(&h.instance_a, "k-crash-c", &selector));
    tokio::select! {
        _ = entered.notified() => {},
        result = &mut inflight => panic!("expected in-flight send, got {result:?}"),
    }
    drop(inflight);
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
    let (stored_card, _) = h.store.load_whatsapp_flow(&card.id).await.unwrap();
    assert!(matches!(
        stored_card.native_whatsapp_flow.as_ref().unwrap().phase,
        FormPhase::MessageAttempted { .. }
    ));

    // Before claim expiry: Pending blocks caller retry.
    assert_eq!(
        h.commit_on(&h.instance_b, "k-crash-c", &selector)
            .await
            .unwrap_err()
            .status,
        409
    );

    // After restart + claim expiry: Unknown custody preserved, NO second HTTP send, NOT suppression.
    h.advance_clock(31);
    h.instance_b
        .routed
        .reconcile_whatsapp_form_card(&card.id)
        .await
        .unwrap();
    let (mut lease, body) = h.claim_accepted().await;
    assert_eq!(
        h.instance_b
            .delivery
            .tool_reply_status(&h.plan.identity, &h.target().id, &lease, &body)
            .await
            .unwrap(),
        ToolReplyStatus::Unknown
    );
    assert!(matches!(
        h.instance_b
            .delivery
            .deliver_frame(
                &h.plan.identity,
                &h.target().id,
                &mut lease,
                &terminal_frame(1),
                auto_final_effect()
            )
            .await
            .unwrap(),
        FrameDelivery::Unknown
    ));
    h.journal().release(&mut lease).await.unwrap();

    let retry = h
        .commit_on(&h.instance_b, "k-crash-c", &selector)
        .await
        .unwrap();
    assert!(matches!(retry.delivery, DeliveryOutcome::Unknown { .. }));
    assert!(retry.message_ref.is_none());
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn crash_after_confirmed_unbound_bridges_via_executor_worker_and_retry_without_resending() {
    for mode in ["executor", "worker", "caller_retry"] {
        let h = SuppressionHarness::new(false).await;
        h.accept_turn().await;
        let (card, selector) = h.prepare_ready().await;

        // Allow MessageAttempted (write 1) and ConfirmedUnbound (write 2), then fault bind write (write 3).
        h.server.fault_after(card.id.clone(), false, false, 2);
        assert!(h.commit_on(&h.instance_a, "k-cu", &selector).await.is_err());
        assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
        let (stored_card, _) = h.store.load_whatsapp_flow(&card.id).await.unwrap();
        assert!(matches!(
            stored_card.native_whatsapp_flow.as_ref().unwrap().phase,
            FormPhase::ConfirmedUnbound { .. }
        ));

        match mode {
            "worker" => {
                h.store
                    .recover_whatsapp_flow_binding(&card.id)
                    .await
                    .unwrap();
                h.instance_b
                    .routed
                    .reconcile_whatsapp_form_card(&card.id)
                    .await
                    .unwrap();
            }
            "caller_retry" => {
                let replayed = h.commit_on(&h.instance_b, "k-cu", &selector).await.unwrap();
                assert!(matches!(
                    replayed.delivery,
                    DeliveryOutcome::Confirmed { .. }
                ));
                assert!(replayed.message_ref.is_some());
            }
            "executor" => {}
            _ => unreachable!(),
        }

        let (executor_b, _, mut rx_b) = h.fresh_executor();
        assert!(matches!(
            executor_b.execute(&h.work()).await,
            Disposition::Settled
        ));
        assert!(rx_b.try_recv().is_err(), "mode={mode}");
        assert!(matches!(
            h.stored_target_state().await.phase,
            Phase::Completed {
                durable_cursor: Some(3),
                ..
            }
        ));
        let replayed = h.commit_on(&h.instance_b, "k-cu", &selector).await.unwrap();
        assert!(matches!(
            replayed.delivery,
            DeliveryOutcome::Confirmed { .. }
        ));
        assert!(replayed.message_ref.is_some());
        assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1, "mode={mode}");
    }
}

#[tokio::test]
async fn crash_after_bound_before_reply_store_finish_bridges_without_resending() {
    for fault_guard in [false, true] {
        let h = SuppressionHarness::new(false).await;
        h.accept_turn().await;
        let (card, selector) = h.prepare_ready().await;

        let fault_id = if fault_guard {
            h.guard_record_id()
        } else {
            h.operation_record_id(&selector)
        };
        h.server.fault_after(fault_id, false, false, 1);
        assert!(h
            .commit_on(&h.instance_a, "k-bound", &selector)
            .await
            .is_err());
        assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            h.server.memory.rows.lock().unwrap()[&h.guard_record_id()].version,
            1
        );
        let (stored_card, _) = h.store.load_whatsapp_flow(&card.id).await.unwrap();
        assert!(matches!(
            stored_card.native_whatsapp_flow.as_ref().unwrap().phase,
            FormPhase::Bound { .. }
        ));
        let expected_ref = stored_card.reference.clone().unwrap();

        h.advance_clock(31);
        let (executor_b, _, mut rx_b) = h.fresh_executor();
        assert!(matches!(
            executor_b.execute(&h.work()).await,
            Disposition::Settled
        ));
        assert!(rx_b.try_recv().is_err(), "fault_guard={fault_guard}");
        assert!(matches!(
            h.stored_target_state().await.phase,
            Phase::Completed {
                durable_cursor: Some(3),
                ..
            }
        ));

        let replayed = h
            .commit_on(&h.instance_b, "k-bound", &selector)
            .await
            .unwrap();
        assert!(matches!(
            replayed.delivery,
            DeliveryOutcome::Confirmed { .. }
        ));
        assert_eq!(replayed.message_ref, Some(expected_ref));
        assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn crash_after_declined_before_reply_store_finish_bridges_without_suppression() {
    let h = SuppressionHarness::new(false).await;
    h.accept_turn().await;
    let (card, selector) = h.prepare_ready().await;
    h.graph.reject.store(true, Ordering::SeqCst);

    h.server
        .fault_after(h.operation_record_id(&selector), false, false, 1);
    assert!(h
        .commit_on(&h.instance_a, "k-dec-crash", &selector)
        .await
        .is_err());
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
    let (stored_card, _) = h.store.load_whatsapp_flow(&card.id).await.unwrap();
    assert!(matches!(
        stored_card.native_whatsapp_flow.as_ref().unwrap().phase,
        FormPhase::Declined { .. }
    ));

    let (executor_b, _, mut rx_b) = h.fresh_executor();
    let work = h.work();
    let (disposition, ()) = tokio::join!(executor_b.execute(&work), async {
        let reply = next_durable_reply(&mut rx_b).await;
        let _permit = reply.gate.attempt().await.unwrap();
        assert!(reply.gate.commit());
        reply
            .receipt
            .send(confirmed_receipt("auto-after-declined-crash"))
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

    let replayed = h
        .commit_on(&h.instance_b, "k-dec-crash", &selector)
        .await
        .unwrap();
    assert!(matches!(
        replayed.delivery,
        DeliveryOutcome::Rejected { .. }
    ));
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
}
