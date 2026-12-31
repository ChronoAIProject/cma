use super::super::{
    ImageUpdateEffect, ImageUpdatePermit, ImageUpdateRollback, ImageUpdateTarget,
    IMAGE_UPDATE_READS,
};
use super::*;
use crate::sandbox::worker::fenced_timeout::OperationContext;
use cma_core_store::sandbox_transactions::recovery_pause::ANCHOR_DISPATCH;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer3_adapter::{RetainedStartupPolicyPredecessor, RuntimeHandle, RuntimeTransitionPermit};
use mongodb::bson;

async fn reserve_launch(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
    sandbox: &Sandbox,
    target: &ImageUpdateTarget,
    effect: ImageUpdateEffect,
) -> ImageUpdatePermit {
    let (generation, image) = match effect {
        ImageUpdateEffect::StartTarget => (
            target.original.provision_generation.unwrap(),
            &target.original.runtime_version,
        ),
        ImageUpdateEffect::StartAnchor => (target.generation, &target.target_image),
        _ => unreachable!(),
    };
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    let uid = home
        .receipt
        .native_authority
        .as_ref()
        .unwrap()
        .sandbox_uid
        .clone();
    let permit = ImageUpdatePermit {
        transition: RuntimeTransitionPermit {
            runtime: RuntimeHandle::new(&target.original.runtime_id),
            generation,
            controller_uid: uid.clone(),
            resource_version: "fixture-provider-version".into(),
            operation_id: ctx
                .keys()
                .supervisor_operation_key(effect.key())
                .to_string(),
            action: effect.action(),
        },
        predecessor: Some(RetainedStartupPolicyPredecessor {
            uid,
            resource_version: "fixture-provider-version".into(),
            request_sha256: "a".repeat(64),
            home_identity: home.identity().unwrap(),
            image: image.clone(),
            generation,
            journal_recovery: false,
        }),
    };
    assert_eq!(
        store
            .core()
            .image_update_permit(IMAGE_UPDATE_READS, ctx, effect, Some(&permit))
            .await
            .unwrap(),
        Confirmed::Applied(Some(permit.clone())),
    );
    permit
}

