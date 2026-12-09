use super::*;
use crate::turns::routed::{
    delivery_tests::{accepted, lane, stored},
    projection_store_tests::delta,
    test_support::*,
    tool_reply_store::{Admission, Kind, ReplyStore},
    FrameDelivery,
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

async fn setup() -> Setup {
    Setup::with_request(
        supported(),
        fixture::request(
            |value| {
                fixture::targets(value);
                value["reply"]["auto_final"] = false.into();
            },
            fixture::message("batch input"),
        ),
    )
    .await
}
fn batch(lease: &Lease, body: &FrozenTurn, terminal: bool) -> NoEffectBatch {
    let mut batch = NoEffectBatch::new(lease, &ReplayProjection::new("resp_1".into()))
        .unwrap()
        .unwrap();
    for frame in [recovery_frame("resp_1", 0, false), delta(1, "answer")] {
        assert!(batch
            .push(frame, body, false, false, "failed")
            .unwrap()
            .is_none());
    }
    if terminal {
        assert!(batch
            .push(
                recovery_frame("resp_1", 2, true),
                body,
                false,
                false,
                "failed"
            )
            .unwrap()
            .is_none());
    }
    batch
}

#[tokio::test]
async fn lost_batch_cas_never_publishes_only_its_cursor_or_projection() {
    for committed in [false, true] {
        let setup = setup().await;
        let mut lease = accepted(&setup).await;
        let (delivery, mut sends) = lane(&setup);
        let body = setup.journal().body(&lease).await.unwrap();
        let batch = batch(&lease, &body, false);
        let context = delivery
            .capture_replay(&setup.plan.identity, &setup.target().id, &lease, body)
            .await
            .unwrap();
        setup
            .server
            .fault(setup.target().id.clone(), committed, false);
        let result = delivery
            .settle_no_effect_batch(&context, &mut lease, &batch)
            .await;
        assert_eq!(result.is_ok(), committed);
        let persisted = stored(&setup).await;
        let Phase::Accepted { durable_cursor, .. } = persisted.phase else {
            panic!("accepted custody");
        };
        assert_eq!(durable_cursor, committed.then_some(1));
        let projection = setup.journal().load_projection(&lease).await.unwrap();
        assert_eq!(
            projection
                .as_ref()
                .and_then(|value| value.last.as_ref())
                .map(|last| last.sequence),
            durable_cursor
        );
        assert_eq!(
            persisted.delivery.as_ref().map(|value| value.cursor),
            durable_cursor
        );
        if let Some(checkpoint) = persisted.delivery {
            assert!(checkpoint.status.settled());
        }
        assert!(sends.try_recv().is_err());
    }
}

#[tokio::test]
async fn invalid_middle_frame_is_rejected_before_any_batch_publication() {
    for mutation in 0..3 {
        let setup = setup().await;
        let lease = accepted(&setup).await;
        let body = setup.journal().body(&lease).await.unwrap();
        let mut batch = NoEffectBatch::new(&lease, &ReplayProjection::new("resp_1".into()))
            .unwrap()
            .unwrap();
        let writes = setup.server.memory.writes.load(Ordering::SeqCst);
        batch
            .push(delta(0, "first"), &body, false, false, "failed")
            .unwrap();
        let mut frame = delta(1, "second");
        match mutation {
            0 => frame.raw["sequence_number"] = 99.into(),
            1 => frame.raw["response_id"] = "foreign-response".into(),
            _ => frame.raw["delta"] = "different parsed data".into(),
        }
        assert!(batch.push(frame, &body, false, false, "failed").is_err());
        assert_eq!(setup.server.memory.writes.load(Ordering::SeqCst), writes);
        let state = stored(&setup).await;
        assert!(state.projection.is_none() && state.delivery.is_none());
        assert!(matches!(
            state.phase,
            Phase::Accepted {
                durable_cursor: None,
                ..
            }
        ));
    }
}

#[tokio::test]
async fn tool_admission_racing_a_terminal_batch_blocks_the_whole_publication() {
    let setup = setup().await;
    let mut lease = accepted(&setup).await;
    let (delivery, mut sends) = lane(&setup);
    let body = setup.journal().body(&lease).await.unwrap();
    let batch = batch(&lease, &body, true);
    let context = delivery
        .capture_replay(&setup.plan.identity, &setup.target().id, &lease, body)
        .await
        .unwrap();
    let store = ReplyStore(setup.journal().clone(), None);
    let Admission::Claimed(claim) = store
        .admit(&setup.plan, setup.target(), Kind::Tool, "a".repeat(64))
        .await
        .unwrap()
    else {
        panic!("tool claim");
    };
    assert!(matches!(
        delivery
            .settle_no_effect_batch(&context, &mut lease, &batch)
            .await,
        Err(ExecutionError::Busy)
    ));
    assert!(stored(&setup).await.projection.is_none());
    store
        .finish(
            &claim,
            &crate::delivery::durable::receipt_for(
                crate::delivery::intents::DeliveryOutcome::Confirmed {
                    platform_message_id: Some("tool-answer".into()),
                },
            ),
        )
        .await
        .unwrap();
    assert!(matches!(
        delivery
            .settle_no_effect_batch(&context, &mut lease, &batch)
            .await
            .unwrap(),
        FrameDelivery::Settled {
            cursor: 2,
            receipt: None
        }
    ));
    assert!(
        store
            .load(&setup.plan, setup.target())
            .await
            .unwrap()
            .closed
    );
    assert!(batch.projection().terminal_acknowledged(&lease));
    assert!(sends.try_recv().is_err());
}

struct Verified(
    Arc<AtomicUsize>,
    Option<Arc<crate::ingress::routing_store::test_server::Memory>>,
);
impl crate::turns::execution_receipt::ExecutionReceiptVerifier for Verified {
    fn verify(
        &self,
        scope: &crate::turns::execution_receipt::ExecutionScope,
        terminal: &serde_json::Value,
    ) -> Option<crate::turns::execution_receipt::ExecutionReceipt> {
        if terminal["id"] != scope.response_id {
            return None;
        }
        self.0.fetch_add(1, Ordering::SeqCst);
        if let Some(memory) = &self.1 {
            memory.unavailable_reads.store(1, Ordering::SeqCst);
        }
        Some(crate::turns::execution_receipt::ExecutionReceipt {
            scope: scope.clone(),
            reference: "batch-executor".into(),
        })
    }
}

#[tokio::test]
async fn terminal_batch_retains_verified_attribution_and_completed_activity() {
    use crate::{
        activity::ActivityStore,
        ingress::routing_store::test_server::{Row, Server},
        turns::{execution_receipt::ExecutionVerifiers, routed::Dispatcher},
    };
    for mode in 0..3 {
        let request = fixture::request(
            |value| {
                fixture::targets(value);
                value["reply"]["auto_final"] = false.into();
            },
            fixture::message("verified batch"),
        );
        let mut setup = Setup::with_request(supported(), request.clone()).await;
        let activity_records = Server::start_realtime().await;
        activity_records.memory.channels.lock().unwrap().insert(
            setup.plan.identity.record_id.to_string(),
            Row {
                owner: setup.plan.identity.owner.clone(),
                blob: cmaeg_core::seal::seal_blob(
                    &fixture::keys(),
                    &serde_json::to_vec(&request.channel.definition.to_blob_json()).unwrap(),
                )
                .unwrap(),
                expiry: time::OffsetDateTime::now_utc().unix_timestamp() + 3600,
                version: 1,
            },
        );
        let activity = Arc::new(
            ActivityStore::new(activity_records.records.clone(), Arc::new(fixture::keys()))
                .with_execution_attribution(true),
        );
        activity.received(&request).await.unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let verifiers = ExecutionVerifiers::new(true).with_provider(
            setup.target().launch.provider.slug.clone(),
            Arc::new(Verified(
                calls.clone(),
                (mode == 2).then(|| activity_records.memory.clone()),
            )),
        );
        let journal = setup
            .journal()
            .clone()
            .with_activity(activity.clone())
            .with_execution_verifiers(Arc::new(verifiers));
        setup.dispatcher = Dispatcher::new(
            setup.server.store(),
            journal,
            setup.current.clone(),
            setup.port.clone(),
        );
        let mut lease = accepted(&setup).await;
        let body = setup.journal().body(&lease).await.unwrap();
        let batch = batch(&lease, &body, true);
        let (delivery, mut sends) = lane(&setup);
        let context = delivery
            .capture_replay(&setup.plan.identity, &setup.target().id, &lease, body)
            .await
            .unwrap();
        if mode == 0 {
            delivery
                .settle_no_effect_batch(&context, &mut lease, &batch)
                .await
                .unwrap();
        } else {
            let result = delivery
                .settle_no_effect_batch_for_executor(&context, &mut lease, &batch)
                .await;
            if mode == 2 {
                assert!(matches!(result, Err(ExecutionError::Unavailable)));
                assert!(matches!(lease.state.phase, Phase::Completed { .. }));
                assert!(matches!(
                    setup.dispatch().await.unwrap(),
                    crate::turns::routed::DispatchOutcome::Terminal(Phase::Completed { .. })
                ));
                assert_eq!(setup.port.starts.lock().unwrap().len(), 1);
            } else {
                assert!(result.unwrap().1);
            }
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(lease
            .state
            .delivery
            .as_ref()
            .unwrap()
            .execution_attribution
            .is_some());
        let page = activity
            .latest(
                &setup.plan.identity.owner,
                setup.plan.identity.record_id.as_str(),
            )
            .await
            .unwrap();
        let retained = page.items[0]
            .consumers
            .iter()
            .find(|consumer| consumer.consumer_id == setup.target().launch.consumer.as_str())
            .unwrap();
        assert_eq!(retained.execution_attributions.len(), 1);
        let public = crate::activity::public_page(&page);
        let consumer = public.items[0]
            .consumers
            .iter()
            .find(|consumer| consumer.consumer_id == setup.target().launch.consumer.as_str())
            .unwrap();
        assert_eq!(consumer.state, crate::activity::ConsumerState::Completed);
        assert_eq!(
            consumer.execution_reference.as_deref(),
            Some("batch-executor")
        );
        assert!(sends.try_recv().is_err());
    }
}

#[tokio::test]
async fn executor_terminal_batch_completes_and_releases_in_one_target_write() {
    for fault in [
        None,
        Some((false, false)),
        Some((true, false)),
        Some((true, true)),
    ] {
        let setup = setup().await;
        let mut lease = accepted(&setup).await;
        let (delivery, mut sends) = lane(&setup);
        let body = setup.journal().body(&lease).await.unwrap();
        let batch = batch(&lease, &body, true);
        let context = delivery
            .capture_replay(&setup.plan.identity, &setup.target().id, &lease, body)
            .await
            .unwrap();
        let version = lease.state.version;
        let until = lease.state.ownership.until;
        if let Some((committed, lost_read)) = fault {
            setup
                .server
                .fault(setup.target().id.clone(), committed, lost_read);
        }
        let result = delivery
            .settle_no_effect_batch_for_executor(&context, &mut lease, &batch)
            .await;
        let committed = fault.is_none_or(|(committed, _)| committed);
        assert_eq!(
            result.is_ok(),
            fault.is_none_or(|(committed, lost_read)| committed && !lost_read)
        );
        if let Ok((delivered, released)) = result {
            assert!(released);
            assert!(matches!(
                delivered,
                FrameDelivery::Settled {
                    cursor: 2,
                    receipt: None
                }
            ));
        }
        let saved = stored(&setup).await;
        assert_eq!(
            setup
                .journal()
                .read_record(&setup.target().id)
                .await
                .unwrap()
                .unwrap()
                .version,
            version + u64::from(committed)
        );
        assert_eq!(
            matches!(
                saved.phase,
                Phase::Completed {
                    durable_cursor: Some(2),
                    ..
                }
            ),
            committed
        );
        assert_eq!(
            saved.ownership.until,
            if committed {
                (setup.journal().clock)()
            } else {
                until
            }
        );
        assert_eq!(saved.projection.is_some(), committed);
        setup.server.memory.clock.fetch_add(31, Ordering::SeqCst);
        match setup.dispatch().await.unwrap() {
            crate::turns::routed::DispatchOutcome::Terminal(Phase::Completed { .. }) => {
                assert!(committed)
            }
            crate::turns::routed::DispatchOutcome::Replay { mut lease, .. } => {
                assert!(!committed);
                let body = setup.journal().body(&lease).await.unwrap();
                let batch = self::batch(&lease, &body, true);
                let context = delivery
                    .capture_replay(&setup.plan.identity, &setup.target().id, &lease, body)
                    .await
                    .unwrap();
                assert!(
                    delivery
                        .settle_no_effect_batch_for_executor(&context, &mut lease, &batch)
                        .await
                        .unwrap()
                        .1
                );
            }
            _ => panic!("accepted response must recover without repost"),
        }
        assert_eq!(setup.port.starts.lock().unwrap().len(), 1);
        assert!(sends.try_recv().is_err());
    }
}

#[tokio::test]
async fn terminal_batch_cannot_outlive_its_lease_while_closing_replies() {
    let setup = setup().await;
    let mut lease = accepted(&setup).await;
    let (delivery, _) = lane(&setup);
    let body = setup.journal().body(&lease).await.unwrap();
    let batch = batch(&lease, &body, true);
    let context = delivery
        .capture_replay(&setup.plan.identity, &setup.target().id, &lease, body)
        .await
        .unwrap();
    let clock = setup.server.memory.clock.clone();
    *setup.server.memory.after_write.lock().unwrap() = Some(Arc::new(move || {
        clock.fetch_add(31, Ordering::SeqCst);
    }));
    assert!(matches!(
        delivery
            .settle_no_effect_batch_for_executor(&context, &mut lease, &batch)
            .await,
        Err(ExecutionError::LostLease)
    ));
    let retained = stored(&setup).await;
    assert!(retained.projection.is_none());
    assert!(matches!(
        retained.phase,
        Phase::Accepted {
            durable_cursor: None,
            ..
        }
    ));
}
