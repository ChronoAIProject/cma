use crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home;
use std::sync::Arc;

use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    SandboxLaunchCommand, SandboxLaunchCommandDisposition, SandboxLaunchCommandResult,
    SandboxLaunchCommandStore,
};
use layer2_core::sandbox::{ProvisioningExecution, RuntimeBinding, SandboxCheckpointRef};
use layer3_adapter::{CheckpointReceipt, WriterState};

use super::*;

const BOUND_AT: &str = "2026-09-05T00:00:30Z";

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn repair_is_atomic_concurrent_and_visible_to_normal_work_discovery() {
    let (client, name) = database("launch_repair").await;
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    store.install_sandbox_admission_routing_fixture().unwrap();
    let failed = admit_failed(&store, "atomic", "launch-atomic", true).await;

    let results = futures_util::future::join_all((0..16).map(|_| {
        let store = store.clone();
        let failed = failed.clone();
        async move {
            store
                .schedule_sandbox_launch_command(SandboxLaunchCommand::repair_service_grant(
                    failed.id,
                    failed.owner,
                    "launch-atomic".into(),
                    MINUTE.into(),
                ))
                .await
        }
    }))
    .await;
    let mut scheduled = 0;
    let mut replayed = 0;
    let replacement = MongoSandboxStore::open(&client, &name).await.unwrap();
    let stored = replacement.get_sandbox(&failed.id).await.unwrap().unwrap();
    for result in results {
        let SandboxLaunchCommandResult::Accepted(outcome) = result.unwrap() else {
            panic!("eligible repair was refused");
        };
        assert_eq!(outcome.sandbox, stored);
        match outcome.disposition {
            SandboxLaunchCommandDisposition::Scheduled => scheduled += 1,
            SandboxLaunchCommandDisposition::AlreadyScheduled => replayed += 1,
            SandboxLaunchCommandDisposition::AlreadySatisfied => {
                panic!("no worker activated this sandbox")
            }
        }
    }
    assert_eq!((scheduled, replayed), (1, 15));

    assert_eq!(stored.revision, failed.revision + 1);
    assert_eq!(stored.status, SandboxStatus::Provisioning);
    assert_eq!(stored.failure, None);
    assert_eq!(stored.origin, failed.origin);
    assert_eq!(stored.credential, failed.credential);
    assert_eq!(stored.runtime, failed.runtime);
    assert_eq!(stored.lifecycle.home, failed.lifecycle.home);
    assert_eq!(stored.work.execution, failed.work.execution);
    let lease = stored
        .operation_lease()
        .expect("repair must publish a lease");
    assert_eq!(lease.op_kind, MajorOpKind::ProvisionSandbox);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    let predecessor = failed.operation_lease().map_or(0, |lease| lease.op_fence);
    assert_eq!(lease.op_fence, predecessor + 1);
    let admitted_at =
        lease.lease_until_ms - i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis()).unwrap();
    assert_eq!(
        lease.deadline_at_ms - admitted_at,
        i64::try_from(MajorOpKind::ProvisionSandbox.hard_deadline().as_millis()).unwrap()
    );
    let events = store.sandbox_events(&failed.id, 0, 20).await.unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!((events[0].seq, events[1].seq), (1, 2));
    assert_eq!(
        events[1].kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Failed,
            to: SandboxStatus::Provisioning,
        }
    );
    let shard = layer2_core::sandbox_shard_id(failed.id.as_str());
    let view = store
        .sandbox_admission_routing()
        .unwrap()
        .snapshot(tokio::time::Instant::now())
        .unwrap();
    let scope = view.work_scope().unwrap();
    assert_eq!(lease.owner_member, scope.member_instance_id);
    assert!(scope.buckets.contains(&shard));
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let due = replacement
        .due_sandbox_operations(&scope, now_ms, None, 10)
        .await
        .unwrap();
    let [candidate] = due.candidates.as_slice() else {
        panic!("the admitted Launch repair must be visible in its member bucket");
    };
    assert!(scope.accepts(candidate));
    assert_eq!(candidate.id, failed.id);
    assert!(due.next.is_none());
    let observed = replacement
        .read_admitted_sandbox_operation(&failed.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&observed.lease, lease);
    assert!(observed.owner_epoch > 0);
    assert_eq!(observed.runtime_generation, 1);
    assert_eq!(observed.attempt, 0);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn repair_rejections_do_not_mutate_state_or_append_events() {
    let (client, name) = database("launch_repair_reject").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    store.install_sandbox_admission_routing_fixture().unwrap();
    let failed = admit_failed(&store, "reject", "launch-reject", false).await;
    let events = store.sandbox_events(&failed.id, 0, 10).await.unwrap();

    assert_eq!(
        store
            .schedule_sandbox_launch_command(SandboxLaunchCommand::repair_service_grant(
                failed.id.clone(),
                SubjectId::new("other"),
                "launch-reject".into(),
                MINUTE.into(),
            ))
            .await,
        Err(SandboxStoreError::NotFound)
    );
    assert_eq!(
        store
            .schedule_sandbox_launch_command(SandboxLaunchCommand::repair_service_grant(
                failed.id.clone(),
                failed.owner.clone(),
                "launch-wrong".into(),
                MINUTE.into(),
            ))
            .await
            .unwrap(),
        SandboxLaunchCommandResult::OriginMismatch
    );

    assert_eq!(
        store
            .schedule_sandbox_launch_command(SandboxLaunchCommand::repair_service_grant(
                failed.id.clone(),
                failed.owner.clone(),
                "launch-reject".into(),
                MINUTE.into(),
            ))
            .await
            .unwrap(),
        SandboxLaunchCommandResult::NotEligible(failed.clone())
    );
    let invalid = admit_failed(&store, "state", "launch-state", true).await;
    let mut wrong_state = invalid.clone();
    wrong_state.failure.as_mut().unwrap().detail = "calendar".into();
    wrong_state.revision += 1;
    store
        .save_sandbox(invalid.revision, wrong_state.clone())
        .await
        .unwrap();
    assert_eq!(
        store
            .schedule_sandbox_launch_command(SandboxLaunchCommand::repair_service_grant(
                wrong_state.id.clone(),
                wrong_state.owner.clone(),
                "launch-state".into(),
                MINUTE.into(),
            ))
            .await
            .unwrap(),
        SandboxLaunchCommandResult::NotEligible(wrong_state.clone())
    );

    assert_eq!(
        store.get_sandbox(&failed.id).await.unwrap(),
        Some(failed.clone())
    );
    assert_eq!(
        store.sandbox_events(&failed.id, 0, 10).await.unwrap(),
        events
    );
    assert_eq!(
        store.get_sandbox(&wrong_state.id).await.unwrap(),
        Some(wrong_state)
    );
    assert_eq!(
        store
            .sandbox_events(&invalid.id, 0, 10)
            .await
            .unwrap()
            .len(),
        1
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn launch_revive_persists_numbered_custody_and_honors_reuse_origin_mode() {
    let (client, name) = database("launch_revive").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    store.install_sandbox_admission_routing_fixture().unwrap();
    let created = admit_paused(&store, "created", "launch-created").await;
    let SandboxLaunchCommandResult::Accepted(revived) = store
        .schedule_sandbox_launch_command(SandboxLaunchCommand::revive(
            created.id.clone(),
            created.owner.clone(),
            "launch-created".into(),
            MINUTE.into(),
            false,
        ))
        .await
        .unwrap()
    else {
        panic!("created sandbox revive was refused");
    };
    assert_eq!(
        revived.disposition,
        SandboxLaunchCommandDisposition::Scheduled
    );
    let lease = revived.sandbox.in_flight_operation().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    assert_eq!(revived.sandbox.origin, created.origin);
    assert_eq!(revived.sandbox.lifecycle.home, created.lifecycle.home);
    assert_eq!(
        revived.sandbox.retained_runtime_binding(),
        created.retained_runtime_binding()
    );
    let bucket = layer2_core::sandbox_shard_id(created.id.as_str());
    let saved = store
        .read_admitted_sandbox_operation(&created.id, bucket)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&saved.lease, lease);
    assert_eq!(
        saved.runtime_generation,
        created.lifecycle.runtime_generation_high_water + 1
    );
    assert_trigger_revive_event(&store, &created.id).await;

    let older = admit_paused(&store, "older", "launch-older").await;
    assert_eq!(
        store
            .schedule_sandbox_launch_command(SandboxLaunchCommand::revive(
                older.id.clone(),
                older.owner.clone(),
                "launch-new".into(),
                MINUTE.into(),
                false,
            ))
            .await
            .unwrap(),
        SandboxLaunchCommandResult::OriginMismatch
    );
    let SandboxLaunchCommandResult::Accepted(reused) = store
        .schedule_sandbox_launch_command(SandboxLaunchCommand::revive(
            older.id.clone(),
            older.owner.clone(),
            "launch-new".into(),
            MINUTE.into(),
            true,
        ))
        .await
        .unwrap()
    else {
        panic!("owned older Trigger origin was not reusable");
    };
    assert_eq!(
        reused.disposition,
        SandboxLaunchCommandDisposition::Scheduled
    );

    assert_trigger_revive_event(&store, &older.id).await;

    let manual = manual_paused("manual");
    store.create_sandbox(manual.clone()).await.unwrap();
    let SandboxLaunchCommandResult::Accepted(reused) = store
        .schedule_sandbox_launch_command(SandboxLaunchCommand::revive(
            manual.id.clone(),
            manual.owner.clone(),
            "launch-manual".into(),
            MINUTE.into(),
            true,
        ))
        .await
        .unwrap()
    else {
        panic!("owned manual origin was not reusable");
    };
    assert_eq!(
        reused.disposition,
        SandboxLaunchCommandDisposition::Scheduled
    );
    assert_trigger_revive_event(&store, &manual.id).await;
    client.database(&name).drop().await.unwrap();
}

async fn assert_trigger_revive_event(store: &MongoSandboxStore, id: &SandboxId) {
    let events = store.sandbox_events(id, 0, 10).await.unwrap();
    let event = events.last().unwrap();
    assert_eq!(
        event.kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Paused,
            to: SandboxStatus::Reviving,
        }
    );
    let row = store
        .sandbox_events
        .find_one(doc! {"_id": crate::store::sandbox_events::event_id(id, event.seq)})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.get_str("lifecycle_command_revive_cause").unwrap(),
        "trigger_launch"
    );
}

