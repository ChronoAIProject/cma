use super::*;
use crate::outbox::{
    authority::StoredHomeAuthority,
    home::{tests::settle_claimed_home, HomeRelease, HomeReleaseFailure},
};
use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
use crate::sandbox::{
    worker::fenced_timeout::{RollbackCause, TimeoutPersistence},
    worker_tests::execution_tests::create_receiver::with_create_fixture_receiver,
};
use crate::store::outbox_debts::{ClaimOutcome, DebtPayload, WriteDisposition};
use cma_core_store::create_rollback::home_dispatch::HomeDispatch;
use layer2_core::{sandbox::lifecycle::OpExecPhase, sandbox_shard_id, OutboxStatus};

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn failed_create_keeps_one_home_debt_across_a_lost_dispatch() {
    crate::dependency_test_support::on_test_stack(|| async {
        for journaled in [false, true] {
            for late in [false, true] {
                exercise(journaled, late).await;
            }
        }
    });
}

async fn exercise(journaled: bool, late: bool) {
    let api = Arc::new(PvcApi::default());
    api.hold_post.store(true, Ordering::SeqCst);
    let (fixture, server) = provider_fixture(api.clone(), journaled).await;
    let store = &fixture.store;
    let previous = &fixture.claim;
    let parent = fixture.parent().await;
    let home = &parent.lifecycle.home.as_ref().unwrap().request;
    let storage = fixture.adapter.home_volumes().unwrap();
    let send = storage
        .plan_dispatch(home, &previous.lease.op_id)
        .await
        .unwrap();
    assert!(matches!(
        store
            .core()
            .dispatch_cold_home(previous, home)
            .await
            .unwrap(),
        Some(HomeDispatch::First)
    ));
    // Lose the dispatch acknowledgement, or delay the sole POST past rollback.
    let mut original = Box::pin(send.finish());
    if late {
        tokio::select! {
            _ = api.arrived.notified() => (),
            _ = &mut original => panic!("expected the original POST to block"),
        }
    }
    let mut next = take_over(&fixture).await;
    assert!(matches!(
        store.core().dispatch_cold_home(&next, home).await.unwrap(),
        Some(HomeDispatch::Observe)
    ));
    let writer = store.outbox_debts();
    let rows = fixture.database.collection::<Document>("sandboxes");
    let id = doc! {"_id":parent.id.as_str()};
    next.lease.deadline_at_ms = writer.server_time_ms().await.unwrap() - 1;
    rows.update_one(
        id.clone(),
        doc! {"$set":{"op_lease.deadline_at_ms":next.lease.deadline_at_ms}},
    )
    .await
    .unwrap();
    let cause = RollbackCause::Deadline;
    assert_eq!(
        store
            .sandbox_phases("provisioning")
            .mark_fencing_rollback(&next, Some(cause))
            .await
            .unwrap(),
        Confirmed::Applied(cause)
    );
    next.lease.phase = OpExecPhase::FencingRollback;
    let worker = fixture.worker(&next);
    let (proof, receipt) = with_create_fixture_receiver(store, &next, async {
        let proof = worker
            .fence_create_allocation(store, &next)
            .await
            .unwrap()
            .expect("no compute dispatch is possible after a fenced unbound Home");
        worker
            .capture_create_rollback(store, &next, proof)
            .await
            .unwrap()
            .expect("an unknown Home outcome must not block the failed Create")
    })
    .await;
    let at = layer2_core::now_rfc3339();
    for expected in [Confirmed::Applied(()), Confirmed::Replayed(())] {
        assert_eq!(
            store
                .commit_create_rollback(&next, proof.clone(), cause, receipt.clone(), &at)
                .await
                .unwrap(),
            expected
        );
    }
    assert_eq!(fixture.parent().await.status, SandboxStatus::Failed);
    assert!(store
        .owner_capacity(&parent.owner)
        .await
        .unwrap()
        .counts
        .is_empty());
    let now = writer.server_time_ms().await.unwrap();
    let mut homes = writer
        .due_in(&[sandbox_shard_id(parent.id.as_str())], now, 8)
        .await
        .unwrap()
        .into_iter()
        .filter(|d| matches!(d.payload, DebtPayload::HomeGroup(_)));
    let debt = homes
        .next()
        .expect("the original dispatch still owns a cleanup debt");
    assert!(homes.next().is_none());
    let ClaimOutcome::Claimed(claim) = writer
        .claim_in(&debt, "successor", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("the Home debt must be claimable");
    };
    let release = HomeRelease::new(
        fixture.adapter.clone(),
        Arc::new(StoredHomeAuthority::new(writer.clone())),
    );
    assert!(matches!(
        settle_claimed_home(&release, &debt, &claim, &|| true).await,
        Err(HomeReleaseFailure::Retry(_))
    ));
    assert_eq!(api.deletes.load(Ordering::SeqCst), 0);
    assert!(!rows
        .find_one(id.clone())
        .await
        .unwrap()
        .unwrap()
        .contains_key("op_home_released"));
    if journaled {
        let request = RetireRequest {
            sandbox_id: &parent.id,
            owner: &parent.owner,
            op_id: "delete-failed-create",
            member: "retiring-member",
            now_ms: writer.server_time_ms().await.unwrap(),
        };
        let sealed = store.seal_retirement(&request).await.unwrap();
        assert!(matches!(sealed, RetirementOutcome::Sealed(_)));
        assert_eq!(
            store.seal_retirement(&request).await.unwrap(),
            RetirementOutcome::Replayed(sealed.receipt().clone())
        );
    }
    if late {
        api.release.notify_one();
        let (_, ack) = original.await.unwrap();
        let ack = ack.unwrap();
        let mut other = previous.clone();
        other.lease.op_id = "different-operation".into();
        assert!(store
            .core()
            .retain_home_ack(&other, parent.owner.as_str(), &ack)
            .await
            .is_err());
        assert_eq!(
            store
                .core()
                .retain_home_ack(previous, "another-owner", &ack)
                .await
                .unwrap(),
            cma_core_store::guarded::TransitionOutcome::Superseded
        );
        assert!(matches!(
            settle_claimed_home(&release, &debt, &claim, &|| true).await,
            Err(HomeReleaseFailure::Retry(_))
        ));
        assert_eq!(api.deletes.load(Ordering::SeqCst), 0);
        for _ in 0..2 {
            assert_eq!(
                store
                    .core()
                    .retain_home_ack(previous, parent.owner.as_str(), &ack)
                    .await
                    .unwrap(),
                cma_core_store::guarded::TransitionOutcome::Applied
            );
        }
        api.disk.lock().unwrap().as_mut().unwrap()["metadata"]["uid"] = "replacement-pvc".into();
        assert!(matches!(
            settle_claimed_home(&release, &debt, &claim, &|| true).await,
            Err(HomeReleaseFailure::Retry(_))
        ));
        assert_eq!(api.deletes.load(Ordering::SeqCst), 0);
        api.disk.lock().unwrap().as_mut().unwrap()["metadata"]["uid"] = "original-pvc".into();
        let outcome = settle_claimed_home(&release, &debt, &claim, &|| true)
            .await
            .unwrap();
        let replay = settle_claimed_home(&release, &debt, &claim, &|| true)
            .await
            .unwrap();
        assert_eq!(outcome, replay);
        assert_eq!(
            writer
                .finish_claim(&claim, outcome, writer.server_time_ms().await.unwrap())
                .await
                .unwrap(),
            WriteDisposition::Applied(OutboxStatus::Settled)
        );
        if !journaled {
            assert!(rows
                .find_one(id)
                .await
                .unwrap()
                .unwrap()
                .get_bool("op_home_released")
                .unwrap());
        }
    }
    assert_eq!(api.sends.load(Ordering::SeqCst), usize::from(late));
    assert_eq!(api.deletes.load(Ordering::SeqCst), usize::from(late));
    assert!(fixture
        .adapter
        .runtime_inventory()
        .await
        .unwrap()
        .is_empty());
    server.abort();
    fixture.database.drop().await.unwrap();
}
