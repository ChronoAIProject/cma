//! Paused -> maintenance admission -> Op 7 -> automatic Op 8, end to end.
//!
//! The owner's request is admitted by the same maintenance entry the
//! reconciler uses. Op 7 is published through the production Revive receipt,
//! whose publisher admits Op 8 and wakes the dispatcher. Op 8 then runs on the
//! retained home through the production image-update effects.

use super::*;
use crate::sandbox::funding::{financial_authority::ImageUpdateStanding, SandboxFundingAdapter};
use crate::sandbox::worker_tests::funding_tests::Standing;
use crate::sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::complete_retained_revive_on_boot;
use layer2_core::sandbox::financial_admission::hold::{HoldIntent, HoldStanding};
use layer2_core::sandbox::store::{
    SandboxImageRotationRequest, SandboxMaintenanceOutcome, SandboxMaintenanceStore,
};
use layer2_core::sandbox::SandboxEventKind;
use mongodb::bson::{doc, Document};

#[path = "runtime_update_followup_tests/cases.rs"]
mod cases;
#[path = "runtime_update_followup_tests/spending.rs"]
mod spending;
use spending::assert_blocks_paid_rollback;

pub(in super::super) async fn run_paused_followup(target_fails: bool) {
    run_paused_followup_with_hold(
        target_fails.then_some(BootFault::StartupRejected),
        StandingDuringUpdate::Absent,
    )
    .await;
}

