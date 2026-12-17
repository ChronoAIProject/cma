use super::*;
use crate::turns::routed::{
    delivery_tests::{accepted, lane, stored},
    projection_store_tests::delta,
    replay_projection::ReplayProjection,
    test_support::*,
    tool_reply_store::{Admission, Kind},
    DeliveryStatus, FrameDelivery, Phase, ReplayEffect,
};
use std::sync::atomic::Ordering;

#[tokio::test]
async fn captured_input_requires_exact_body_and_rechecks_authority_and_lease() {
    let setup = Setup::new(supported()).await;
    let mut lease = accepted(&setup).await;
    let (delivery, mut sends) = lane(&setup);
    let body = setup.journal().body(&lease).await.unwrap();
    let mut changed = body.clone();
    changed.input = vec![serde_json::json!({"role":"user","content":"changed"})];
    assert!(matches!(
        delivery
            .capture_replay(&setup.plan.identity, &setup.target().id, &lease, changed)
            .await,
        Err(ExecutionError::Corrupt)
    ));
    let context = delivery
        .capture_replay(&setup.plan.identity, &setup.target().id, &lease, body)
        .await
        .unwrap();
    let mut replaced = lease.clone();
    replaced.state.body.as_mut().unwrap().hash = "0".repeat(64);
    assert_eq!(context.validate(&replaced), Err(ExecutionError::Invalid));
    let frame = delta(0, "delta");
    let mut projection = ReplayProjection::new("resp_1".into());
    projection
        .project(&frame, context.body(), false, "failed")
        .unwrap();
    setup.current.revoke_at.store(0, Ordering::SeqCst);
    assert!(matches!(
        delivery
            .deliver_captured(
                &context,
                &mut lease,
                &delta(0, "delta"),
                ReplayEffect::NoEffect
            )
            .await,
        Err(ExecutionError::AuthorityChanged)
    ));
    assert!(matches!(
        delivery
            .settle_no_effect(&context, &mut lease, &frame, &projection)
            .await,
        Err(ExecutionError::AuthorityChanged)
    ));
    setup.current.revoke_at.store(usize::MAX, Ordering::SeqCst);
    setup.server.memory.clock.fetch_add(31, Ordering::SeqCst);
    let _successor = setup
        .journal()
        .claim(&setup.plan, setup.target(), "successor")
        .await
        .unwrap();
    assert!(matches!(
        delivery
            .deliver_captured(
                &context,
                &mut lease,
                &delta(0, "delta"),
                ReplayEffect::NoEffect
            )
            .await,
        Err(ExecutionError::LostLease)
    ));
    let writes = setup.server.memory.writes.load(Ordering::SeqCst);
    assert!(matches!(
        delivery
            .settle_no_effect(&context, &mut lease, &frame, &projection)
            .await,
        Err(ExecutionError::LostLease)
    ));
    assert_eq!(setup.server.memory.writes.load(Ordering::SeqCst), writes);
    let http = crate::turns::routed::adapter_test_server::HttpServer::start().await;
    let port = crate::turns::routed::HttpExecutionPort::new(
        http.client(true, std::time::Duration::from_secs(1)),
        setup.port.clone(),
        setup.server.store(),
        setup.journal().clone(),
        setup.current.clone(),
    );
    assert!(matches!(
        port.reattach_captured(&context, &lease, None).await,
        Err(crate::turns::routed::ReattachError::Execution(
            ExecutionError::LostLease
        ))
    ));
    assert!(http.seen().is_empty());
    lease.state.ownership.until = i64::MIN;
    assert!(setup.journal().renewal_due(&lease));
    assert_eq!(
        setup.journal().renew(&mut lease).await,
        Err(ExecutionError::LostLease)
    );
    assert!(sends.try_recv().is_err());
}

