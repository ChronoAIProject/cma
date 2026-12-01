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

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn scoped_workspace_discovery_skips_a_full_page_of_unrecoverable_legacy_work() {
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::store::WorkspaceWorkerStore;
    use mongodb::bson::doc;

    let (client, name, store) = database("workspace_due_recovery").await;
    let parent = sandbox(
        "sbx_due_recovery",
        "owner",
        "due",
        SandboxStatus::Active,
        "fixture-image",
    );
    store.create_sandbox(parent.clone()).await.unwrap();
    let bucket = layer2_core::sandbox_shard_id(parent.id.as_str());
    store
        .sandboxes
        .update_one(
            doc! {"_id": parent.id.as_str()},
            doc! {"$set": {"shard_id": i32::from(bucket)}},
        )
        .await
        .unwrap();
    let mut ready_for_claim = workspace(&parent);
    ready_for_claim.id = WorkspaceId("wks_z_ready_for_claim".into());
    ready_for_claim.status = WorkspaceStatus::Preparing;
    ready_for_claim.resolved_commit = None;
    ready_for_claim.ready_at = None;
    ready_for_claim
        .work
        .schedule(WorkspaceWorkStep::Prepare, NOW.into());
    for id in 0..3 {
        let name = format!("refused-{id}");
        let mut refused = ready_for_claim.clone();
        refused.id = WorkspaceId(format!("wks_a_refused_{id}"));
        refused.name = name.clone();
        refused.path = format!("/home/cma/{name}");
        refused.work.next_fence = 2;
        refused.work.attempts = 1;
        store.create_workspace(refused).await.unwrap();
    }
    store
        .create_workspace(ready_for_claim.clone())
        .await
        .unwrap();
    let scope = WorkScope {
        member_instance_id: "fixture-member",
        protocol: PROTOCOL_VERSION,
        buckets: &[bucket],
        placement_revision: 1,
    };
    let now = std::time::SystemTime::now();
    let timestamp = layer2_core::rfc3339_at(now);
    let page = store
        .due_workspace_work_in(&scope, &timestamp, None, 3)
        .await
        .unwrap();
    assert_eq!(page.candidates.len(), 1);
    assert_eq!(page.candidates[0].id.id, ready_for_claim.id);
    let expiry = layer2_core::rfc3339_at(now + std::time::Duration::from_secs(30));
    assert!(store
        .claim_workspace_work_in(&scope, &page.candidates[0], timestamp, expiry)
        .await
        .unwrap()
        .is_some());
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn expired_workspace_removal_can_reuse_only_a_timely_runtime_pin() {
    use layer2_core::sandbox::store::WorkspaceWorkerStore;
    use layer2_core::sandbox::SandboxCredentialAuthority;
    use mongodb::bson::doc;
    use std::time::{Duration, SystemTime};

    let (client, name, store) = database("workspace_remove_pin_deadline").await;
    for timely in [false, true] {
        let id = format!("sbx_remove_pin_{timely}");
        let mut parent = sandbox(&id, "owner", &id, SandboxStatus::Active, "fixture-image");
        retain_test_home(&mut parent);
        parent.runtime.as_mut().unwrap().boot_id = Some("a".repeat(32));
        parent.credential.key_generation = 1;
        parent.credential.delivered = true;
        parent.credential.current = Some(SandboxCredentialAuthority {
            generation: 1,
            provider_key_id: "fixture-id".into(),
            provider_state_version: 1,
            issued_at: NOW.into(),
            expires_at: "2027-01-01T00:00:00Z".into(),
            grant_fingerprint: "a".repeat(64),
        });
        store.create_sandbox(parent.clone()).await.unwrap();
        let bucket = layer2_core::sandbox_shard_id(parent.id.as_str());
        store
            .sandboxes
            .update_one(
                doc! {"_id": parent.id.as_str()},
                doc! {"$set": {"shard_id": i32::from(bucket)}},
            )
            .await
            .unwrap();
        let target = workspace(&parent);
        store.create_workspace(target.clone()).await.unwrap();
        let now = SystemTime::now();
        let timestamp = layer2_core::rfc3339_at(now);
        let expires = layer2_core::rfc3339_at(now + Duration::from_secs(30));
        store
            .begin_workspace_removal(&target.id, &target.owner, timestamp.clone())
            .await
            .unwrap();
        let claimed = store
            .claim_workspace_work(&target.id, "fixture-member", timestamp, expires)
            .await
            .unwrap()
            .unwrap();
        let parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
        let (lease, _) = store.workspace_operation(&claimed).await.unwrap();
        if timely {
            store
                .pin_workspace_effect_target(&claimed, &lease, &parent, &[])
                .await
                .unwrap();
        }
        store
            .workspaces
            .update_one(
                doc! {"_id": target.id.as_str()},
                doc! {"$set": {"op_lease.deadline_at_ms": 1_i64}},
            )
            .await
            .unwrap();
        let (expired, _) = store.workspace_operation(&claimed).await.unwrap();
        if !timely {
            assert!(matches!(
                store
                    .pin_workspace_effect_target(&claimed, &expired, &parent, &[])
                    .await,
                Err(SandboxStoreError::Conflict)
            ));
        }
        store
            .fence_expired_workspace_effect(&claimed, &expired)
            .await
            .unwrap();
        let (recovery, _) = store.workspace_operation(&claimed).await.unwrap();
        let result = store
            .pin_workspace_effect_target(&claimed, &recovery, &parent, &[])
            .await;
        if timely {
            result.unwrap();
        } else {
            assert!(matches!(result, Err(SandboxStoreError::Conflict)));
        }
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn paused_workspace_removal_rejects_changes_to_the_admitted_worktree_set() {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::store::WorktreeStore;
    use layer2_core::sandbox::{Worktree, WorktreeStatus};
    use mongodb::bson::doc;

    let (client, name, store) = database("workspace_offline_victim_drift").await;
    let id = "sbx_offline_victims";
    let parent = sandbox(
        id,
        "owner",
        "offline",
        SandboxStatus::Active,
        "fixture-image",
    );
    store.create_sandbox(parent.clone()).await.unwrap();
    let target = workspace(&parent);
    store.create_workspace(target.clone()).await.unwrap();
    let admitted = Worktree {
        id: WorktreeId("wkt_admitted".into()),
        workspace_id: target.id.clone(),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        name: "wt-1".into(),
        path: "/home/cma/project/.worktrees/wt-1".into(),
        branch: "fixture".into(),
        base_commit: "b".repeat(40),
        status: WorktreeStatus::Removed,
        agent_id: None,
        revision: 1,
    };
    store.create_worktree(admitted.clone()).await.unwrap();
    let remove = || store.begin_workspace_removal(&target.id, &target.owner, NOW.into());
    assert_eq!(remove().await.unwrap().status, WorkspaceStatus::Removing);

    let mut paused = sandbox(
        id,
        "owner",
        "offline",
        SandboxStatus::Paused,
        "fixture-image",
    );
    retain_test_home(&mut paused);
    let pause = ActiveOpLease::successor(
        None,
        "fixture-pause".into(),
        MajorOpKind::PauseSandbox,
        "fixture-member".into(),
        0,
    )
    .unwrap();
    let mut replacement = crate::store::sandboxes::sandbox_replacement_fields(&paused).unwrap();
    replacement.insert(
        "op_lease",
        mongodb::bson::serialize_to_bson(&pause).unwrap(),
    );
    store
        .sandboxes
        .update_one(doc! {"_id": id}, doc! {"$set": replacement})
        .await
        .unwrap();

    let mut different = admitted.clone();
    different.id = WorktreeId("wkt_substitute".into());
    different.name = "wt-2".into();
    different.path = "/home/cma/project/.worktrees/wt-2".into();
    store.create_worktree(different.clone()).await.unwrap();
    assert!(matches!(remove().await, Err(SandboxStoreError::Conflict)));
    store
        .worktrees
        .delete_one(doc! {"_id": different.id.as_str()})
        .await
        .unwrap();
    store
        .worktrees
        .delete_one(doc! {"_id": admitted.id.as_str()})
        .await
        .unwrap();
    assert!(matches!(remove().await, Err(SandboxStoreError::Conflict)));
    // A same-name checkout still has to match the original identity.
    different.name = admitted.name.clone();
    different.path = admitted.path.clone();
    store.create_worktree(different.clone()).await.unwrap();
    assert!(matches!(remove().await, Err(SandboxStoreError::Conflict)));
    store
        .worktrees
        .delete_one(doc! {"_id": different.id.as_str()})
        .await
        .unwrap();

    let unchanged = store.get_workspace(&target.id).await.unwrap().unwrap();
    assert_eq!(unchanged.status, WorkspaceStatus::Removing);
    assert!(store
        .sandboxes
        .find_one(doc! {"_id": id})
        .await
        .unwrap()
        .unwrap()
        .get("pending_dir_tombstones")
        .is_none());
    store.create_worktree(admitted).await.unwrap();
    assert_eq!(remove().await.unwrap().status, WorkspaceStatus::Removed);
    client.database(&name).drop().await.unwrap();
}
