use super::*;
use crate::sandbox::{
    worker::fenced_timeout::{RollbackCause, TimeoutPersistence},
    worker_tests::execution_tests::create_receiver::with_create_fixture_receiver,
};
use crate::store::warm_pools_v2::{
    adapter_contract::DetachedHomeAuthority, detached_home::DETACHED_AUTHORITY,
};
use layer2_core::sandbox::{
    lifecycle::OpExecPhase, store::SandboxEventStore, RuntimeBinding, SandboxEventKind, SandboxHome,
};
use mongodb::bson::serialize_to_document;

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn detached_home_rollback_recovers_an_absent_member_after_takeover() {
    crate::dependency_test_support::on_test_stack(|| async {
        for original_engine in [false, true] {
            assert_detached_home_rollback_after_switch(original_engine).await;
        }
    });
}

async fn assert_detached_home_rollback_after_switch(original_engine: bool) {
    let mut fixture = ColdHomeFixture::new(Vec::new()).await;
    let parent = fixture.parent().await;
    let (adapter, target, server) =
        crate::composition::absent_native_allocation(parent.id.as_str()).await;
    fixture.adapter = adapter;
    let home = SandboxHome {
        request: target.home,
        receipt: target.receipt,
        released: false,
        native_pool: None,
    };
    let attachment = home.attachment().unwrap();
    let receipt = &attachment.receipt;
    let native = receipt.native_authority.as_deref().unwrap();
    let detached = DetachedHomeAuthority {
        claim_name: native.claim.name.clone(),
        claim_uid: native.claim.uid.clone(),
        sandbox_name: native.claim.sandbox_name.clone().unwrap(),
        sandbox_uid: native.sandbox_uid.clone(),
        pvc_name: receipt.storage_reference.clone(),
        pvc_uid: native.pvc_uid.clone(),
        pool_id: native.claim.request.pool.config_sha256.clone(),
        image: native.claim.request.pool.spec.image.uri.clone(),
        home_attachment: attachment.clone(),
        home_receipt: receipt.clone(),
    };
    let runtime = RuntimeBinding {
        runtime_id: format!(
            "agent-sandbox:{}:{}",
            detached.sandbox_name, detached.sandbox_uid
        ),
        runtime_version: detached.image.clone(),
        provision_generation: Some(1),
        boot_id: Some("a".repeat(32)),
        bound_at: layer2_core::now_rfc3339(),
    };
    let store = &fixture.store;
    let rows = fixture.database.collection::<Document>("sandboxes");
    let id = doc! {"_id":parent.id.as_str()};
    let expired = store.outbox_debts().server_time_ms().await.unwrap() - 1;
    rows.update_one(
        id.clone(),
        doc! {"$set":{
            DETACHED_AUTHORITY:serialize_to_document(&detached).unwrap(),
            "record.lifecycle.home":serialize_to_document(&home).unwrap(),
            "record.lifecycle.runtime_generation_high_water":1_i64,
            "runtime_version":&runtime.runtime_version,
            "record.runtime":serialize_to_document(&runtime).unwrap(),
            "op_lease.deadline_at_ms":expired,
        }},
    )
    .await
    .unwrap();
    let mut first = fixture.claim.clone();
    first.lease.deadline_at_ms = expired;
    let cause = RollbackCause::Deadline;
    assert_eq!(
        store
            .sandbox_phases("provisioning")
            .mark_fencing_rollback(&first, Some(cause))
            .await
            .unwrap(),
        Confirmed::Applied(cause)
    );
    first.lease.phase = OpExecPhase::FencingRollback;
    let worker = fixture.worker_with_engine(&first, original_engine);
    with_create_fixture_receiver(store, &first, async {
        assert!(worker
            .fence_create_allocation(store, &first)
            .await
            .unwrap()
            .is_none());
    })
    .await;
    let (_, original, checkpoint) = store
        .read_detached_v2_create_rollback(&first)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(original, detached);
    assert!(checkpoint.is_some());
    let mut next = first.clone();
    for _ in 0..3 {
        let previous = next;
        next = take_over(&fixture).await;
        assert!(next.lease.op_fence > previous.lease.op_fence);
        assert_eq!(next.lease.op_id, first.lease.op_id);
        assert_eq!(
            next.lease.originating_fence(),
            first.lease.originating_fence()
        );
        assert_eq!(next.lease.deadline_at_ms, first.lease.deadline_at_ms);
        assert!(store
            .read_detached_v2_create_rollback(&previous)
            .await
            .unwrap()
            .is_none());
        let (_, retained, known) = store
            .read_detached_v2_create_rollback(&next)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(retained, detached);
        assert_eq!(known, checkpoint);
    }
    let worker = fixture.worker_with_engine(&next, !original_engine);
    if !original_engine {
        use cma_core_store::create_rollback::terminal_receipt::PREPARED_CLAIM_CLEANUP;

        let original = checkpoint.as_ref().unwrap();
        let mut changed = original.clone();
        let member = changed
            .members
            .iter_mut()
            .find(|member| member.name == detached.sandbox_name && member.uid == detached.sandbox_uid)
            .unwrap();
        member.pvc_uid = Some("foreign-pvc".into());
        assert_ne!(changed, *original);
        changed.validate().unwrap();

        let refused = with_create_fixture_receiver(store, &next, async {
            worker
                .fence_and_capture_after_test_read(store, &next, async {
                    let changed = rows
                        .update_one(
                            id.clone(),
                            doc! {"$set": {
                                PREPARED_CLAIM_CLEANUP: serialize_to_document(&changed).unwrap()
                            }},
                        )
                        .await
                        .unwrap();
                    assert_eq!(changed.modified_count, 1);
                })
                .await
                .unwrap()
        })
        .await;
        assert!(refused.is_none(), "capture must refuse a changed checkpoint");
        let restored = rows
            .update_one(
                id.clone(),
                doc! {"$set": {
                    PREPARED_CLAIM_CLEANUP: serialize_to_document(original).unwrap()
                }},
            )
            .await
            .unwrap();
        assert_eq!(restored.modified_count, 1);
    }
    let (proof, receipt) = with_create_fixture_receiver(store, &next, async {
        worker
            .fence_and_capture_create_rollback(store, &next)
            .await
            .unwrap()
            .expect("retain the original Home through rollback")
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
    let failed = fixture.parent().await;
    assert_eq!(failed.status, SandboxStatus::Failed);
    assert!(failed.runtime.is_none());
    assert_eq!(failed.lifecycle.home.as_deref(), Some(&home));
    let events = store.sandbox_events(&parent.id, 0, 50).await.unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(&event.kind, SandboxEventKind::Failed { .. }))
            .count(),
        1,
    );
    assert!(store
        .owner_capacity(&parent.owner)
        .await
        .unwrap()
        .counts
        .is_empty());
    server.abort();
    fixture.database.drop().await.unwrap();
}