async fn admit_failed(
    store: &MongoSandboxStore,
    suffix: &str,
    launch_id: &str,
    scoped_home: bool,
) -> Sandbox {
    let mut fresh = fresh_launch_sandbox(suffix, launch_id);
    let id = fresh.id.clone();
    let workspace_pin = scoped_home.then(|| {
        let keys = layer2_core::DeterministicKeyTree::new(id.as_str(), format!("create:{id}"), 1);
        let workspace_id = format!("wks_{}", keys.supervisor_operation_key("default-workspace"));
        let mut profile = workspace(&fresh, &workspace_id, "default-project").profile;
        profile.digest = layer2_core::profiles::content_digest(&profile.content).unwrap();
        fresh.profile.content.workspace_profiles = vec![WorkspaceProfileRef::new(
            profile.id.clone(),
            profile.revision,
        )];
        fresh.profile.digest =
            layer2_core::profiles::content_digest(&fresh.profile.content).unwrap();
        doc! {
            "id": workspace_id,
            "profile": mongodb::bson::serialize_to_document(&profile).unwrap(),
        }
    });
    // This fixture represents an original Launch that predates numbered
    // admission but persisted its exact default Workspace pin.
    let parent = crate::store::sandboxes::sandbox_document(&fresh, 1).unwrap();
    let event = crate::store::sandbox_events::event_document(&SandboxEvent {
        sandbox_id: id.clone(),
        seq: 1,
        appended_at: NOW.into(),
        kind: SandboxEventKind::Created,
    })
    .unwrap();
    store.sandboxes.insert_one(parent).await.unwrap();
    store.sandbox_events.insert_one(event).await.unwrap();
    let mut failed = store.get_sandbox(&id).await.unwrap().unwrap();
    failed.status = SandboxStatus::Failed;
    failed.failure = Some(TypedFailure {
        class: "service_not_granted".into(),
        detail: "github".into(),
    });
    failed.runtime = Some(RuntimeBinding {
        boot_id: None,
        runtime_id: format!("runtime-{suffix}"),
        runtime_version: "image-v1".into(),
        provision_generation: Some(1),
        bound_at: BOUND_AT.into(),
    });
    failed.lifecycle.runtime_generation_high_water = 1;
    failed.work = SandboxWorkState::settled(MINUTE.into());
    if scoped_home {
        let home = native_home(&failed.id);
        let pool = &home.native_pool.as_ref().unwrap().request.pool;
        let runtime = failed.runtime.as_mut().unwrap();
        runtime.boot_id = Some("a".repeat(32));
        runtime.runtime_id = "agent-sandbox:member:sandbox-uid".into();
        runtime.runtime_version.clone_from(&pool.spec.image.uri);
        failed.lifecycle.home = Some(Box::new(home));
        failed.work.execution = Some(ProvisioningExecution::default());
    }
    failed.updated_at = MINUTE.into();
    failed.revision = 2;
    store.save_sandbox(1, failed.clone()).await.unwrap();
    if let Some(pin) = workspace_pin {
        let update = store
            .sandboxes
            .update_one(
                doc! { "_id": id.as_str(), "status": "failed" },
                doc! { "$set": { "op_create_workspace": pin } },
            )
            .await
            .unwrap();
        assert_eq!(update.matched_count, 1);
    }
    failed
}