fn receiver_dispatch(
    sandbox: &Sandbox,
    target: &ImageUpdateTarget,
    generation: u64,
    boot_id: String,
) -> ImageUpdateBatchDispatch {
    ImageUpdateBatchDispatch {
        runtime_id: target.original.runtime_id.clone(),
        receiver: RuntimeIdentity {
            sandbox_id: sandbox.id.to_string(),
            generation,
            home_identity: sandbox
                .lifecycle
                .home
                .as_ref()
                .unwrap()
                .attachment()
                .unwrap()
                .identity()
                .unwrap(),
            boot_id,
        },
        payload_sha256: "e".repeat(64),
        tombstones: Vec::new(),
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn image_update_anchor_dispatch_requires_a_boot_distinct_from_both_predecessors() {
    let (client, name, store) = database().await;
    let image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let (sandbox, mut ctx) = store.seed_active_image_update_fixture(&image).await;
    let (_, target) = store
        .core()
        .read_image_update_target(IMAGE_UPDATE_READS, &ctx)
        .await
        .unwrap()
        .unwrap();
    let target_launch = reserve_launch(
        &store,
        &ctx,
        &sandbox,
        &target,
        ImageUpdateEffect::StartTarget,
    )
    .await;
    let target_boot = "b".repeat(32);
    let target_dispatch =
        receiver_dispatch(&sandbox, &target, target.generation, target_boot.clone());
    assert_eq!(
        store
            .core()
            .confirm_image_update_batch_dispatch(IMAGE_UPDATE_READS, &ctx, &target_dispatch)
            .await
            .unwrap(),
        Confirmed::Applied(()),
    );
    assert_eq!(
        store
            .sandbox_phases("rotating")
            .mark_fencing_rollback(&ctx, Some(RollbackCause::EffectRefused))
            .await
            .unwrap(),
        Confirmed::Applied(RollbackCause::EffectRefused)
    );
    ctx.lease.phase = OpExecPhase::FencingRollback;
    let proof = allocation_finality(&ctx, 0).unwrap();
    let finality = ImageUpdateTargetFinality {
        operation_id: target.operation_id.clone(),
        origin_fence: target.origin_fence,
        runtime_id: target.original.runtime_id.clone(),
        target_generation: target.generation,
        suspended_generation: target.generation,
        closed_launch: Some(target_launch.transition),
    };
    let Confirmed::Applied(anchor) = store
        .core()
        .reserve_anchored_image_rollback(IMAGE_UPDATE_READS, &ctx, &proof, finality)
        .await
        .unwrap()
    else {
        panic!("expected a durable anchor reservation");
    };
    reserve_launch(
        &store,
        &ctx,
        &sandbox,
        &target,
        ImageUpdateEffect::StartAnchor,
    )
    .await;
    let copied_boots = [target_boot, target.original.boot_id.clone().unwrap()];
    for boot in &copied_boots {
        let dispatch = receiver_dispatch(&sandbox, &target, anchor.generation, boot.clone());
        assert!(matches!(
            store
                .core()
                .confirm_image_update_batch_dispatch(IMAGE_UPDATE_READS, &ctx, &dispatch)
                .await,
            Err(SandboxStoreError::Conflict)
        ));
        assert!(store
            .core()
            .read_image_update_receiver_dispatch(IMAGE_UPDATE_READS, &ctx)
            .await
            .unwrap()
            .is_none());
    }
    let fresh = receiver_dispatch(&sandbox, &target, anchor.generation, "d".repeat(32));
    assert_eq!(
        store
            .core()
            .confirm_image_update_batch_dispatch(IMAGE_UPDATE_READS, &ctx, &fresh)
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    assert_eq!(
        store
            .core()
            .read_image_update_receiver_dispatch(IMAGE_UPDATE_READS, &ctx)
            .await
            .unwrap(),
        Some(fresh)
    );
    let id = doc! {"_id": sandbox.id.as_str()};
    let boot_field = format!("{ANCHOR_DISPATCH}.receiver.boot_id");
    for boot in copied_boots {
        store
            .sandboxes
            .update_one(id.clone(), doc! {"$set": {&boot_field: boot}})
            .await
            .unwrap();
        assert!(matches!(
            store
                .core()
                .read_image_update_receiver_dispatch(IMAGE_UPDATE_READS, &ctx)
                .await,
            Err(SandboxStoreError::Conflict)
        ));
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn executing_image_update_refuses_rollback_evidence_in_both_provider_reads() {
    let (client, name, store) = database().await;
    let image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let (sandbox, ctx) = store.seed_active_image_update_fixture(&image).await;
    let (_, target) = store
        .core()
        .read_image_update_target(IMAGE_UPDATE_READS, &ctx)
        .await
        .unwrap()
        .unwrap();
    let id = doc! {"_id": sandbox.id.as_str()};
    let rollback_field = "op_image_update_rollback";
    let reservation = |closed_launch| {
        bson::serialize_to_document(&ImageUpdateRollback {
            generation: target.generation + 1,
            deadline_at_ms: ctx.lease.deadline_at_ms,
            target_finality: ImageUpdateTargetFinality {
                operation_id: target.operation_id.clone(),
                origin_fence: target.origin_fence,
                runtime_id: target.original.runtime_id.clone(),
                target_generation: target.generation,
                suspended_generation: target.original.provision_generation.unwrap(),
                closed_launch,
            },
        })
        .unwrap()
    };
    assert!(store
        .core()
        .read_image_update_unlaunched_source(IMAGE_UPDATE_READS, &ctx)
        .await
        .unwrap()
        .is_some());
    store
        .sandboxes
        .update_one(
            id.clone(),
            doc! {"$set": {rollback_field: reservation(None)}},
        )
        .await
        .unwrap();
    assert!(store
        .core()
        .read_image_update_unlaunched_source(IMAGE_UPDATE_READS, &ctx)
        .await
        .unwrap()
        .is_none());
    store
        .sandboxes
        .update_one(id.clone(), doc! {"$unset": {rollback_field: ""}})
        .await
        .unwrap();
    let permit = reserve_launch(
        &store,
        &ctx,
        &sandbox,
        &target,
        ImageUpdateEffect::StartTarget,
    )
    .await;
    let dispatch = receiver_dispatch(&sandbox, &target, target.generation, "b".repeat(32));
    assert_eq!(
        store
            .core()
            .confirm_image_update_batch_dispatch(IMAGE_UPDATE_READS, &ctx, &dispatch)
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    assert_eq!(
        store
            .core()
            .read_image_update_receiver_dispatch(IMAGE_UPDATE_READS, &ctx)
            .await
            .unwrap(),
        Some(dispatch)
    );
    store
        .sandboxes
        .update_one(
            id,
            doc! {
                "$set": {rollback_field: reservation(Some(permit.transition))}
            },
        )
        .await
        .unwrap();
    assert!(store
        .core()
        .read_image_update_receiver_dispatch(IMAGE_UPDATE_READS, &ctx)
        .await
        .unwrap()
        .is_none());
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn stopped_target_rollback_requires_a_closed_target_launch() {
    let (client, name, store) = database().await;
    let image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let (sandbox, mut ctx) = store.seed_active_image_update_fixture(&image).await;
    let (_, target) = store
        .core()
        .read_image_update_target(IMAGE_UPDATE_READS, &ctx)
        .await
        .unwrap()
        .unwrap();
    let permit = reserve_launch(
        &store,
        &ctx,
        &sandbox,
        &target,
        ImageUpdateEffect::StartTarget,
    )
    .await;
    assert_eq!(
        store
            .sandbox_phases("rotating")
            .mark_fencing_rollback(&ctx, Some(RollbackCause::EffectRefused))
            .await
            .unwrap(),
        Confirmed::Applied(RollbackCause::EffectRefused)
    );
    ctx.lease.phase = OpExecPhase::FencingRollback;
    assert!(store
        .core()
        .read_image_update_unlaunched_source(IMAGE_UPDATE_READS, &ctx)
        .await
        .unwrap()
        .is_none());
    let proof = allocation_finality(&ctx, 0).unwrap();
    let mut finality = ImageUpdateTargetFinality {
        operation_id: target.operation_id.clone(),
        origin_fence: target.origin_fence,
        runtime_id: target.original.runtime_id.clone(),
        target_generation: target.generation,
        suspended_generation: target.generation,
        closed_launch: None,
    };
    assert!(matches!(
        store
            .core()
            .reserve_anchored_image_rollback(IMAGE_UPDATE_READS, &ctx, &proof, finality.clone())
            .await,
        Err(SandboxStoreError::Conflict)
    ));
    finality.closed_launch = Some(permit.transition);
    let Confirmed::Applied(leg) = store
        .core()
        .reserve_anchored_image_rollback(IMAGE_UPDATE_READS, &ctx, &proof, finality)
        .await
        .unwrap()
    else {
        panic!("expected a durable anchor reservation");
    };
    assert_eq!(
        store
            .core()
            .read_image_update_unlaunched_source(IMAGE_UPDATE_READS, &ctx)
            .await
            .unwrap()
            .unwrap()
            .2,
        Some(leg)
    );
    store
        .sandboxes
        .update_one(
            doc! {"_id": sandbox.id.as_str()},
            doc! {"$unset": {
                "op_image_update_rollback.target_finality.closed_launch": "",
                ImageUpdateEffect::StartTarget.field(): "",
            }},
        )
        .await
        .unwrap();
    assert!(matches!(
        store
            .core()
            .read_image_update_unlaunched_source(IMAGE_UPDATE_READS, &ctx)
            .await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    client.database(&name).drop().await.unwrap();
}
