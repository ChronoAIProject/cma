//! Real authenticated Mongo multi-node takeover, primary-answer, and legacy form tests.
use super::super::{
    delivery_tests::command,
    replica_test_fixture::receipt,
    test_support,
    tool_reply_gate::{ReplyGate, ToolContext},
    tool_reply_store::{whatsapp_form::form_reply_keys, Admission, ReplyStore},
    *,
};
use super::whatsapp_form_fixture::*;
use crate::{
    delivery::intents::DeliveryOutcome, interactions::whatsapp_flow::Phase as FormPhase,
    whatsapp::forms::test_fixture::message as form_message,
};
use std::{
    sync::{atomic::Ordering, Arc},
    time::Duration,
};

#[tokio::test]
#[ignore = "requires authenticated disposable Mongo replica set"]
async fn ownership_transfer_around_reservation_attempted_confirmed_unbound_and_bound() {
    // 1. Reservation -> ownership transfer: stale owner cannot send or finish; successor fails closed.
    let mut h = FormReplicaHarness::new(51, false).await;
    let (owner, lease) = h.accepted().await;
    let (card, selector) = h.prepare_ready(owner).await;
    let ev = h.event();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    let prepared = h.forms[owner]
        .preflight(
            &h.channel,
            &ev,
            &form_message(),
            &selector,
            "k-xfer-1",
            deadline,
        )
        .await
        .unwrap()
        .ok()
        .unwrap();
    let (op, hash) = form_reply_keys(
        &h.target().id,
        &selector,
        &crate::whatsapp::forms::hash(&"k-xfer-1"),
        &form_message(),
    )
    .unwrap();
    // Backdate only the owner's claim clock so successor holds a live real Mongo lease
    // after owner's reply claim has already expired.
    let backdated = time::OffsetDateTime::now_utc().unix_timestamp() - 35;
    let mut stale_journal = h.journal(owner);
    stale_journal.clock = Arc::new(move || backdated);
    let stale_store = ReplyStore(stale_journal, lease.partition.clone());
    let Admission::Claimed(claim) = stale_store
        .admit_keyed(&h.plan, h.target(), op, hash)
        .await
        .unwrap()
    else {
        panic!("expected form claim")
    };
    drop(h.nodes[owner].worker.take());
    let (successor, mut next_lease) = h.acquire().await;
    assert_ne!(owner, successor);

    let stale_gate = ReplyGate::tool(
        stale_store.clone(),
        &claim,
        ToolContext {
            authority: Arc::new(h.resolvers[owner].clone()),
            plan: h.plan.clone(),
            target: h.target().clone(),
            channel_version: h.channel.version,
            caller: h.caller,
        },
    );
    let sent = h.forms[owner]
        .send_prepared(*prepared, &ev, deadline, Some(stale_gate.as_ref()), true)
        .await
        .unwrap();
    assert!(
        sent.is_none(),
        "stale owner must refuse before MessageAttempted/HTTP"
    );
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        stale_store.finish(&claim, &receipt()).await.err(),
        Some(ExecutionError::LostLease)
    );
    let (stored_card, _) = h.stores[successor]
        .load_whatsapp_flow(&card.id)
        .await
        .unwrap();
    assert!(matches!(
        stored_card.native_whatsapp_flow.as_ref().unwrap().phase,
        FormPhase::Prepared
    ));

    let succ_store = ReplyStore(h.journal(successor), next_lease.partition.clone());
    assert_eq!(
        succ_store.status(&h.plan, h.target()).await.unwrap(),
        ToolReplyStatus::Unknown
    );
    assert_eq!(
        succ_store.close(&h.plan, h.target()).await.unwrap(),
        ToolReplyStatus::Unknown
    );
    let frame = test_support::recovery_frame("fixture-response", 0, true);
    assert!(matches!(
        h.delivery(successor)
            .deliver_frame(
                &h.plan.identity,
                &h.target().id,
                &mut next_lease,
                &frame,
                auto_effect()
            )
            .await
            .unwrap(),
        FrameDelivery::Unknown
    ));
    assert!(h.rx.try_recv().is_err());
    h.cleanup().await;

    // 2. MessageAttempted crash -> takeover: successor preserves Unknown and never resends.
    let mut h = FormReplicaHarness::new(53, false).await;
    let (owner, _lease) = h.accepted().await;
    let (_card, selector) = h.prepare_ready(owner).await;
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    *h.graph.pause.lock().unwrap() = Some((entered.clone(), release.clone()));
    let backdated = time::OffsetDateTime::now_utc().unix_timestamp() - 35;
    let mut inflight = Box::pin(h.commit_on_at_clock(owner, "k-xfer-att", &selector, backdated));
    tokio::select! {
        _ = entered.notified() => {},
        res = &mut inflight => panic!("expected in-flight send, got {}", res.is_ok()),
    }
    drop(inflight);
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
    drop(h.nodes[owner].worker.take());
    let (successor, mut next_lease) = h.acquire().await;
    assert_ne!(owner, successor);
    assert_eq!(
        ReplyStore(h.journal(successor), next_lease.partition.clone())
            .status(&h.plan, h.target())
            .await
            .unwrap(),
        ToolReplyStatus::Unknown
    );
    let frame = test_support::recovery_frame("fixture-response", 0, true);
    assert!(matches!(
        h.delivery(successor)
            .deliver_frame(
                &h.plan.identity,
                &h.target().id,
                &mut next_lease,
                &frame,
                auto_effect()
            )
            .await
            .unwrap(),
        FrameDelivery::Unknown
    ));
    assert!(h.rx.try_recv().is_err());
    let retry = h
        .commit_on(successor, "k-xfer-att", &selector)
        .await
        .ok()
        .unwrap()
        .unwrap();
    assert!(matches!(retry.delivery, DeliveryOutcome::Unknown { .. }));
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
    h.cleanup().await;

    // 3. ConfirmedUnbound before bind/finish -> takeover: successor binds, settles, suppresses.
    let mut h = FormReplicaHarness::new(55, false).await;
    let (owner, lease) = h.accepted().await;
    let (card, selector) = h.prepare_ready(owner).await;
    let key_hash = crate::whatsapp::forms::hash(&"k-xfer-cu");
    let (op, hash) =
        form_reply_keys(&h.target().id, &selector, &key_hash, &form_message()).unwrap();
    let Admission::Claimed(_) = ReplyStore(h.journal(owner), lease.partition.clone())
        .admit_keyed(&h.plan, h.target(), op, hash)
        .await
        .unwrap()
    else {
        panic!("expected form claim")
    };
    let (mut flow_card, mut version) = h.stores[owner].load_whatsapp_flow(&card.id).await.unwrap();
    flow_card.native_whatsapp_flow.as_mut().unwrap().phase = FormPhase::MessageAttempted {
        key: key_hash.clone(),
        attempt: uuid::Uuid::new_v4().to_string(),
    };
    version = h.stores[owner]
        .save_whatsapp_flow(&flow_card, version)
        .await
        .unwrap();
    let a = flow_card.native_whatsapp_flow.as_ref().unwrap();
    let confirmed_at = time::OffsetDateTime::now_utc().unix_timestamp();
    let native = crate::whatsapp::receipts::Receipt {
        kind: "native_whatsapp_receipt_v1".into(),
        group: None,
        original: h.plan.identity.clone(),
        source: a.activity.source.clone(),
        recipient: a.activity.actor.id.clone(),
        message_id: "wamid.mongo.cu".into(),
        consumer: h.target().launch.consumer.clone(),
        provider: a.provider.clone(),
        partition_key: a.original.partition_key.clone(),
        conversation_id: a.original.conversation_id.clone(),
        confirmed_at,
        retained_until: confirmed_at + crate::whatsapp::receipts::RETENTION,
    };
    flow_card.whatsapp_flow_reply_pending = true;
    flow_card.native_whatsapp_flow.as_mut().unwrap().phase = FormPhase::ConfirmedUnbound {
        key: key_hash,
        receipt: native,
    };
    h.stores[owner]
        .save_whatsapp_flow(&flow_card, version)
        .await
        .unwrap();
    drop(h.nodes[owner].worker.take());
    let (successor, mut next_lease) = h.acquire().await;
    assert_ne!(owner, successor);
    assert_eq!(
        ReplyStore(h.journal(successor), next_lease.partition.clone())
            .status(&h.plan, h.target())
            .await
            .unwrap(),
        ToolReplyStatus::Confirmed
    );
    let (bound_card, _) = h.stores[successor]
        .load_whatsapp_flow(&card.id)
        .await
        .unwrap();
    assert!(matches!(
        bound_card.native_whatsapp_flow.as_ref().unwrap().phase,
        FormPhase::Bound { .. }
    ));
    assert!(!bound_card.whatsapp_flow_reply_pending);
    let frame = test_support::recovery_frame("fixture-response", 0, true);
    assert!(matches!(
        h.delivery(successor)
            .deliver_frame(
                &h.plan.identity,
                &h.target().id,
                &mut next_lease,
                &frame,
                auto_effect()
            )
            .await
            .unwrap(),
        FrameDelivery::Settled { receipt: None, .. }
    ));
    assert!(h.rx.try_recv().is_err());
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 0);
    h.cleanup().await;

    // 4. Bound before ReplyStore::finish -> takeover: successor settles proven receipt & suppresses.
    let mut h = FormReplicaHarness::new(57, false).await;
    let (owner, lease) = h.accepted().await;
    let (card, selector) = h.prepare_ready(owner).await;
    let ev = h.event();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    let prepared = h.forms[owner]
        .preflight(
            &h.channel,
            &ev,
            &form_message(),
            &selector,
            "k-xfer-bound",
            deadline,
        )
        .await
        .unwrap()
        .ok()
        .unwrap();
    let (op, hash) = form_reply_keys(
        &h.target().id,
        &selector,
        &crate::whatsapp::forms::hash(&"k-xfer-bound"),
        &form_message(),
    )
    .unwrap();
    let Admission::Claimed(_) = ReplyStore(h.journal(owner), lease.partition.clone())
        .admit_keyed(&h.plan, h.target(), op, hash)
        .await
        .unwrap()
    else {
        panic!("expected form claim")
    };
    let sent = h.forms[owner]
        .send_prepared(*prepared, &ev, deadline, None, true)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(sent.delivery, DeliveryOutcome::Confirmed { .. }));
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
    drop(h.nodes[owner].worker.take());
    let (successor, mut next_lease) = h.acquire().await;
    assert_ne!(owner, successor);
    assert_eq!(
        ReplyStore(h.journal(successor), next_lease.partition.clone())
            .status(&h.plan, h.target())
            .await
            .unwrap(),
        ToolReplyStatus::Confirmed
    );
    let (repaired, _) = h.stores[successor]
        .load_whatsapp_flow(&card.id)
        .await
        .unwrap();
    assert!(!repaired.whatsapp_flow_reply_pending);
    let frame = test_support::recovery_frame("fixture-response", 0, true);
    assert!(matches!(
        h.delivery(successor)
            .deliver_frame(
                &h.plan.identity,
                &h.target().id,
                &mut next_lease,
                &frame,
                auto_effect()
            )
            .await
            .unwrap(),
        FrameDelivery::Settled { receipt: None, .. }
    ));
    assert!(h.rx.try_recv().is_err());
    let replay = h
        .commit_on(successor, "k-xfer-bound", &selector)
        .await
        .ok()
        .unwrap()
        .unwrap();
    assert_eq!(replay.message_ref, sent.message_ref);
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires authenticated disposable Mongo replica set"]
async fn replica_primary_answer_and_legacy_cards_govern_whatsapp_forms() {
    // 1. Form wins in real partitioned Mongo with accepted_answer_receipts = true.
    let mut h = FormReplicaHarness::new(59, true).await;
    let (owner, mut lease) = h.accepted().await;
    let (_card, selector) = h.prepare_ready(owner).await;
    let ok = h
        .commit_on(owner, "k-prim-form", &selector)
        .await
        .ok()
        .unwrap()
        .unwrap();
    assert!(matches!(ok.delivery, DeliveryOutcome::Confirmed { .. }));
    let frame = primary_frame(0, "mongo_primary_1");
    assert!(matches!(
        h.delivery(owner)
            .deliver_frame(
                &h.plan.identity,
                &h.target().id,
                &mut lease,
                &frame,
                auto_effect()
            )
            .await
            .unwrap(),
        FrameDelivery::Settled { .. }
    ));
    assert!(h.rx.try_recv().is_err());
    let ans = h.tools[owner]
        .accepted_answer_receipt(
            h.caller,
            &h.channel,
            AnswerReceiptLookup {
                channel_id: h.channel.id.clone(),
                binding_id: h.target().launch.provider.binding_id.clone(),
                event_id: h.plan.identity.event_id.clone(),
                response_id: "fixture-response".into(),
                item_id: "mongo_primary_1".into(),
            },
        )
        .await
        .unwrap()
        .unwrap();
    let v = serde_json::to_value(&ans.result).unwrap();
    assert_eq!(v["dispatch"], "not_dispatched");
    assert_eq!(v["outcome"], "rejected");
    assert_eq!(v["reason"], "refused_before_dispatch");
    h.cleanup().await;

    // 2. Primary wins first in real partitioned Mongo -> form refused before HTTP.
    let mut h = FormReplicaHarness::new(61, true).await;
    let (owner, mut lease) = h.accepted().await;
    let (card, selector) = h.prepare_ready(owner).await;
    let frame = primary_frame(0, "mongo_primary_2");
    let target_id = h.target().id.clone();
    let delivery = h.delivery(owner);
    let (res, ()) = tokio::join!(
        delivery.deliver_frame(
            &h.plan.identity,
            &target_id,
            &mut lease,
            &frame,
            auto_effect()
        ),
        async {
            let reply = command(&mut h.rx).await;
            let _p = reply.gate.attempt().await.unwrap();
            assert!(reply.gate.commit());
            reply.receipt.send(receipt()).unwrap();
        }
    );
    assert!(matches!(
        res.unwrap(),
        FrameDelivery::Settled {
            receipt: Some(_),
            ..
        }
    ));
    assert!(h.commit_on(owner, "k-prim-loses", &selector).await.is_err());
    assert_eq!(h.graph.calls.load(Ordering::SeqCst), 0);
    let (stored, _) = h.stores[owner].load_whatsapp_flow(&card.id).await.unwrap();
    assert!(matches!(
        stored.native_whatsapp_flow.as_ref().unwrap().phase,
        FormPhase::Prepared
    ));
    h.cleanup().await;

    // 3. Legacy pre-upgrade Bound and MessageAttempted cards with NO ReplyStore guard in real Mongo.
    for unknown in [false, true] {
        let mut h = FormReplicaHarness::new(if unknown { 65 } else { 63 }, true).await;
        let (owner, mut lease) = h.accepted().await;
        let (_card, selector) = h.prepare_ready(owner).await;
        if unknown {
            h.graph.unknown.store(true, Ordering::SeqCst);
        }
        let ev = h.event();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
        h.forms[owner]
            .commit(
                &h.channel,
                &ev,
                &form_message(),
                &selector,
                "k-legacy-mongo",
                deadline,
            )
            .await
            .unwrap();
        assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
        let frame = primary_frame(0, "mongo_legacy_primary");
        assert!(matches!(
            h.delivery(owner)
                .deliver_frame(
                    &h.plan.identity,
                    &h.target().id,
                    &mut lease,
                    &frame,
                    auto_effect()
                )
                .await
                .unwrap(),
            FrameDelivery::Settled { .. }
        ));
        assert!(h.rx.try_recv().is_err());
        assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);
        h.cleanup().await;
    }
}