async fn admit_paused(store: &MongoSandboxStore, suffix: &str, launch_id: &str) -> Sandbox {
    let fresh = fresh_launch_sandbox(suffix, launch_id);
    admit(store, fresh.clone()).await;
    let mut paused = fresh;
    paused.status = SandboxStatus::Paused;
    paused.credential = sandbox("credential-template").credential;
    paused.credential.reaches = paused.profile.content.service_scopes.clone();
    paused.work = SandboxWorkState::settled(MINUTE.into());
    paused.lifecycle.checkpoints.latest = Some(checkpoint(1));
    bind_retained_launch_home(&mut paused);
    paused.updated_at = MINUTE.into();
    paused.revision = 2;
    paused.validate().unwrap();
    store.save_sandbox(1, paused.clone()).await.unwrap();
    paused
}

async fn admit(store: &MongoSandboxStore, sandbox: Sandbox) {
    let name = sandbox.name.clone();
    store
        .admit_sandbox(
            SandboxAdmission::new(sandbox, SandboxAdmissionName::Exact(name), 100, NOW.into())
                .unwrap(),
        )
        .await
        .unwrap();
}

fn fresh_launch_sandbox(suffix: &str, launch_id: &str) -> Sandbox {
    let mut value = provisioning_sandbox(&format!("sbx_launch_{suffix}"));
    value.name = format!("launch-{suffix}");
    value.origin = SandboxOrigin::Trigger {
        launch_id: launch_id.into(),
    };
    value.profile.content.service_scopes = vec![layer2_core::ServiceId::new("github")];
    value.profile.digest = layer2_core::profiles::content_digest(&value.profile.content).unwrap();
    value.credential.reaches = vec![layer2_core::ServiceId::new("github")];
    value
}

