use super::*;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, RollbackCause, TimeoutPersistence,
};
use crate::store::{ImageUpdateBatchDispatch, ImageUpdatePublication};
use layer2_core::sandbox::store::{
    SandboxEventStore, SandboxLifecycleCommand, SandboxLifecycleCommandStore,
};
use layer2_core::sandbox::SandboxEventKind;
use mongodb::bson::{self, doc, Document};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn unpublished_recovery_reopens_then_resumes_owner_pause_exactly_once() {
    exercise_owner_pause(false, Some("Paused by you.".into())).await;
    exercise_owner_pause(false, None).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn unpublished_recovery_anchor_reopens_then_resumes_owner_pause() {
    exercise_owner_pause(true, Some("Paused by you.".into())).await;
}

async fn exercise_owner_pause(rollback: bool, notice: Option<String>) {
    let f = FencedNativeFixture::new().await;
    let created = f.create_with_empty_bootstrap_roster().await;
    let active = f
        .drive(&created.id, SandboxStatus::Active, &runtime_image())
        .await;
    f.store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            active.id.clone(),
            active.owner.clone(),
            layer2_core::now_rfc3339(),
            notice.clone(),
        ))
        .await
        .unwrap();
    let pausing = f.stored(&active.id).await;
    assert_eq!(pausing.status, SandboxStatus::Pausing);
    let original_pause = pausing.in_flight_operation().unwrap().clone();
    assert_eq!(original_pause.op_kind, MajorOpKind::PauseSandbox);
    let now = SystemTime::now();
    let (snapshot, workspace) =
        prepare_stalled(&*f.store, &f.provider.backend, pausing, now, None).await;
    assert_eq!(
        snapshot
            .sandbox
            .retained_home_recovery()
            .unwrap()
            .resume_pause
            .as_ref()
            .unwrap()
            .notice,
        notice
    );
    let verifier = crate::sandbox::unpublished_recovery::UnpublishedRuntimeRecovery::new(
        f.adapter(TARGET),
        "test".into(),
    );
    let proof = verifier.verify(&snapshot).await.unwrap();
    let admitted = f
        .store
        .admit_unpublished_runtime_recovery(SandboxUnpublishedRecoveryRequest {
            snapshot,
            proof,
            target_runtime_version: TARGET.into(),
            released_runtime: None,
            automatic: false,
            requested_at: rfc3339_at(now),
        })
        .await
        .unwrap();
    assert_eq!(
        admitted
            .retained_home_recovery()
            .unwrap()
            .resume_pause
            .as_ref()
            .unwrap()
            .notice,
        notice
    );
    assert_ne!(admitted.lifecycle.paused_notice, notice);
    let recorded = record_quiescence(&f, &admitted).await;
    let mut ctx = f.context(&admitted.id).await;
    if rollback {
        let cause = RollbackCause::EffectRefused;
        assert_eq!(
            f.store
                .sandbox_phases("rotating")
                .mark_fencing_rollback(&ctx, Some(cause))
                .await
                .unwrap(),
            Confirmed::Applied(cause)
        );
        ctx.lease.phase = OpExecPhase::FencingRollback;
    }
    let resumed = f.drive(&admitted.id, SandboxStatus::Pausing, TARGET).await;
    let successor = resumed.in_flight_operation().unwrap().clone();
    let successor_key = ctx
        .keys()
        .supervisor_operation_key("update.recovery_resume_pause");
    assert_eq!(successor.op_kind, MajorOpKind::PauseSandbox);
    assert_eq!(successor.op_id, successor_key.as_str());
    assert_ne!(successor.op_id, original_pause.op_id);
    assert_eq!(successor.originating_fence(), ctx.lease.op_fence + 1);
    assert_eq!(resumed.lifecycle.paused_notice, notice);
    assert!(resumed.lifecycle.unpublished_recovery.is_none());
    assert!(resumed
        .retained_home_recovery()
        .unwrap()
        .resume_pause
        .is_none());
    assert_eq!(resumed.lifecycle.home, recorded.lifecycle.home);
    let runtime = resumed.runtime.as_ref().unwrap();
    assert_eq!(
        runtime.runtime_version,
        if rollback {
            active.runtime.as_ref().unwrap().runtime_version.as_str()
        } else {
            TARGET
        }
    );
    assert_eq!(
        runtime.provision_generation,
        Some(if rollback { 4 } else { 3 })
    );
    assert_eq!(
        f.store.get_workspace(&workspace.id).await.unwrap(),
        Some(workspace)
    );
    let rows = f.database().collection::<Document>("sandboxes");
    let id = doc! {"_id": admitted.id.as_str()};
    let row = rows.find_one(id.clone()).await.unwrap().unwrap();
    let receipt = row.get_document("op_image_update_result").unwrap();
    assert_eq!(receipt.get_bool("rollback").unwrap(), rollback);
    assert_eq!(receipt.get_str("operation_id").unwrap(), ctx.lease.op_id);
    assert_eq!(
        receipt.get_i64("write_fence").unwrap(),
        i64::try_from(ctx.lease.op_fence).unwrap()
    );
    let handoff = receipt.get_document("recovery_pause").unwrap();
    assert_eq!(handoff.get_str("operation_id").unwrap(), successor.op_id);
    assert_eq!(
        handoff.get("notice"),
        Some(&bson::serialize_to_bson(&notice).unwrap())
    );
    if !rollback {
        assert_replay(&f, &ctx, &row).await;
    }
    let finished = f.drive(&admitted.id, SandboxStatus::Paused, TARGET).await;
    assert_eq!(finished.lifecycle.paused_notice, notice);
    assert_eq!(finished.operation_lease().unwrap().op_id, successor.op_id);
    assert_eq!(
        finished.operation_lease().unwrap().originating_fence(),
        successor.originating_fence()
    );
    assert_eq!(finished.lifecycle.home, active.lifecycle.home);
    assert!(finished.runtime.is_none());
    assert_eq!(
        finished.retained_runtime_binding().unwrap().runtime_version,
        runtime.runtime_version
    );
    let events = f.store.sandbox_events(&admitted.id, 0, 200).await.unwrap();
    let count = |from, to| {
        events.iter().filter(|event| matches!(event.kind, SandboxEventKind::StatusChanged {from: previous, to: next} if previous == from && next == to)).count()
    };
    assert_eq!(count(SandboxStatus::Rotating, SandboxStatus::Active), 1);
    assert_eq!(count(SandboxStatus::Active, SandboxStatus::Pausing), 2); // owner admission and one recovery successor
    assert_eq!(count(SandboxStatus::Pausing, SandboxStatus::Paused), 1);
    if !rollback {
        assert_replay(&f, &ctx, &row).await;
    }
    f.finish().await;
}

