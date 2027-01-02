use super::*;
use crate::store::sandbox_transactions::atomic_update::ImageUpdateReopenChanges;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::{
    SandboxImageRotationRequest, SandboxMaintenanceOutcome, SandboxMaintenanceStore,
    SandboxStoreError,
};
use layer2_core::sandbox::{
    RuntimeBinding, Sandbox, SandboxRuntimeUpdateError, SandboxRuntimeUpdateRequest,
    SandboxRuntimeUpdateService, SandboxRuntimeUpdateState,
};
use layer2_core::{Authorization, Caller, Capability};
use std::collections::BTreeMap;
use std::sync::Arc;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn settled_rollback_commits_once_releases_for_pause_revive_update_and_recognizes_cand13_2_row(
) {
    let (client, name, mut store) = database().await;
    store.agent_manager_instance = Some("fixture-manager".into());
    let target_b = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let target_c = format!("registry.example/runtime@sha256:{}", "c".repeat(64));

    let (sandbox, ctx) = store.seed_active_image_update_fixture(&target_b).await;
    let original = sandbox.runtime.as_ref().unwrap().clone();
    let (mut current, target) = store.read_image_update_target(&ctx).await.unwrap().unwrap();
    let home_identity = current
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap()
        .identity()
        .unwrap();

    // Persist an open started runtime_update request matching the admitted Op 8 target.
    current.lifecycle.runtime_update = Some(SandboxRuntimeUpdateState {
        checked_at: current.updated_at.clone(),
        observed_version: original.runtime_version.clone(),
        request: Some(SandboxRuntimeUpdateRequest {
            target_version: target_b.clone(),
            requested_at: current.updated_at.clone(),
            automatic: false,
            started_at: Some(current.updated_at.clone()),
            completed_at: None,
            failed_at: None,
            failure: None,
            retained_transition: None,
        }),
    });
    current.validate().unwrap();
    let id_filter = doc! { "_id": sandbox.id.as_str() };
    assert_eq!(
        store
            .sandboxes
            .update_one(
                id_filter.clone(),
                doc! { "$set": {
                    "record.lifecycle.runtime_update":
                        mongodb::bson::serialize_to_bson(&current.lifecycle.runtime_update).unwrap(),
                } },
            )
            .await
            .unwrap()
            .matched_count,
        1
    );

    let cause = RollbackCause::EffectRefused;
    assert_eq!(
        store
            .sandbox_phases("rotating")
            .mark_fencing_rollback(&ctx, Some(cause))
            .await
            .unwrap(),
        Confirmed::Applied(cause)
    );
    let mut rollback = ctx.clone();
    rollback.lease.phase = OpExecPhase::FencingRollback;

    // 1. In-progress rollback refuses competing updates and Pause.
    let in_progress = store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
    assert_eq!(in_progress.status, SandboxStatus::Rotating);
    assert!(!in_progress.runtime_update_request_is_settled());
    assert!(in_progress.open_runtime_update_request().is_some());
    assert!(in_progress
        .runtime_update_request()
        .unwrap()
        .failed_at
        .is_none());
    assert!(in_progress.pause_eligibility().is_err());

    let owner = Caller {
        subject: sandbox.owner.clone(),
        authorization: Authorization::new([Capability::UseOwnSandboxes]),
    };
    let service = SandboxRuntimeUpdateService::new(Arc::new(store.clone()), target_c.clone());
    assert!(matches!(
        service.request(&owner, &sandbox.id, &target_c).await,
        Err(SandboxRuntimeUpdateError::NotAvailable)
    ));
    assert_eq!(
        store
            .schedule_image_rotation(SandboxImageRotationRequest {
                sandbox_id: sandbox.id.clone(),
                requested_at: layer2_core::now_rfc3339(),
                expected_runtime_version: target_c.clone(),
            })
            .await
            .unwrap(),
        SandboxMaintenanceOutcome::NotEligible
    );

    // 2. Reserve rollback anchor, confirm anchor dispatch, and commit terminal rollback to Active.
    let proof = allocation_finality(&rollback, 0).unwrap();
    let finality = ImageUpdateTargetFinality {
        operation_id: target.operation_id.clone(),
        origin_fence: target.origin_fence,
        runtime_id: original.runtime_id.clone(),
        target_generation: target.generation,
        suspended_generation: original.provision_generation.unwrap(),
        closed_launch: None,
    };
    let leg = match store
        .reserve_anchored_image_rollback(&rollback, &proof, finality)
        .await
        .unwrap()
    {
        Confirmed::Applied(leg) => leg,
        other => panic!("rollback anchor reservation was not applied: {other:?}"),
    };
    let anchor_boot = if original.boot_id.as_deref() == Some(&"d".repeat(32)) {
        "e".repeat(32)
    } else {
        "d".repeat(32)
    };
    let anchor_dispatch = ImageUpdateBatchDispatch {
        runtime_id: original.runtime_id.clone(),
        receiver: RuntimeIdentity {
            sandbox_id: sandbox.id.to_string(),
            generation: leg.generation,
            home_identity,
            boot_id: anchor_boot.clone(),
        },
        payload_sha256: "e".repeat(64),
        tombstones: Vec::new(),
    };
    assert_eq!(
        store
            .confirm_image_update_batch_dispatch(&rollback, &anchor_dispatch)
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    let custody = MongoSandboxStore::retained_revive_fixture_custody(&client, &name).await;
    store.seed_image_update_custody(&sandbox, &custody).await;
    let receipt = "f".repeat(64);
    let published_at = layer2_core::now_rfc3339().max(in_progress.updated_at.clone());
    assert_eq!(
        store
            .publish_image_update_reopen(
                &rollback,
                ImageUpdatePublication {
                    dispatch: &anchor_dispatch,
                    receipt_sha256: &receipt,
                    custody: &custody,
                    credential: sandbox.credential.current.as_ref().unwrap(),
                    rollback: Some((proof, cause)),
                },
                |snapshot| {
                    assert!(snapshot.agents.is_empty());
                    let mut next = snapshot.sandbox.clone();
                    next.lifecycle.home_recovery = None;
                    next.lifecycle.paused_notice = None;
                    next.lifecycle.suspended_runtime = None;
                    next.lifecycle.rollback_image = None;
                    next.lifecycle.runtime_generation_high_water = leg.generation;
                    next.runtime = Some(RuntimeBinding {
                        runtime_id: original.runtime_id.clone(),
                        runtime_version: original.runtime_version.clone(),
                        provision_generation: Some(leg.generation),
                        boot_id: Some(anchor_boot.clone()),
                        bound_at: published_at.clone(),
                    });
                    let check = |candidate: &Sandbox| {
                        super::super::terminal::require_active_runtime(
                            candidate,
                            &original.runtime_version,
                            leg.generation,
                            &anchor_dispatch,
                        )
                    };
                    assert!(check(&next).is_ok());
                    let mut missing = next.clone();
                    missing.runtime = None;
                    assert!(check(&missing).is_err());
                    for field in 0..4 {
                        let mut changed = next.clone();
                        let binding = changed.runtime.as_mut().unwrap();
                        match field {
                            0 => binding.runtime_id = "foreign".into(),
                            1 => binding.runtime_version = "different".into(),
                            2 => binding.provision_generation = Some(target.generation),
                            _ => binding.boot_id = Some("a".repeat(32)),
                        }
                        assert!(check(&changed).is_err());
                    }
                    next.transition(SandboxStatus::Active, published_at.clone(), None)
                        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                    Ok(ImageUpdateReopenChanges {
                        next,
                        agents: Vec::new(),
                        attachments: BTreeMap::new(),
                        tombstones: Vec::new(),
                    })
                },
            )
            .await
            .unwrap(),
        Confirmed::Applied(())
    );

    // 3. Simulate lost reply + worker restart (fresh store handle) + replay: single terminal outcome.
    let mut restarted = MongoSandboxStore::open(&client, &name).await.unwrap();
    restarted.agent_manager_instance = Some("fixture-manager".into());
    restarted
        .install_sandbox_admission_routing_fixture()
        .unwrap();
    let committed_row = restarted
        .sandboxes
        .find_one(id_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let events_after_commit = restarted.sandbox_events(&sandbox.id, 0, 200).await.unwrap();
    let replay_proof = allocation_finality(&rollback, 0).unwrap();
    assert_eq!(
        restarted
            .publish_image_update_reopen(
                &rollback,
                ImageUpdatePublication {
                    dispatch: &anchor_dispatch,
                    receipt_sha256: &receipt,
                    custody: &custody,
                    credential: sandbox.credential.current.as_ref().unwrap(),
                    rollback: Some((replay_proof, cause)),
                },
                |_| panic!("replayed terminal rollback must not re-run verification"),
            )
            .await
            .unwrap(),
        Confirmed::Replayed(())
    );
    assert_eq!(
        restarted
            .sandboxes
            .find_one(id_filter.clone())
            .await
            .unwrap(),
        Some(committed_row.clone())
    );
    assert_eq!(
        restarted.sandbox_events(&sandbox.id, 0, 200).await.unwrap(),
        events_after_commit
    );

    let settled = restarted.get_sandbox(&sandbox.id).await.unwrap().unwrap();
    assert_eq!(settled.status, SandboxStatus::Active);
    assert_eq!(
        settled.runtime.as_ref().unwrap().runtime_version,
        original.runtime_version
    );
    assert!(settled.runtime_update_request_is_settled());
    assert!(settled.open_runtime_update_request().is_none());
    let req = settled.runtime_update_request().unwrap();
    assert_eq!(req.failed_at.as_deref(), Some(published_at.as_str()));
    assert!(req.completed_at.is_none());
    assert_eq!(req.failure.as_ref().unwrap().class, "terminal_validation");
    assert_eq!(
        settled
            .lifecycle
            .runtime_update
            .as_ref()
            .unwrap()
            .observed_version,
        original.runtime_version
    );

    // 4. Exercise existing Cand13.2 stuck row shape (missing failed_at, matching terminal receipt).
    assert_eq!(
        restarted
            .sandboxes
            .update_one(
                id_filter.clone(),
                doc! { "$unset": { "record.lifecycle.runtime_update.request.failed_at": "" } },
            )
            .await
            .unwrap()
            .matched_count,
        1
    );
    let legacy = restarted.get_sandbox(&sandbox.id).await.unwrap().unwrap();
    assert!(legacy.runtime_update_request().unwrap().failed_at.is_none());
    assert!(legacy.lifecycle.settled_rollback_update);
    assert!(legacy.runtime_update_request_is_settled());
    assert!(legacy.open_runtime_update_request().is_none());
    let restarted_service =
        SandboxRuntimeUpdateService::new(Arc::new(restarted.clone()), target_c.clone());
    assert!(restarted_service.can_update(&legacy));

    // Restore durable committed row before Pause -> Revive -> fresh Update sequence.
    assert_eq!(
        restarted
            .sandboxes
            .replace_one(id_filter.clone(), committed_row)
            .await
            .unwrap()
            .matched_count,
        1
    );

    // 5. Successful Pause -> Revive -> eligible fresh Update.
    let settled = restarted.get_sandbox(&sandbox.id).await.unwrap().unwrap();
    let pause_ctx = restarted
        .admit_updated_sandbox_pause_fixture(&settled)
        .await;
    assert_eq!(
        restarted
            .publish_retained_pause(&pause_ctx, &"a".repeat(64), |pausing| {
                let pause_at = layer2_core::now_rfc3339().max(pausing.updated_at.clone());
                let mut paused = pausing.clone();
                paused.lifecycle.suspended_runtime = paused.runtime.take().map(Box::new);
                paused
                    .transition(SandboxStatus::Paused, pause_at, None)
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                paused
                    .validate()
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                Ok(paused)
            })
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    let paused = restarted.get_sandbox(&sandbox.id).await.unwrap().unwrap();
    assert_eq!(paused.status, SandboxStatus::Paused);

    let revive_ctx = restarted
        .admit_updated_sandbox_revive_fixture(
            &paused,
            &pause_ctx.lease.owner_member,
            pause_ctx.owner_epoch,
        )
        .await;
    let reviving = restarted.get_sandbox(&sandbox.id).await.unwrap().unwrap();
    let revived = restarted
        .publish_original_image_without_followup_fixture(&revive_ctx, &reviving)
        .await;
    assert_eq!(revived.status, SandboxStatus::Active);
    assert!(restarted_service.can_update(&revived));
    assert!(matches!(
        restarted_service
            .request(&owner, &sandbox.id, &target_b)
            .await,
        Err(SandboxRuntimeUpdateError::TargetChanged)
    ));

    let queued = restarted_service
        .request(&owner, &sandbox.id, &target_c)
        .await
        .unwrap();
    let fresh = queued.open_runtime_update_request().unwrap();
    assert_eq!(fresh.target_version, target_c);
    assert!(fresh.started_at.is_none());
    assert!(fresh.failed_at.is_none());
    assert!(fresh.failure.is_none());

    let rotate_at = layer2_core::now_rfc3339().max(queued.updated_at.clone());
    assert_eq!(
        restarted
            .schedule_image_rotation(SandboxImageRotationRequest {
                sandbox_id: sandbox.id.clone(),
                requested_at: rotate_at,
                expected_runtime_version: target_c.clone(),
            })
            .await
            .unwrap(),
        SandboxMaintenanceOutcome::Scheduled
    );
    let rotating = restarted.get_sandbox(&sandbox.id).await.unwrap().unwrap();
    assert_eq!(rotating.status, SandboxStatus::Rotating);
    assert_eq!(
        rotating.in_flight_operation().unwrap().op_kind,
        MajorOpKind::UpdateSandboxImage
    );
    assert_eq!(
        rotating.admitted_runtime_update_target(),
        Some(target_c.as_str())
    );

    client.database(&name).drop().await.unwrap();
}
