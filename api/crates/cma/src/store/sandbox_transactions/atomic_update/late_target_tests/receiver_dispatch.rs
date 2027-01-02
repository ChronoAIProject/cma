use super::super::dispatch::ANCHOR_DISPATCH;
use super::super::{ImageUpdateEffect, ImageUpdatePermit, ImageUpdateRollback, ImageUpdateTarget};
use super::*;
use crate::sandbox::worker::fenced_timeout::OperationContext;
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
            .image_update_permit(ctx, effect, Some(&permit))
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
async fn image_update_reopen_refuses_a_foreign_paused_agent_before_verification() {
    let (client, name, store) = database().await;
    let image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let (original, ctx) = store.seed_active_image_update_fixture(&image).await;
    let (sandbox, target) = store.read_image_update_target(&ctx).await.unwrap().unwrap();
    let agent = store.seed_parked_image_update_agent(&sandbox, &ctx).await;
    reserve_launch(
        &store,
        &ctx,
        &sandbox,
        &target,
        ImageUpdateEffect::StartTarget,
    )
    .await;
    let dispatch = receiver_dispatch(&sandbox, &target, target.generation, "d".repeat(32));
    assert_eq!(
        store
            .confirm_image_update_batch_dispatch(&ctx, &dispatch)
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    let custody = MongoSandboxStore::retained_revive_fixture_custody(&client, &name).await;
    let parent = doc! {"_id": sandbox.id.as_str()};
    let before = store
        .sandboxes
        .find_one(parent.clone())
        .await
        .unwrap()
        .unwrap();
    let receipt = "f".repeat(64);
    let publication = || ImageUpdatePublication {
        dispatch: &dispatch,
        receipt_sha256: &receipt,
        custody: &custody,
        credential: original.credential.current.as_ref().unwrap(),
        rollback: None,
    };
    let refusal = SandboxStoreError::InvalidTransaction("fixture verification reached");
    assert_eq!(
        store
            .publish_image_update_reopen(&ctx, publication(), |snapshot| {
                assert_eq!(snapshot.agents.len(), 1);
                assert_eq!(snapshot.agents[0].id, agent.id);
                Err(refusal.clone())
            })
            .await
            .unwrap_err(),
        refusal
    );

    let child = doc! {"_id": agent.id.as_str()};
    let original_child = store.agents.find_one(child.clone()).await.unwrap().unwrap();
    let foreign = layer2_core::SubjectId::new("fixture-foreign-owner");
    assert_eq!(
        store
            .agents
            .update_one(
                child.clone(),
                doc! {"$set": {
                    "owner": foreign.as_str(),
                    "record.owner": foreign.as_str(),
                }}
            )
            .await
            .unwrap()
            .matched_count,
        1
    );
    let foreign_row = store.agents.find_one(child).await.unwrap().unwrap();
    let decoded = crate::store::agents::read_agent(&foreign_row).unwrap();
    assert_eq!(decoded.owner, foreign);
    assert_eq!(decoded.sandbox_id, sandbox.id);
    assert_eq!(decoded.status, layer2_core::sandbox::AgentStatus::Paused);
    assert_eq!(
        store
            .publish_image_update_reopen(&ctx, publication(), |_| {
                panic!("a foreign Paused Agent must refuse before receipt verification")
            })
            .await
            .unwrap_err(),
        SandboxStoreError::Conflict
    );

    let mut unreadable = original_child;
    unreadable.insert("_id", "agt-z-unreadable");
    unreadable.insert("worktree_id", "wt-z-unreadable");
    unreadable.remove("record");
    store.agents.insert_one(unreadable).await.unwrap();
    assert_eq!(
        store
            .publish_image_update_reopen(&ctx, publication(), |_| {
                panic!("a corrupt retained row must refuse before receipt verification")
            })
            .await
            .unwrap_err(),
        SandboxStoreError::Corrupt("Agent record missing".into())
    );
    assert_eq!(
        store.sandboxes.find_one(parent).await.unwrap(),
        Some(before)
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn image_update_anchor_dispatch_requires_a_boot_distinct_from_both_predecessors() {
    let (client, name, store) = database().await;
    let image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let (sandbox, mut ctx) = store.seed_active_image_update_fixture(&image).await;
    let (_, target) = store.read_image_update_target(&ctx).await.unwrap().unwrap();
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
            .confirm_image_update_batch_dispatch(&ctx, &target_dispatch)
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
        .reserve_anchored_image_rollback(&ctx, &proof, finality)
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
                .confirm_image_update_batch_dispatch(&ctx, &dispatch)
                .await,
            Err(SandboxStoreError::Conflict)
        ));
        assert!(store
            .read_image_update_receiver_dispatch(&ctx)
            .await
            .unwrap()
            .is_none());
    }
    let fresh = receiver_dispatch(&sandbox, &target, anchor.generation, "d".repeat(32));
    assert_eq!(
        store
            .confirm_image_update_batch_dispatch(&ctx, &fresh)
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    assert_eq!(
        store
            .confirm_image_update_batch_dispatch(&ctx, &fresh)
            .await
            .unwrap(),
        Confirmed::Replayed(())
    );
    assert_eq!(
        store
            .read_image_update_receiver_dispatch(&ctx)
            .await
            .unwrap()
            .as_ref(),
        Some(&fresh)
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
            store.read_image_update_receiver_dispatch(&ctx).await,
            Err(SandboxStoreError::Conflict)
        ));
    }
    store
        .sandboxes
        .update_one(id, doc! {"$set": {&boot_field: &fresh.receiver.boot_id}})
        .await
        .unwrap();
    store.expire_image_update_anchor_fixture(&ctx).await;
    assert_eq!(
        store
            .confirm_image_update_batch_dispatch(&ctx, &fresh)
            .await
            .unwrap(),
        Confirmed::Superseded
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn executing_image_update_refuses_rollback_evidence_in_both_provider_reads() {
    let (client, name, store) = database().await;
    let image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let (sandbox, ctx) = store.seed_active_image_update_fixture(&image).await;
    let (_, target) = store.read_image_update_target(&ctx).await.unwrap().unwrap();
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
        .read_image_update_unlaunched_source(&ctx)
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
        .read_image_update_unlaunched_source(&ctx)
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
            .confirm_image_update_batch_dispatch(&ctx, &dispatch)
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    assert_eq!(
        store
            .read_image_update_receiver_dispatch(&ctx)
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
        .read_image_update_receiver_dispatch(&ctx)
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
    let (_, target) = store.read_image_update_target(&ctx).await.unwrap().unwrap();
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
        .read_image_update_unlaunched_source(&ctx)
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
            .reserve_anchored_image_rollback(&ctx, &proof, finality.clone())
            .await,
        Err(SandboxStoreError::Conflict)
    ));
    finality.closed_launch = Some(permit.transition);
    let Confirmed::Applied(leg) = store
        .reserve_anchored_image_rollback(&ctx, &proof, finality)
        .await
        .unwrap()
    else {
        panic!("expected a durable anchor reservation");
    };
    assert_eq!(
        store
            .read_image_update_unlaunched_source(&ctx)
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
        store.read_image_update_unlaunched_source(&ctx).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn image_update_requires_the_admitted_home_and_generation_even_on_empty_reads() {
    let (client, name, store) = database().await;
    let image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let (_, ctx) = store.seed_active_image_update_fixture(&image).await;
    let (sandbox, target) = store.read_image_update_target(&ctx).await.unwrap().unwrap();
    let effect = ImageUpdateEffect::StartTarget;
    let read = |current: &Sandbox, admitted: &ImageUpdateTarget| {
        super::super::permits::validate_permit(&ctx, current, admitted, None, effect, None)
    };
    assert!(read(&sandbox, &target).is_ok());
    let mut missing = target.clone();
    missing.original.provision_generation = None;
    assert!(matches!(
        read(&sandbox, &missing),
        Err(super::super::ApplyError::Domain(
            SandboxStoreError::Conflict
        ))
    ));
    let mut detached = sandbox.clone();
    detached.lifecycle.home = None;
    assert!(matches!(
        read(&detached, &target),
        Err(super::super::ApplyError::Domain(
            SandboxStoreError::Conflict
        ))
    ));
    let launch = reserve_launch(&store, &ctx, &sandbox, &target, effect).await;
    let mut wrong_home = launch.clone();
    wrong_home.predecessor.as_mut().unwrap().home_identity = "other-home".into();
    let mut wrong_generation = launch.clone();
    wrong_generation.transition.generation = target.generation;
    let mut wrong_controller = launch.clone();
    wrong_controller.transition.controller_uid = "other-controller".into();
    for invalid in [wrong_home, wrong_generation, wrong_controller] {
        assert!(matches!(
            super::super::permits::validate_permit(
                &ctx,
                &sandbox,
                &target,
                None,
                effect,
                Some(&invalid),
            ),
            Err(super::super::ApplyError::Domain(
                SandboxStoreError::Conflict
            ))
        ));
    }
    assert_eq!(
        store.image_update_permit(&ctx, effect, None).await.unwrap(),
        Confirmed::Replayed(Some(launch)),
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn image_update_takeover_replays_the_anchor_without_replacing_the_original_pin() {
    let (client, name, store) = database().await;
    let image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let (sandbox, first) = store.seed_active_image_update_fixture(&image).await;
    let (_, target) = store
        .read_image_update_target(&first)
        .await
        .unwrap()
        .unwrap();
    let launch = reserve_launch(
        &store,
        &first,
        &sandbox,
        &target,
        ImageUpdateEffect::StartTarget,
    )
    .await;
    let second = store.take_over_image_update_fixture(&first).await;
    let key = |ctx: &OperationContext| {
        ctx.keys()
            .supervisor_operation_key(ImageUpdateEffect::StartTarget.key())
            .to_string()
    };
    assert_eq!(key(&first), key(&second));
    assert_eq!(
        store
            .image_update_permit(&first, ImageUpdateEffect::StartTarget, None)
            .await
            .unwrap(),
        Confirmed::StaleFence,
    );
    assert_eq!(
        store
            .image_update_permit(&second, ImageUpdateEffect::StartTarget, None)
            .await
            .unwrap(),
        Confirmed::Replayed(Some(launch.clone())),
    );

    let mut rollback = second.clone();
    assert_eq!(
        store
            .sandbox_phases("rotating")
            .mark_fencing_rollback(&rollback, Some(RollbackCause::EffectRefused))
            .await
            .unwrap(),
        Confirmed::Applied(RollbackCause::EffectRefused),
    );
    rollback.lease.phase = OpExecPhase::FencingRollback;
    let effect = ImageUpdateEffect::SuspendTarget;
    let stopped = ImageUpdatePermit {
        transition: RuntimeTransitionPermit {
            generation: target.generation,
            action: effect.action(),
            operation_id: rollback
                .keys()
                .supervisor_operation_key(effect.key())
                .to_string(),
            ..launch.transition.clone()
        },
        predecessor: None,
    };
    assert_eq!(
        store
            .image_update_permit(&rollback, effect, Some(&stopped))
            .await
            .unwrap(),
        Confirmed::Applied(Some(stopped.clone())),
    );
    let finality = ImageUpdateTargetFinality {
        operation_id: target.operation_id.clone(),
        origin_fence: target.origin_fence,
        runtime_id: target.original.runtime_id.clone(),
        target_generation: target.generation,
        suspended_generation: target.generation,
        closed_launch: Some(launch.transition.clone()),
    };
    let proof = allocation_finality(&rollback, 0).unwrap();
    let Confirmed::Applied(held) = store
        .reserve_anchored_image_rollback(&rollback, &proof, finality.clone())
        .await
        .unwrap()
    else {
        panic!("expected a new rollback reservation");
    };
    let resumed = store
        .reassign_image_update_fixture(
            &rollback,
            &first.lease.owner_member,
            rollback.owner_epoch + 1,
        )
        .await;
    let next_proof = allocation_finality(&resumed, 0).unwrap();
    assert_eq!(
        store
            .reserve_anchored_image_rollback(&resumed, &next_proof, finality)
            .await
            .unwrap(),
        Confirmed::Replayed(held.clone()),
    );
    let mut refreshed = stopped.clone();
    refreshed.transition.resource_version = "next-version".into();
    assert_eq!(
        store
            .refresh_image_update_suspend_permit(&rollback, effect, &stopped, &refreshed)
            .await
            .unwrap(),
        Confirmed::StaleFence,
    );
    assert_eq!(
        store
            .refresh_image_update_suspend_permit(&resumed, effect, &stopped, &refreshed)
            .await
            .unwrap(),
        Confirmed::Superseded,
    );
    assert_eq!(
        store
            .image_update_permit(&resumed, effect, None)
            .await
            .unwrap(),
        Confirmed::Replayed(Some(stopped)),
    );
    assert_eq!(
        store.read_anchored_image_rollback(&resumed).await.unwrap(),
        Some(held),
    );
    let (after, retained) = store
        .read_image_update_target(&resumed)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.lifecycle.home, sandbox.lifecycle.home);
    assert_eq!(retained, target);
    assert_eq!(resumed.lease.deadline_at_ms, first.lease.deadline_at_ms);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn image_update_dispatch_reuses_only_its_original_directory_obligations() {
    use super::super::dispatch::{directories_match, TARGET_DISPATCH};
    use layer3_adapter::wire::v4::RetainedDirectoryTombstone;

    let (client, name, store) = database().await;
    let image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let (_, ctx) = store.seed_active_image_update_fixture(&image).await;
    let (sandbox, target) = store.read_image_update_target(&ctx).await.unwrap().unwrap();
    reserve_launch(
        &store,
        &ctx,
        &sandbox,
        &target,
        ImageUpdateEffect::StartTarget,
    )
    .await;
    let mut dispatch = receiver_dispatch(&sandbox, &target, target.generation, "d".repeat(32));
    let first = RetainedDirectoryTombstone {
        home_identity: dispatch.receiver.home_identity.clone(),
        incarnation_id: "old".into(),
        path: "/home/cma/retained".into(),
    };
    let second = RetainedDirectoryTombstone {
        incarnation_id: "new".into(),
        ..first.clone()
    };
    let parent = doc! {"_id": sandbox.id.as_str()};
    let pending = vec![first.clone(), second.clone()];
    store
        .sandboxes
        .update_one(
            parent.clone(),
            doc! {"$set": {"pending_dir_tombstones": bson::serialize_to_bson(&pending).unwrap()}},
        )
        .await
        .unwrap();
    let read = store
        .read_image_update_participants(&ctx)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read.tombstones, pending);
    dispatch.tombstones = read.tombstones;
    assert_eq!(
        store
            .confirm_image_update_batch_dispatch(&ctx, &dispatch)
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    store
        .sandboxes
        .update_one(
            parent.clone(),
            doc! {"$set": {"pending_dir_tombstones": "bad"}},
        )
        .await
        .unwrap();
    let replay = store
        .read_image_update_participants(&ctx)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(replay.tombstones, pending);
    assert!(directories_match(&replay.tombstones, &dispatch.tombstones));
    assert!(!directories_match(
        &[second.clone(), first.clone()],
        &dispatch.tombstones
    ));
    for changed in [
        RetainedDirectoryTombstone {
            home_identity: "other".into(),
            ..first.clone()
        },
        RetainedDirectoryTombstone {
            incarnation_id: "different".into(),
            ..first.clone()
        },
        RetainedDirectoryTombstone {
            path: "/home/cma/elsewhere".into(),
            ..first
        },
    ] {
        assert!(!directories_match(
            &[changed, second.clone()],
            &dispatch.tombstones
        ));
    }
    store
        .sandboxes
        .update_one(parent, doc! {"$set": {TARGET_DISPATCH: "bad"}})
        .await
        .unwrap();
    assert!(matches!(
        store.read_image_update_participants(&ctx).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    client.database(&name).drop().await.unwrap();
}