#[tokio::test]
async fn no_effect_publication_keeps_projection_checkpoint_and_cursor_atomic_after_write_loss() {
    for large in [false, true] {
        for committed in [false, true] {
            let setup = Setup::new(supported()).await;
            let mut lease = accepted(&setup).await;
            let (delivery, mut sends) = lane(&setup);
            let body = setup.journal().body(&lease).await.unwrap();
            let context = delivery
                .capture_replay(&setup.plan.identity, &setup.target().id, &lease, body)
                .await
                .unwrap();
            let mut projection = ReplayProjection::new("resp_1".into());
            let text = if large {
                "first".repeat(500)
            } else {
                "first".into()
            };
            let first = delta(0, &text);
            assert!(matches!(
                projection
                    .project(&first, context.body(), false, "failed")
                    .unwrap(),
                ReplayEffect::NoEffect
            ));
            let writes = setup.server.memory.writes.load(Ordering::SeqCst);
            assert!(matches!(
                delivery
                    .settle_no_effect(&context, &mut lease, &first, &projection)
                    .await
                    .unwrap(),
                Some(FrameDelivery::Settled {
                    cursor: 0,
                    receipt: None
                })
            ));
            assert_eq!(
                setup.server.memory.writes.load(Ordering::SeqCst) - writes,
                1 + usize::from(large),
                "one target publication plus a chunk only for large projections"
            );
            let second = delta(1, "second");
            projection
                .project(&second, context.body(), false, "failed")
                .unwrap();
            setup
                .server
                .fault(setup.target().id.clone(), committed, false);
            let result = delivery
                .settle_no_effect(&context, &mut lease, &second, &projection)
                .await;
            assert_eq!(result.is_ok(), committed);
            let persisted = stored(&setup).await;
            let expected = u64::from(committed);
            assert!(
                matches!(persisted.phase, Phase::Accepted { durable_cursor: Some(cursor), .. } if cursor == expected)
            );
            let checkpoint = persisted.delivery.unwrap();
            assert_eq!(checkpoint.cursor, expected);
            assert!(matches!(
                checkpoint.status,
                DeliveryStatus::Settled { receipt: None }
            ));
            let restored = setup
                .journal()
                .load_projection(&lease)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(restored.last.unwrap().sequence, expected);
            assert!(sends.try_recv().is_err());
        }
    }
}
#[tokio::test]
async fn no_effect_terminal_cannot_pass_an_unsettled_tool_receipt() {
    let setup = Setup::new(supported()).await;
    let mut lease = accepted(&setup).await;
    let (delivery, mut sends) = lane(&setup);
    let body = setup.journal().body(&lease).await.unwrap();
    let context = delivery
        .capture_replay(&setup.plan.identity, &setup.target().id, &lease, body)
        .await
        .unwrap();
    let frame = recovery_frame("resp_1", 0, true);
    let mut projection = ReplayProjection::new("resp_1".into());
    assert!(matches!(
        projection
            .project(&frame, context.body(), false, "failed")
            .unwrap(),
        ReplayEffect::NoEffect
    ));
    let store = ReplyStore(setup.journal().clone(), None);
    assert!(matches!(
        store
            .admit(&setup.plan, setup.target(), Kind::Tool, "a".repeat(64))
            .await
            .unwrap(),
        Admission::Claimed(_)
    ));
    assert!(matches!(
        delivery
            .settle_no_effect(&context, &mut lease, &frame, &projection)
            .await,
        Err(ExecutionError::Busy)
    ));
    assert!(lease.state.projection.is_none());
    assert!(lease.state.delivery.is_none());
    assert!(matches!(
        lease.state.phase,
        Phase::Accepted {
            durable_cursor: None,
            ..
        }
    ));
    assert!(sends.try_recv().is_err());
}

#[tokio::test]
async fn dispatcher_plan_token_avoids_reloading_admission_but_keeps_a_fresh_lease_read() {
    let setup = Setup::new(supported()).await;
    let crate::turns::routed::DispatchOutcome::Replay {
        lease, body, plan, ..
    } = setup.dispatch().await.unwrap()
    else {
        panic!("accepted replay");
    };
    let (delivery, _) = lane(&setup);
    setup
        .server
        .memory
        .interaction_reads
        .lock()
        .unwrap()
        .clear();
    let context = delivery
        .capture_replay_plan(plan, &lease, *body)
        .await
        .unwrap();
    assert_eq!(context.plan().admission_id, setup.plan.admission_id);
    assert_eq!(context.target().id, setup.target().id);
    let reads = setup.server.memory.interaction_reads.lock().unwrap();
    assert_eq!(reads.len(), 1);
    assert_eq!(reads.get(&setup.target().id), Some(&1));
}

#[tokio::test]
async fn replay_plan_token_rejects_a_changed_admission_body_target_or_lease_version() {
    for changed in 0..4 {
        let setup = Setup::new(supported()).await;
        let crate::turns::routed::DispatchOutcome::Replay {
            mut lease,
            mut body,
            mut plan,
            ..
        } = setup.dispatch().await.unwrap()
        else {
            panic!("accepted replay");
        };
        let expected = match changed {
            0 => {
                std::sync::Arc::make_mut(&mut plan.plan)
                    .request_hash
                    .push('0');
                ExecutionError::Invalid
            }
            1 => {
                body.input[0]["content"] = "changed frozen input".into();
                ExecutionError::Corrupt
            }
            2 => {
                setup.journal().renew(&mut lease).await.unwrap();
                ExecutionError::LostLease
            }
            _ => {
                plan.target = usize::MAX;
                ExecutionError::Invalid
            }
        };
        let (delivery, mut sends) = lane(&setup);
        assert_eq!(
            delivery
                .capture_replay_plan(plan, &lease, *body)
                .await
                .err(),
            Some(expected)
        );
        assert!(sends.try_recv().is_err());
    }
}
