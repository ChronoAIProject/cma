use super::*;
use layer2_core::sandbox::store::WorkspaceAdmissionStore;
use layer2_core::{Authorization, Caller, Capability};

fn failed(parent: &Sandbox) -> Workspace {
    let mut value = workspace(parent);
    value.status = WorkspaceStatus::Failed;
    value.ready_at = None;
    value.resolved_commit = None;
    value.failed = Some(TypedFailure {
        class: "prepare_failed".into(),
        detail: "terminal".into(),
    });
    value.profile.digest = layer2_core::profiles::content_digest(&value.profile.content).unwrap();
    value.work.execution = Some(Default::default());
    value
}
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_prepare_recovery_atomic_replay_auth_and_original_data_retention() {
    let (client, name, store) = database("prepare_recovery").await;
    let parent = sandbox(
        "sbx_recover",
        "owner",
        "recovery",
        SandboxStatus::Active,
        "runtime-v2",
    );
    store.create_sandbox(parent.clone()).await.unwrap();
    let original = failed(&parent);
    store.create_workspace(original.clone()).await.unwrap();
    let owner = Caller::new(
        SubjectId("owner".into()),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let foreign = Caller::new(
        SubjectId("foreign".into()),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    assert!(matches!(
        store
            .begin_workspace_prepare_recovery(&original.id, &foreign, "foreign", NOW.into())
            .await,
        Err(SandboxStoreError::NotFound)
    ));
    let (one, two) = tokio::join!(
        store.begin_workspace_prepare_recovery(&original.id, &owner, "first", NOW.into()),
        store.begin_workspace_prepare_recovery(&original.id, &owner, "first", NOW.into())
    );
    let recovered = one.unwrap();
    assert_eq!(recovered, two.unwrap());
    assert_eq!(recovered.profile, original.profile);
    assert_eq!(recovered.path, original.path);
    assert_eq!(recovered.source, original.source);
    assert_eq!(recovered.id, original.id);
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap().unwrap(),
        parent
    );
    assert_eq!(
        recovered
            .work
            .prepare_recovery
            .as_ref()
            .unwrap()
            .attempts
            .len(),
        1
    );
    assert!(matches!(
        store
            .begin_workspace_prepare_recovery(&original.id, &owner, "new", NOW.into())
            .await,
        Err(SandboxStoreError::WorkspaceRecoveryConflict)
    ));
    let restarted = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(
        restarted
            .begin_workspace_prepare_recovery(&original.id, &owner, "first", NOW.into())
            .await
            .unwrap(),
        recovered
    );
    client.database(&name).drop().await.unwrap();
}
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_prepare_recovery_refuses_any_historical_agent_and_preserves_failed_workspace() {
    let (client, name, store) = database("prepare_recovery_children").await;
    let parent = sandbox(
        "sbx_children",
        "owner",
        "recovery",
        SandboxStatus::Active,
        "runtime-v2",
    );
    store.create_sandbox(parent.clone()).await.unwrap();
    let original = failed(&parent);
    store.create_workspace(original.clone()).await.unwrap();
    store
        .create_agent(agent(&parent, "agt_deleted", AgentStatus::Deleted))
        .await
        .unwrap();
    let admin = Caller::new(
        SubjectId("admin".into()),
        Authorization::new([Capability::ControlAnySandbox]),
    );
    assert!(matches!(
        store
            .begin_workspace_prepare_recovery(&original.id, &admin, "first", NOW.into())
            .await,
        Err(SandboxStoreError::WorkspaceRecoveryConflict)
    ));
    assert_eq!(
        store.get_workspace(&original.id).await.unwrap().unwrap(),
        original
    );
    client.database(&name).drop().await.unwrap();
}

fn retain_test_home(parent: &mut Sandbox) {
    use layer2_core::sandbox::SandboxHome;
    use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};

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
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn workspace_removal_preempts_the_admitted_create_fence_once() {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::store::{WorkspaceAdmission, WorkspaceAdmissionKind};
    use mongodb::bson::doc;
    let (client, name, store) = database("workspace_preempt").await;
    let parent = sandbox(
        "sbx_preempt",
        "owner",
        "preempt",
        SandboxStatus::Active,
        "fixture-image",
    );
    store.create_sandbox(parent.clone()).await.unwrap();
    let mut proposed = workspace(&parent);
    proposed.status = WorkspaceStatus::Preparing;
    proposed
        .work
        .schedule(WorkspaceWorkStep::Prepare, NOW.into());
    proposed.ready_at = None;
    proposed.resolved_commit = None;
    store
        .admit_workspace(WorkspaceAdmission {
            binding: None,
            workspace: proposed.clone(),
            kind: WorkspaceAdmissionKind::Manual,
            event_at: NOW.into(),
        })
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
    use mongodb::bson::{doc, serialize_to_bson};

    let (client, name, store) = database("workspace_tombstone_receipts").await;
    let mut parent = sandbox(
        "sbx_tombstones",
        "owner",
        "tombstones",
        SandboxStatus::Paused,
        "fixture-image",
    );
    retain_test_home(&mut parent);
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

    let original = workspace(&parent);
    store.create_workspace(original.clone()).await.unwrap();
    store
        .workspaces
        .update_one(
            doc! {"_id": original.id.as_str()},
            doc! {"$set": {"record.path": "/home/cma/unrelated"}},
        )
        .await
        .unwrap();
    assert!(matches!(
        store
            .begin_workspace_removal(&original.id, &original.owner, NOW.into())
            .await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    store
        .workspaces
        .update_one(
            doc! {"_id": original.id.as_str()},
            doc! {"$set": {"record.path": &original.path}},
        )
        .await
        .unwrap();
    assert_eq!(
        store.get_workspace(&original.id).await.unwrap(),
        Some(original.clone())
    );
    let removed = store
        .begin_workspace_removal(&original.id, &original.owner, NOW.into())
        .await
        .unwrap();
    assert_eq!(removed.status, WorkspaceStatus::Removed);
    assert_eq!(
        store
            .begin_workspace_removal(&original.id, &original.owner, NOW.into())
            .await
            .unwrap(),
        removed
    );
    let mut replacement = original.clone();
    replacement.id = WorkspaceId("wks_replacement".into());
    store.create_workspace(replacement.clone()).await.unwrap();
    assert_eq!(
        store.get_workspace(&replacement.id).await.unwrap(),
        Some(replacement)
    );
    crate::store::sandbox_mongo::start_transaction(&mut tx)
        .await
        .unwrap();
    let pending = store
        .read_dir_tombstones(&mut tx, &authority)
        .await
        .ok()
        .unwrap();
    assert_eq!(pending.len(), 2);
    assert!(pending.iter().any(|entry| {
        entry.incarnation_id == original.id.as_str() && entry.path == original.path
    }));
    tx.commit_transaction().await.unwrap();
    client.database(&name).drop().await.unwrap();
}