fn manual_paused(suffix: &str) -> Sandbox {
    let mut value = sandbox(&format!("sbx_launch_{suffix}"));
    value.name = format!("launch-{suffix}");
    value.status = SandboxStatus::Paused;
    value.runtime = None;
    value.work = SandboxWorkState::settled(MINUTE.into());
    value.lifecycle.checkpoints.latest = Some(checkpoint(2));
    bind_retained_launch_home(&mut value);
    value
}

fn bind_retained_launch_home(sandbox: &mut Sandbox) {
    let home = native_home(&sandbox.id);
    let pool = &home.native_pool.as_ref().unwrap().request.pool;
    sandbox.lifecycle.suspended_runtime = Some(Box::new(RuntimeBinding {
        runtime_id: "agent-sandbox:member:sandbox-uid".into(),
        runtime_version: pool.spec.image.uri.clone(),
        provision_generation: Some(1),
        boot_id: Some("b".repeat(32)),
        bound_at: BOUND_AT.into(),
    }));
    sandbox.lifecycle.home = Some(Box::new(home));
    sandbox.lifecycle.runtime_generation_high_water = 1;
}

fn checkpoint(epoch: u64) -> SandboxCheckpointRef {
    SandboxCheckpointRef::seal(
        &CheckpointReceipt {
            epoch,
            object_reference: format!("checkpoints/launch/{epoch}"),
            sha256: "b".repeat(64),
            writers: WriterState::Held,
        },
        &[],
        NOW,
    )
    .unwrap()
}
