//! Paused -> maintenance admission -> Op 7 -> automatic Op 8, end to end.
//!
//! The owner's request is admitted by the same maintenance entry the
//! reconciler uses. Op 7 is published through the production Revive receipt,
//! whose publisher admits Op 8 and wakes the dispatcher. Op 8 then runs on the
//! retained home through the production image-update effects.

use super::*;
use crate::sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::complete_retained_revive_on_boot;
use crate::store::IMAGE_UPDATE_READS;
use layer2_core::sandbox::store::{
    SandboxImageRotationRequest, SandboxMaintenanceOutcome, SandboxMaintenanceStore,
};
use layer2_core::sandbox::SandboxEventKind;

pub(in super::super) async fn run_paused_followup(target_fails: bool) {
    let (client, db, store) = database().await;
    store.install_sandbox_admission_routing_fixture().unwrap();
    let store = Arc::new(store);
    let paused = store
        .seed_retained_paused_sandbox(if target_fails {
            "sbx-b4-followup-rollback"
        } else {
            "sbx-b4-followup-target"
        })
        .await;
    let original = paused.retained_runtime_binding().unwrap().clone();
    let id = paused.id.clone();
    let shard = layer2_core::sandbox_shard_id(id.as_str());

    // The owner route records the request on the Paused row.
    let mut queued = paused.clone();
    assert!(queued
        .request_runtime_update(TARGET.into(), false, layer2_core::now_rfc3339())
        .unwrap());
    store.save_sandbox(paused.revision, queued).await.unwrap();
    let request = SandboxImageRotationRequest {
        sandbox_id: id.clone(),
        requested_at: layer2_core::now_rfc3339(),
        expected_runtime_version: TARGET.into(),
    };
    assert_eq!(
        store
            .schedule_image_rotation(request.clone())
            .await
            .unwrap(),
        SandboxMaintenanceOutcome::Scheduled
    );
    let reviving = store.get_sandbox(&id).await.unwrap().unwrap();
    let revive = store
        .read_admitted_sandbox_operation(&id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(revive.lease.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(revive.lease.owner_member, "fixture-member");
    assert_eq!(reviving.status, SandboxStatus::Reviving);
    assert_eq!(reviving.in_flight_operation(), Some(&revive.lease));
    assert_eq!(reviving.pending_followup_update(), Some(TARGET));
    assert_eq!(reviving.retained_runtime_binding(), Some(&original));
    assert_eq!(reviving.lifecycle.home, paused.lifecycle.home);

    // Op 7 publication commits Active, then admits Op 8 and wakes dispatch.
    drain(&store.sandbox_admitted).await;
    let revived_boot = "e".repeat(32);
    let rotating =
        complete_retained_revive_on_boot(store.clone(), &revive, &reviving, &revived_boot).await;
    tokio::time::timeout(Duration::from_secs(1), store.sandbox_admitted.notified())
        .await
        .expect("the admitted Op 8 must wake the dispatcher");
    let update = store
        .read_admitted_sandbox_operation(&id, shard)
        .await
        .unwrap()
        .expect("Op 7 publication must admit the retained target");
    assert_eq!(update.lease.op_kind, MajorOpKind::UpdateSandboxImage);
    assert_eq!(update.lease.phase, OpExecPhase::Executing);
    assert_eq!(update.lease.owner_member, revive.lease.owner_member);
    assert_ne!(update.lease.op_id, revive.lease.op_id);
    assert_eq!(update.lease.op_fence, revive.lease.op_fence + 1);
    let (persisted, target) = store
        .core()
        .read_image_update_target(IMAGE_UPDATE_READS, &update)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(persisted, rotating);
    assert_eq!(rotating.status, SandboxStatus::Rotating);
    assert_eq!(rotating.in_flight_operation(), Some(&update.lease));
    assert_eq!(rotating.pending_followup_update(), None);
    assert_eq!(rotating.admitted_runtime_update_target(), Some(TARGET));
    assert_eq!(rotating.lifecycle.home, paused.lifecycle.home);
    assert_eq!(rotating.profile, paused.profile);
    assert_eq!(
        rotating.lifecycle.rollback_image.as_deref(),
        Some(original.runtime_version.as_str())
    );
    assert_eq!(target.target_image, TARGET);
    assert_eq!(rotating.runtime.as_ref(), Some(&target.original));
    assert_eq!(target.original.runtime_id, original.runtime_id);
    assert_eq!(target.original.runtime_version, original.runtime_version);
    assert_eq!(
        target.original.boot_id.as_deref(),
        Some(revived_boot.as_str())
    );
    assert_eq!(
        target.original.provision_generation,
        Some(revive.runtime_generation)
    );
    assert_eq!(target.generation, revive.runtime_generation + 1);
    // A reconciler pass after the publisher continued it changes nothing.
    assert_eq!(
        store.schedule_image_rotation(request).await.unwrap(),
        SandboxMaintenanceOutcome::AlreadyScheduled
    );
    assert_eq!(
        store.get_sandbox(&id).await.unwrap().as_ref(),
        Some(&rotating)
    );

    // Op 8 runs on the retained home and reopens the original conversation.
    let agent = store
        .seed_parked_image_update_agent(&rotating, &update)
        .await;
    let custody = Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &db).await);
    store.seed_image_update_custody(&rotating, &custody).await;
    let adapter = Arc::new(UpdateRuntime::new(&rotating, &agent, false));
    adapter.accept_next_batch_reply();
    let topology = adapter.topology();
    let worker = retained_worker(store.clone(), adapter.clone()).await;
    let credentials = Harness::new(Vec::new(), 0, Duration::from_secs(60))
        .await
        .credentials;
    let effects = UpdateEffects(NativeImageUpdate::new(
        store.clone(),
        adapter.clone(),
        Arc::new(NoopFundingAdapter),
        credentials,
        custody,
        "test".into(),
    ));
    let events = store.sandbox_events(&id, 0, 200).await.unwrap();
    let (writer, expected_image, expected_boot) = if target_fails {
        // The target boot is refused: fence it, then restart the image Op 7
        // revived, recorded in `rollback_image`, on the same home.
        adapter.refuse_status.store(true, Ordering::SeqCst);
        assert_eq!(
            execute_fixture_update(&worker, &store, &update, &effects)
                .await
                .unwrap(),
            Outcome::AwaitingQuiescence
        );
        let fencing = store
            .read_admitted_sandbox_operation(&id, shard)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(fencing.lease.phase, OpExecPhase::FencingRollback);
        assert_eq!(fencing.keys(), update.keys());
        adapter.refuse_status.store(false, Ordering::SeqCst);
        adapter.allow_fence.store(true, Ordering::SeqCst);
        assert_eq!(
            execute_fixture_update(&worker, &store, &fencing, &effects)
                .await
                .unwrap(),
            Outcome::RolledBack
        );
        (fencing, original.runtime_version.clone(), "d".repeat(32))
    } else {
        assert_eq!(
            execute_fixture_update(&worker, &store, &update, &effects)
                .await
                .unwrap(),
            Outcome::Published
        );
        (update.clone(), TARGET.to_owned(), "b".repeat(32))
    };
    let active = store.get_sandbox(&id).await.unwrap().unwrap();
    let current = active.runtime.as_ref().unwrap();
    assert_eq!(active.status, SandboxStatus::Active);
    assert!(active.in_flight_operation().is_none());
    assert_eq!(active.pending_followup_update(), None);
    assert_eq!(active.lifecycle.home, paused.lifecycle.home);
    assert_eq!(active.profile, paused.profile);
    assert_eq!(current.runtime_id, original.runtime_id);
    assert_eq!(current.runtime_version, expected_image);
    assert_eq!(current.boot_id.as_deref(), Some(expected_boot.as_str()));
    if target_fails {
        // The rollback anchor is a fresh launch after the fenced target.
        assert!(current.provision_generation > Some(target.generation));
    } else {
        assert_eq!(current.provision_generation, Some(target.generation));
    }
    let reopened = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(reopened.status, AgentStatus::Ready);
    assert_eq!(
        reopened.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    assert_eq!(
        reopened.conversation.runtime_generation,
        current.provision_generation
    );
    let settled = store
        .read_settled_image_update(&active)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(settled.operation_id, update.lease.op_id);
    assert_eq!(settled.target_image, TARGET);
    assert_eq!(settled.original_image, original.runtime_version);
    assert_eq!(settled.actual_image, expected_image);
    assert_eq!(settled.write_fence, writer.lease.op_fence);
    assert_eq!(settled.rollback, target_fails);
    let after = store.sandbox_events(&id, 0, 200).await.unwrap();
    assert_eq!(&after[..events.len()], events.as_slice());
    if target_fails {
        assert_eq!(after.len(), events.len() + 1);
        assert!(matches!(
            &after[events.len()].kind,
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Rotating,
                to: SandboxStatus::Active
            }
        ));
    } else {
        assert_eq!(after.len(), events.len() + 2);
        assert!(matches!(
            &after[events.len()].kind,
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Rotating,
                to: SandboxStatus::Active
            }
        ));
        assert!(matches!(
            &after[events.len() + 1].kind,
            SandboxEventKind::Rotated { runtime_version } if runtime_version == TARGET
        ));
    }
    assert_eq!(
        adapter.mutations(),
        if target_fails {
            (2, 2, 1, 1)
        } else {
            (1, 1, 1, 1)
        }
    );
    assert_eq!(adapter.topology(), topology);
    client.database(&db).drop().await.unwrap();
}

/// Consume a wake permit left by earlier admissions in this fixture.
async fn drain(wake: &tokio::sync::Notify) {
    let _ = tokio::time::timeout(Duration::from_millis(10), wake.notified()).await;
}