async fn assert_replay(f: &FencedNativeFixture, ctx: &OperationContext, receipt_row: &Document) {
    let rows = f.database().collection::<Document>("sandboxes");
    let identity = doc! {"_id": ctx.sandbox_id.as_str()};
    let before = rows.find_one(identity.clone()).await.unwrap().unwrap();
    let events = f
        .store
        .sandbox_events(&ctx.sandbox_id, 0, 200)
        .await
        .unwrap();
    let dispatch: ImageUpdateBatchDispatch = bson::deserialize_from_document(
        receipt_row
            .get_document("op_image_update_target_dispatch")
            .unwrap()
            .clone(),
    )
    .unwrap();
    let receipt = receipt_row
        .get_document("op_image_update_result")
        .unwrap()
        .get_str("receipt_sha256")
        .unwrap();
    let custody = f.credential_custody();
    let sandbox = f.stored(&ctx.sandbox_id).await;
    for (digest, outcome) in [
        (receipt, Confirmed::Replayed(())),
        (&"f".repeat(64), Confirmed::StaleFence),
    ] {
        assert_eq!(
            f.store
                .publish_image_update_reopen(
                    ctx,
                    ImageUpdatePublication {
                        dispatch: &dispatch,
                        receipt_sha256: digest,
                        custody: &custody,
                        credential: sandbox.credential.current.as_ref().unwrap(),
                        rollback: None,
                    },
                    |_| panic!("old receipt must never re-publish the successor")
                )
                .await
                .unwrap(),
            outcome
        );
        assert_eq!(
            rows.find_one(identity.clone()).await.unwrap(),
            Some(before.clone())
        );
        assert_eq!(
            f.store
                .sandbox_events(&ctx.sandbox_id, 0, 200)
                .await
                .unwrap(),
            events
        );
    }
}