#[derive(Clone, Copy)]
enum BootFault {
    StartupRejected,
    AssignmentRejected,
    PodAuthorityLostOff,
    PodAuthorityLost,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StandingDuringUpdate {
    Absent,
    Stable,
    RenewBeforeImageAdmission,
    RestrictDuringRollback,
    RestrictBeforeImageAdmission,
}

fn eligible_observation(sandbox: &Sandbox, standing_revision: u64) -> HoldIntent {
    HoldIntent::for_observation(
        sandbox,
        &HoldStanding {
            owner: &sandbox.owner,
            account_ref: "fixture-rollback-finance",
            standing_revision,
            policy_version: "fixture-v1",
            valid_until_ms: 4_102_444_800_000,
            restriction: None,
        },
    )
    .unwrap()
}

async fn run_paused_followup_with_hold(fault: Option<BootFault>, standing: StandingDuringUpdate) {
    let target_fails = matches!(
        fault,
        Some(
            BootFault::StartupRejected
                | BootFault::AssignmentRejected
                | BootFault::PodAuthorityLostOff
        )
    );
    let (client, db, store) = database().await;
    store.install_sandbox_admission_routing_fixture().unwrap();
    let store = Arc::new(store);
    let mut paused = store
        .seed_retained_paused_sandbox(if target_fails {
            "sbx-b4-followup-rollback"
        } else {
            "sbx-b4-followup-target"
        })
        .await;
    // This fixture represents an established retained runtime. The direct
    // receipt driver starts after scheduling and needs its persisted owner epoch.
    crate::dependency_test_support::owner_epoch_contract::seed_owner_epoch(
        &client, &db, &paused, 1,
    )
    .await;
    if standing != StandingDuringUpdate::Absent {
        paused = store
            .apply_financial_hold(eligible_observation(&paused, 4), 1_000)
            .await
            .unwrap()
            .unwrap();
    }
    let before_hold = paused.lifecycle.financial_hold.clone();
    let mut expected_hold = before_hold.clone();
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
    assert_eq!(revive.owner_epoch, 1);
    assert_eq!(reviving.status, SandboxStatus::Reviving);
    assert_eq!(reviving.in_flight_operation(), Some(&revive.lease));
    assert_eq!(reviving.pending_followup_update(), Some(TARGET));
    assert_eq!(reviving.retained_runtime_binding(), Some(&original));
    assert_eq!(reviving.lifecycle.home, paused.lifecycle.home);

    // Op 7 publication commits Active, then admits Op 8 and wakes dispatch.
    drain(&store.sandbox_admitted).await;
    if standing == StandingDuringUpdate::RestrictBeforeImageAdmission {
        let active = store
            .publish_original_image_without_followup_fixture(&revive, &reviving)
            .await;
        spending::assert_restriction_blocks_followup(&store, &active, request).await;
        client.database(&db).drop().await.unwrap();
        return;
    }
    let renewed_before_admission = standing == StandingDuringUpdate::RenewBeforeImageAdmission;
    let revived_boot = if renewed_before_admission { "c" } else { "e" }.repeat(32);
    let rotating = if renewed_before_admission {
        // A restarted worker can observe fresh standing after Revive commits
        // and before the follow-up reserves the next runtime generation.
        let active = store
            .publish_original_image_without_followup_fixture(&revive, &reviving)
            .await;
        assert_eq!(active.status, SandboxStatus::Active);
        assert_eq!(active.pending_followup_update(), Some(TARGET));
        let newer = eligible_observation(&active, 5);
        let persisted = store
            .apply_financial_hold(newer.clone(), 1_001)
            .await
            .unwrap()
            .unwrap();
        let hold = persisted.lifecycle.financial_hold.as_ref().unwrap();
        assert_eq!(hold.intent(), &newer);
        expected_hold = persisted.lifecycle.financial_hold;
        assert_eq!(
            store
                .schedule_image_rotation(request.clone())
                .await
                .unwrap(),
            SandboxMaintenanceOutcome::Scheduled,
        );
        store.get_sandbox(&id).await.unwrap().unwrap()
    } else {
        complete_retained_revive_on_boot(store.clone(), &revive, &reviving, &revived_boot).await
    };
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
        .read_image_update_target(&update)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(persisted, rotating);
    assert_eq!(rotating.lifecycle.financial_hold, expected_hold);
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
    let rollback_standing = if standing == StandingDuringUpdate::RestrictDuringRollback {
        let authority = ImageUpdateStanding::new(&store, &rotating).await;
        authority.allow(4);
        Some(authority)
    } else {
        None
    };
    let funding: Arc<dyn SandboxFundingAdapter> = if let Some(authority) = &rollback_standing {
        authority.funding.clone()
    } else if matches!(fault, Some(BootFault::PodAuthorityLost)) {
        Arc::new(Standing::default())
    } else {
        Arc::new(NoopFundingAdapter)
    };
    let effects = UpdateEffects(NativeImageUpdate::new(
        store.clone(),
        adapter.clone(),
        funding,
        credentials,
        custody,
        "test".into(),
    ));
    let events = store.sandbox_events(&id, 0, 200).await.unwrap();
    if matches!(fault, Some(BootFault::PodAuthorityLost)) {
        adapter.lose_pod_authority.store(true, Ordering::SeqCst);
        assert_eq!(
            execute_fixture_update(&worker, &store, &update, &effects)
                .await
                .unwrap(),
            Outcome::Superseded,
        );
        let retained = store.get_sandbox(&id).await.unwrap().unwrap();
        assert_eq!(retained.status, SandboxStatus::Rotating);
        assert_eq!(retained.lifecycle.financial_hold, before_hold);
        assert_eq!(
            retained.in_flight_operation().unwrap().op_id,
            update.lease.op_id
        );
        assert_eq!(adapter.mutations().1, 0);
    }
    let (writer, expected_image, expected_boot) = if target_fails {
        // The target boot is refused: fence it, then restart the image Op 7
        // revived, recorded in `rollback_image`, on the same home.
        match fault.unwrap() {
            BootFault::StartupRejected => adapter.refuse_status.store(true, Ordering::SeqCst),
            BootFault::AssignmentRejected => adapter.refuse_upgrade.store(true, Ordering::SeqCst),
            BootFault::PodAuthorityLostOff => {
                adapter.lose_pod_authority.store(true, Ordering::SeqCst)
            }
            BootFault::PodAuthorityLost => unreachable!(),
        }
        assert_eq!(
            execute_fixture_update(&worker, &store, &update, &effects)
                .await
                .unwrap(),
            Outcome::AwaitingQuiescence
        );
        if matches!(fault, Some(BootFault::PodAuthorityLostOff)) {
            assert_eq!(adapter.mutations().1, 0);
        }
        let fencing = store
            .read_admitted_sandbox_operation(&id, shard)
            .await
            .unwrap()
            .unwrap();
        let fenced = store.get_sandbox(&id).await.unwrap().unwrap();
        assert_eq!(fenced.lifecycle.financial_hold, expected_hold);
        assert_eq!(fencing.lease.phase, OpExecPhase::FencingRollback);
        assert_eq!(fencing.keys(), update.keys());
        adapter.refuse_status.store(false, Ordering::SeqCst);
        adapter.allow_fence.store(true, Ordering::SeqCst);
        if let Some(authority) = &rollback_standing {
            authority.restrict(5);
            assert_blocks_paid_rollback(&worker, &store, &fencing, &effects, &adapter, authority)
                .await;
            authority.allow(6);
        }
        assert_eq!(
            execute_fixture_update(&worker, &store, &fencing, &effects)
                .await
                .unwrap(),
            Outcome::RolledBack
        );
        let boot = if matches!(fault, Some(BootFault::PodAuthorityLostOff)) {
            "b"
        } else {
            "d"
        };
        (fencing, original.runtime_version.clone(), boot.repeat(32))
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
    assert_eq!(active.lifecycle.financial_hold, expected_hold);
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
        match fault {
            Some(BootFault::StartupRejected | BootFault::AssignmentRejected) => (2, 2, 1, 1),
            _ => (1, 1, 1, 1),
        }
    );
    assert_eq!(adapter.topology(), topology);

    {
        let database = client.database(&db);
        let usage = database.collection::<Document>("sandbox_usage");
        let usage_events = database.collection::<Document>("sandbox_usage_events");
        let state_filter = doc! {"_id": id.as_str()};
        let event_filter = doc! {"sandbox_id": id.as_str()};
        let before_usage = usage.find_one(state_filter.clone()).await.unwrap().unwrap();
        let usage_event_count = usage_events
            .count_documents(event_filter.clone())
            .await
            .unwrap();
        let provider_mutations = adapter.mutations();

        // A worker can retry the last admitted operation after the terminal
        // receipt committed but its acknowledgement was lost.
        assert_eq!(
            Box::pin(worker.execute_admitted(&store, &writer, &effects))
                .await
                .unwrap(),
            Outcome::Superseded
        );
        assert_eq!(adapter.mutations(), provider_mutations);
        assert_eq!(
            store.get_sandbox(&id).await.unwrap().as_ref(),
            Some(&active)
        );
        assert_eq!(store.sandbox_events(&id, 0, 200).await.unwrap(), after);
        assert_eq!(
            store
                .read_settled_image_update(&active)
                .await
                .unwrap()
                .unwrap()
                .receipt_sha256,
            settled.receipt_sha256
        );
        assert_eq!(
            usage.find_one(state_filter).await.unwrap(),
            Some(before_usage)
        );
        assert_eq!(
            usage_events.count_documents(event_filter).await.unwrap(),
            usage_event_count
        );
    }
    client.database(&db).drop().await.unwrap();
}

/// Consume a wake permit left by earlier admissions in this fixture.
async fn drain(wake: &tokio::sync::Notify) {
    let _ = tokio::time::timeout(Duration::from_millis(10), wake.notified()).await;
}
