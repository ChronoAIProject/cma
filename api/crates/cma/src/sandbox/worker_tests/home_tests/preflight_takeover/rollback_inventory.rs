use super::{take_over, ColdHomeFixture, HomeVolumeAttachment, HomeVolumeReceipt, Homes};
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, ExecError, RollbackCause, TimeoutPersistence,
};
use crate::sandbox::worker::native_create::RollbackHome;
use crate::sandbox::worker_tests::execution_tests::create_receiver::with_create_fixture_receiver;
use crate::store::HomeDispatch;
use layer2_core::sandbox::{lifecycle::OpExecPhase, SandboxStoreError};
use mongodb::bson::{doc, Document};

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn cold_home_rollback_inventory_keeps_the_exact_original_row() {
    crate::dependency_test_support::on_test_stack(|| async {
        let fixture = ColdHomeFixture::new(Vec::new()).await;
        let store = &fixture.store;
        let parent = fixture.parent().await;
        let request = &parent.lifecycle.home.as_ref().unwrap().request;
        assert!(matches!(
            store
                .dispatch_cold_home(&fixture.claim, request)
                .await
                .unwrap(),
            Some(HomeDispatch::First)
        ));

        let mut ctx = take_over(&fixture).await;
        let clock = store.outbox_debts();
        ctx.lease.deadline_at_ms = clock.server_time_ms().await.unwrap() - 1;
        fixture
            .database
            .collection::<Document>("sandboxes")
            .update_one(
                doc! {"_id": parent.id.as_str()},
                doc! {"$set": {"op_lease.deadline_at_ms": ctx.lease.deadline_at_ms}},
            )
            .await
            .unwrap();
        assert_eq!(
            store
                .sandbox_phases("provisioning")
                .mark_fencing_rollback(&ctx, Some(RollbackCause::Deadline))
                .await
                .unwrap(),
            Confirmed::Applied(RollbackCause::Deadline)
        );
        ctx.lease.phase = OpExecPhase::FencingRollback;

        let original = HomeVolumeAttachment {
            request: request.clone(),
            receipt: HomeVolumeReceipt {
                native_authority: None,
                volume_id: request.volume_id.clone(),
                request_sha256: request.computed_sha256(),
                storage_reference: "fixture-home".into(),
                storage_generation: "original-storage-generation".into(),
            },
        };
        let mut foreign_sandbox = original.clone();
        foreign_sandbox.request.sandbox_id = "another-sandbox".into();
        foreign_sandbox.receipt.request_sha256 = foreign_sandbox.request.computed_sha256();
        let mut foreign_volume = original.clone();
        foreign_volume.request.volume_id = "another-volume".into();
        foreign_volume.receipt.volume_id = foreign_volume.request.volume_id.clone();
        foreign_volume.receipt.request_sha256 = foreign_volume.request.computed_sha256();
        let decoys = [foreign_sandbox, foreign_volume];
        let worker = fixture.worker(&ctx);
        with_create_fixture_receiver(store, &ctx, async {
            let proof = worker.fence_create_allocation(store, &ctx).await.unwrap()
                .expect("the expired Home dispatch must exclude compute");

            replace_inventory(&fixture.homes, decoys.iter().chain([&original]));
            let (_, captured) = worker.capture_create_rollback(store, &ctx, proof.clone()).await.unwrap()
                .expect("one exact Home row supplies rollback custody");
            assert!(matches!(captured.observed_home, Some(RollbackHome::Observed(receipt)) if *receipt == original.receipt));

            replace_inventory(&fixture.homes, decoys.iter().chain([&original, &original]));
            assert!(matches!(
                worker.capture_create_rollback(store, &ctx, proof.clone()).await,
                Err(ExecError::Store(SandboxStoreError::Conflict))
            ));

            let mut changed_request = original.clone();
            changed_request.request.policy.capacity_gib += 1;
            changed_request.receipt.request_sha256 = changed_request.request.computed_sha256();
            replace_inventory(&fixture.homes, decoys.iter().chain([&changed_request]));
            assert!(matches!(
                worker.capture_create_rollback(store, &ctx, proof.clone()).await,
                Err(ExecError::Store(SandboxStoreError::Conflict))
            ));

            let mut changed_receipt = original.clone();
            changed_receipt.receipt.volume_id = "another-volume".into();
            replace_inventory(&fixture.homes, decoys.iter().chain([&changed_receipt]));
            assert!(matches!(
                worker.capture_create_rollback(store, &ctx, proof.clone()).await,
                Err(ExecError::Store(SandboxStoreError::Corrupt(_)))
            ));

            replace_inventory(&fixture.homes, &decoys);
            let (_, captured) = worker.capture_create_rollback(store, &ctx, proof).await.unwrap()
                .expect("an expired original Home dispatch retains outstanding release");
            assert!(matches!(captured.observed_home, Some(RollbackHome::Outstanding)));
        }).await;
        fixture.database.drop().await.unwrap();
    });
}

fn replace_inventory<'a>(homes: &Homes, rows: impl IntoIterator<Item = &'a HomeVolumeAttachment>) {
    // Fixture keys preserve provider order, including multiple rows with one volume ID.
    *homes.disks.lock().unwrap() = rows
        .into_iter()
        .enumerate()
        .map(|(index, row)| (format!("{index:02}"), row.clone()))
        .collect();
}
