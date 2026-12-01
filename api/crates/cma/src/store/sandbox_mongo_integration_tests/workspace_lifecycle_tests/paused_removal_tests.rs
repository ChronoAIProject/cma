use std::sync::Arc;
use std::time::{Duration, SystemTime};

use super::*;
use crate::sandbox::binding_lifecycle_test_support::{
    WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
};
use layer2_core::rfc3339_at;
use layer2_core::sandbox::{RuntimeBinding, SandboxCheckpointRef};
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
use layer3_adapter::wire::RequestFrame;
use layer3_adapter::{
    CheckpointReceipt, CredentialFrame, InstallRequest, RuntimeCredential, SandboxAdapter,
    SandboxCapacity, SandboxSpec, WorkspaceRequest, WorkspaceSource as AdapterSource, WriterState,
};

fn checkpoint(epoch: u64) -> SandboxCheckpointRef {
    SandboxCheckpointRef::seal(
        &CheckpointReceipt {
            epoch,
            object_reference: format!("checkpoints/paused-removal/{epoch}"),
            sha256: "b".repeat(64),
            writers: WriterState::Held,
        },
        &[],
        NOW,
    )
    .unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn workspace_removal_preempts_the_admitted_create_fence_once() {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    let (client, name) = database("workspace_preempt").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let parent = sandbox("sbx_preempt");
    store.create_sandbox(parent.clone()).await.unwrap();
    let proposed = workspace(&parent, "wks_preempt", "project");
    store
        .admit_workspace(workspace_admission(proposed.clone()))
        .await
        .unwrap();

    let read_lease = || async {
        let row = store
            .workspaces
            .find_one(doc! {"_id": proposed.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        mongodb::bson::deserialize_from_bson::<ActiveOpLease>(row["op_lease"].clone()).unwrap()
    };
    let original = read_lease().await;
    let now = mongodb::bson::DateTime::parse_rfc3339_str(NOW)
        .unwrap()
        .timestamp_millis();
    assert_eq!(original.op_kind, MajorOpKind::CreateWorkspace);
    assert_eq!(original.op_fence, 1);
    assert_eq!(original.deadline_at_ms, now + 180_000);

    let remove = || store.begin_workspace_removal(&proposed.id, &proposed.owner, NOW.into());
    let first = remove().await.unwrap();
    let successor = read_lease().await;
    assert_eq!(first.status, WorkspaceStatus::Removing);
    assert_eq!(successor.op_kind, MajorOpKind::RemoveWorkspace);
    assert_eq!(successor.op_fence, original.op_fence + 1);
    assert_ne!(successor.op_id, original.op_id);
    assert_eq!(remove().await.unwrap(), first);
    assert_eq!(read_lease().await, successor);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn workspace_directory_tombstones_keep_unacknowledged_incarnations() {
    use crate::store::workspace_removal::{IncarnationPath, TombstoneParent};
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::SandboxHome;
    use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};
    use mongodb::bson::serialize_to_bson;

    let (client, name) = database("workspace_tombstone_receipts").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut parent = sandbox("sbx_tombstones");
    parent.status = SandboxStatus::Paused;
    parent.runtime = None;
    parent.work = SandboxWorkState::new(SandboxWorkStep::None, NOW.into());
    parent.lifecycle.checkpoints.latest = Some(checkpoint(1));
    parent.lifecycle.checkpoint_epoch_high_water = 1;
    let mut home = SandboxHome::reserve(
        &parent.id,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture-storage".into(),
            capacity_gib: 64,
            template_name: "fixture".into(),
            template_generation: "fixture-generation".into(),
        },
    )
    .unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "fixture-storage-reference".into(),
        storage_generation: "fixture-storage-generation".into(),
    })
    .unwrap();
    parent.lifecycle.runtime_generation_high_water = 1;
    parent.lifecycle.home = Some(Box::new(home));
    store.create_sandbox(parent.clone()).await.unwrap();

    let lease = ActiveOpLease::successor(
        None,
        "fixture-pause".into(),
        MajorOpKind::PauseSandbox,
        "fixture-member".into(),
        0,
    )
    .unwrap();
    store
        .sandboxes
        .update_one(
            doc! {"_id": parent.id.as_str()},
            doc! {"$set": {"op_lease": serialize_to_bson(&lease).unwrap()}},
        )
        .await
        .unwrap();
    let authority = TombstoneParent {
        sandbox: &parent,
        op_fence: lease.op_fence,
    };
    let first = IncarnationPath {
        incarnation_id: "wks_old".into(),
        path: "/home/cma/project".into(),
    };
    let next = IncarnationPath {
        incarnation_id: "wks_new".into(),
        path: first.path.clone(),
    };
    let mut tx = client.start_session().await.unwrap();
    crate::store::sandbox_mongo::start_transaction(&mut tx)
        .await
        .unwrap();
    assert!(store
        .append_dir_tombstones(&mut tx, &authority, &[first.clone(), first])
        .await
        .is_ok());
    let captured = store
        .read_dir_tombstones(&mut tx, &authority)
        .await
        .ok()
        .unwrap();
    assert_eq!(captured.len(), 1);
    assert_eq!(captured[0].incarnation_id, "wks_old");
    tx.commit_transaction().await.unwrap();

    crate::store::sandbox_mongo::start_transaction(&mut tx)
        .await
        .unwrap();
    assert!(store
        .append_dir_tombstones(&mut tx, &authority, &[next])
        .await
        .is_ok());
    let stale = TombstoneParent {
        sandbox: &parent,
        op_fence: lease.op_fence + 1,
    };
    assert!(matches!(
        store.clear_dir_tombstones(&mut tx, &stale, &captured).await,
        Err(crate::store::workspace_admission::ApplyError::Domain(
            SandboxStoreError::Conflict
        ))
    ));
    assert!(store
        .clear_dir_tombstones(&mut tx, &authority, &captured)
        .await
        .is_ok());
    let remaining = store
        .read_dir_tombstones(&mut tx, &authority)
        .await
        .ok()
        .unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].incarnation_id, "wks_new");
    assert_eq!(remaining[0].path, captured[0].path);
    assert_eq!(remaining[0].home_identity, captured[0].home_identity);
    tx.commit_transaction().await.unwrap();
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn paused_and_pausing_sandbox_refuse_workspace_removal_without_mutating_parent_or_siblings() {
    let (client, name) = database("paused_removal_refuse").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();

    for (suffix, status) in [
        ("paused", SandboxStatus::Paused),
        ("pausing", SandboxStatus::Pausing),
    ] {
        let mut parent = sandbox(&format!("sbx_refuse_{suffix}"));
        parent.name = format!("refuse-{suffix}");
        if status == SandboxStatus::Paused {
            parent.status = SandboxStatus::Paused;
            parent.runtime = None;
            parent.work = SandboxWorkState::new(SandboxWorkStep::None, NOW.into());
            parent.lifecycle.checkpoints.latest = Some(checkpoint(1));
            parent.lifecycle.checkpoint_epoch_high_water = 1;
            store.create_sandbox(parent.clone()).await.unwrap();
        } else {
            parent.runtime = Some(RuntimeBinding {
                boot_id: None,
                runtime_id: "rt_pausing".into(),
                runtime_version: "img:v1".into(),
                provision_generation: Some(1),
                bound_at: NOW.into(),
            });
            parent.lifecycle.runtime_generation_high_water = 1;
            store.create_sandbox(parent.clone()).await.unwrap();
            let rev = parent.revision;
            parent.begin_pause(NOW.into(), None).unwrap();
            store.save_sandbox(rev, parent.clone()).await.unwrap();
        }

        let target = ready_workspace(&parent, &format!("wks_target_{suffix}"), "alpha");
        let sibling = ready_workspace(&parent, &format!("wks_sibling_{suffix}"), "beta");
        store.create_workspace(target.clone()).await.unwrap();
        store.create_workspace(sibling.clone()).await.unwrap();

        assert_eq!(
            store
                .begin_workspace_removal(&target.id, &target.owner, NOW.into())
                .await,
            Err(SandboxStoreError::WorkspaceRemovalSandboxPaused)
        );
        assert_eq!(
            store.get_sandbox(&parent.id).await.unwrap(),
            Some(parent.clone())
        );
        assert_eq!(store.get_workspace(&target.id).await.unwrap(), Some(target));
        assert_eq!(
            store.get_workspace(&sibling.id).await.unwrap(),
            Some(sibling)
        );
        let parent_row = store
            .sandboxes
            .find_one(doc! { "_id": parent.id.as_str() })
            .await
            .unwrap()
            .unwrap();
        assert!(!parent_row.contains_key("workspace_admission_fence"));
    }

    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mid_removal_pause_records_durable_failure_reserves_name_and_completes_after_resume() {
    let (client, name) = database("paused_removal_worker").await;
    let store = Arc::new(
        MongoSandboxStore::open(&client, &name)
            .await
            .unwrap()
            .with_renewable_work(true),
    );
    let spec = CodexSandboxSpec::default();
    let image = spec.deployment.image.uri.clone();
    let (adapter, backend) = CodexAdapter::in_memory(spec);
    let adapter: Arc<dyn SandboxAdapter> = Arc::new(adapter);

    let mut parent = sandbox("sbx_mongo_paused_removal");
    let runtime = adapter
        .provision(&SandboxSpec {
            sandbox_id: parent.id.to_string(),
            capacity: SandboxCapacity {
                cpu_millis: parent.profile.content.cpu_millis,
                memory_mib: parent.profile.content.memory_mib,
            },
            created_by: Some("test".into()),
            ..SandboxSpec::default()
        })
        .await
        .unwrap();
    adapter
        .run_install(
            &runtime,
            &InstallRequest::new("sandbox-install-v1:lifecycle", Vec::new()),
        )
        .await
        .unwrap();
    adapter
        .deliver_credential(
            &runtime,
            CredentialFrame {
                operation_id: "cred:sbx_mongo_paused_removal:1".into(),
                value: RuntimeCredential::new("fixture-authority"),
                custody_generation: Some(1),
                github_route: None,
            },
        )
        .await
        .unwrap();
    parent.lifecycle.runtime_generation_high_water = 1;
    parent.lifecycle.checkpoints.latest = Some(checkpoint(1));
    parent.lifecycle.checkpoint_epoch_high_water = 1;
    parent.runtime = Some(RuntimeBinding {
        boot_id: None,
        runtime_id: runtime.0.clone(),
        runtime_version: image,
        provision_generation: Some(1),
        bound_at: NOW.into(),
    });
    store.create_sandbox(parent.clone()).await.unwrap();

    let mut alpha = ready_workspace(&parent, "wks_mongo_alpha", "alpha");
    let receipt = adapter
        .prepare_workspace(
            &runtime,
            &WorkspaceRequest::new(
                "workspace:wks_mongo_alpha:prepare:v1",
                alpha.id.to_string(),
                "alpha",
                AdapterSource::Init,
            ),
        )
        .await
        .unwrap();
    alpha.resolved_commit = Some(receipt.resolved_commit);
    let sibling = ready_workspace(&parent, "wks_mongo_sibling", "sibling");
    store.create_workspace(alpha.clone()).await.unwrap();
    store.create_workspace(sibling.clone()).await.unwrap();

    // Admit deletion while parent is Active, then transition parent to Paused before worker runs.
    let now = SystemTime::now();
    let removing = store
        .begin_workspace_removal(&alpha.id, &alpha.owner, rfc3339_at(now))
        .await
        .unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);

    let mut paused = parent.clone();
    paused.status = SandboxStatus::Paused;
    paused.runtime = None;
    paused.work = SandboxWorkState::new(SandboxWorkStep::None, NOW.into());
    paused.revision += 1;
    store
        .save_sandbox(parent.revision, paused.clone())
        .await
        .unwrap();

    let worker = WorkspaceWorker::new(
        WorkspaceWorkerDependencies {
            store: store.clone(),
            adapter: adapter.clone(),
        },
        WorkspaceWorkerConfig::new("mongo-remove-worker", "test").with_replicas(true),
    );
    assert!(worker.run_one(&alpha.id, now).await.unwrap());

    let failed = store.get_workspace(&alpha.id).await.unwrap().unwrap();
    assert_eq!(failed.status, WorkspaceStatus::Failed);
    assert_eq!(failed.work.step, WorkspaceWorkStep::None);
    assert!(failed.work.lease.is_none());
    assert!(failed.removed_at.is_none());
    assert_eq!(
        failed.failed,
        Some(TypedFailure {
            class: Workspace::REMOVAL_SANDBOX_PAUSED_CLASS.into(),
            detail: Workspace::PAUSED_REMOVAL_RECOVERY.into(),
        })
    );
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap().unwrap().status,
        SandboxStatus::Paused
    );
    assert_eq!(
        store.get_workspace(&sibling.id).await.unwrap(),
        Some(sibling.clone())
    );
    assert!(store
        .due_workspace_work(&rfc3339_at(now + Duration::from_secs(3600)), 50)
        .await
        .unwrap()
        .is_empty());
    let events = store.sandbox_events(&parent.id, 0, 50).await.unwrap();
    assert!(events.iter().any(|event| {
        matches!(
            &event.kind,
            SandboxEventKind::WorkspaceFailed {
                workspace_id,
                failure,
            } if workspace_id == &alpha.id
                && failure.class == Workspace::REMOVAL_SANDBOX_PAUSED_CLASS
                && failure.detail == Workspace::PAUSED_REMOVAL_RECOVERY
        )
    }));

    // Name stays reserved while Paused (and refused admission must not revive the Paused Sandbox).
    let duplicate = workspace(&paused, "wks_mongo_alpha_dup", "alpha");
    assert_eq!(
        store
            .admit_workspace(workspace_admission(duplicate.clone()))
            .await,
        Err(SandboxStoreError::WorkspaceNameConflict)
    );
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap().unwrap().status,
        SandboxStatus::Paused
    );
    assert_eq!(
        store
            .begin_workspace_removal(&alpha.id, &alpha.owner, rfc3339_at(now))
            .await,
        Err(SandboxStoreError::WorkspaceRemovalSandboxPaused)
    );

    // Resume parent to Active: name is still reserved until removal completes.
    let mut resumed = paused.clone();
    resumed.status = SandboxStatus::Active;
    resumed.runtime = parent.runtime.clone();
    resumed.credential.delivered = true;
    resumed.credential.current = parent.credential.current.clone();
    resumed.work = parent.work.clone();
    resumed.revision += 1;
    store
        .save_sandbox(paused.revision, resumed.clone())
        .await
        .unwrap();
    assert_eq!(
        store
            .admit_workspace(workspace_admission(duplicate.clone()))
            .await,
        Err(SandboxStoreError::WorkspaceNameConflict)
    );

    // Retrying Delete workspace re-admits Removing and completes cleanly on the active Runtime.
    let retry_at = SystemTime::now();
    let readmitted = store
        .begin_workspace_removal(&alpha.id, &alpha.owner, rfc3339_at(retry_at))
        .await
        .unwrap();
    assert_eq!(readmitted.status, WorkspaceStatus::Removing);
    assert!(readmitted.failed.is_none());
    assert!(worker.run_one(&alpha.id, retry_at).await.unwrap());

    let removed = store.get_workspace(&alpha.id).await.unwrap().unwrap();
    assert_eq!(removed.status, WorkspaceStatus::Removed);
    assert_eq!(removed.work.step, WorkspaceWorkStep::None);
    assert!(removed.removed_at.is_some());
    assert!(removed.failed.is_none());
    assert_eq!(
        store.get_workspace(&sibling.id).await.unwrap(),
        Some(sibling)
    );
    assert_eq!(
        backend
            .requests()
            .await
            .iter()
            .filter(|(_, frame)| matches!(frame, RequestFrame::RemoveWorkspace(_)))
            .count(),
        1
    );

    // Only after Removed is the name slot released in MongoDB.
    let replacement = workspace(&resumed, "wks_mongo_alpha_recreated", "alpha");
    let created = store
        .admit_workspace(workspace_admission(replacement.clone()))
        .await
        .unwrap();
    assert_eq!(created, WorkspaceAdmissionResult::Created(replacement));

    client.database(&name).drop().await.unwrap();
}
