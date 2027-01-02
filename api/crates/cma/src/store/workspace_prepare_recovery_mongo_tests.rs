use super::*;
use layer2_core::sandbox::store::WorkspaceAdmissionStore;
use layer2_core::{Authorization, Caller, Capability};

#[path = "workspace_prepare_recovery_mongo_tests/guarded_effects.rs"]
mod guarded_effects;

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
async fn mongo_prepare_recovery_refuses_unknown_or_unwitnessed_failure() {
    use mongodb::bson::doc;

    let (client, name, store) = database("prepare_recovery_unknown").await;
    let parent = sandbox(
        "sbx_unknown",
        "owner",
        "unknown",
        SandboxStatus::Active,
        "fixture",
    );
    store.create_sandbox(parent.clone()).await.unwrap();
    let mut workspace = failed(&parent);
    workspace.failed.as_mut().unwrap().class = "workspace_prepare_outcome_unknown".into();
    store.create_workspace(workspace.clone()).await.unwrap();
    let actor = Caller::new(
        workspace.owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let filter = doc! {"_id": workspace.id.as_str()};
    for class in [
        "workspace_prepare_outcome_unknown",
        Workspace::INITIALIZATION_DISCARDED_CLASS,
    ] {
        let revision = workspace.revision;
        workspace.revision += 1;
        workspace.failed.as_mut().unwrap().class = class.into();
        store
            .save_workspace(revision, workspace.clone())
            .await
            .unwrap();
        let before = store
            .workspaces
            .find_one(filter.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            store
                .begin_workspace_prepare_recovery(&workspace.id, &actor, "retry", NOW.into())
                .await,
            Err(SandboxStoreError::WorkspaceRecoveryConflict)
        );
        assert_eq!(
            store
                .workspaces
                .find_one(filter.clone())
                .await
                .unwrap()
                .unwrap(),
            before
        );
    }
    client.database(&name).drop().await.unwrap();
}
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_prepare_recovery_replays_the_original_actor_and_key_without_writes() {
    use crate::store::sandbox_mongo::runtime_credit_fixture::FreshRuntimeStanding;
    use cma_core_store::credit_standing::{CreditAdmission, CreditStart};
    use mongodb::bson::doc;
    use std::sync::Arc;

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
    let operator = Caller::new(
        SubjectId("operator".into()),
        Authorization::new([Capability::ControlAnySandbox]),
    );
    let read_document = || async {
        store
            .workspaces
            .find_one(doc! {"_id": original.id.as_str()})
            .await
            .unwrap()
            .unwrap()
    };
    let standing = Arc::new(FreshRuntimeStanding::for_start(
        CreditStart::Ordinary,
        CreditAdmission::Allowed,
    ));
    store.install_credit_standing(standing.clone()).unwrap();
    assert_eq!(
        store
            .begin_workspace_prepare_recovery(&original.id, &foreign, "first", NOW.into())
            .await,
        Err(SandboxStoreError::NotFound)
    );
    assert!(standing.calls().is_empty());

    let (one, two) = tokio::join!(
        store.begin_workspace_prepare_recovery(&original.id, &owner, "first", NOW.into()),
        store.begin_workspace_prepare_recovery(&original.id, &owner, "first", NOW.into()),
    );
    let admitted = one.unwrap();
    assert_eq!(two.unwrap(), admitted);
    assert_eq!(admitted.status, WorkspaceStatus::Preparing);
    assert_eq!(admitted.revision, original.revision + 1);
    assert_eq!(
        admitted
            .work
            .prepare_recovery
            .as_ref()
            .unwrap()
            .attempts
            .len(),
        1
    );
    let before = read_document().await;
    let lease: layer2_core::sandbox::lifecycle::ActiveOpLease =
        mongodb::bson::deserialize_from_document(before.get_document("op_lease").unwrap().clone())
            .unwrap();
    assert_eq!(
        lease.op_kind,
        layer2_core::sandbox::lifecycle::MajorOpKind::CreateWorkspace
    );
    assert_eq!(lease.op_fence, 1);
    assert_eq!(lease.op_id, "first");
    let calls = standing.calls();
    assert_eq!(calls.first(), Some(&("preflight", original.owner.clone())));
    assert!(calls.contains(&("session", original.owner.clone())));
    assert_eq!(
        store
            .begin_workspace_prepare_recovery(&original.id, &owner, "first", NOW.into())
            .await,
        Ok(admitted.clone())
    );
    assert_eq!(standing.calls(), calls);
    assert_eq!(read_document().await, before);
    for (actor, key) in [(&owner, "new"), (&operator, "first")] {
        assert_eq!(
            store
                .begin_workspace_prepare_recovery(&original.id, actor, key, NOW.into())
                .await,
            Err(SandboxStoreError::WorkspaceRecoveryConflict)
        );
    }
    assert_eq!(
        store
            .begin_workspace_prepare_recovery(&original.id, &foreign, "first", NOW.into())
            .await,
        Err(SandboxStoreError::NotFound)
    );
    let restarted = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(
        restarted
            .begin_workspace_prepare_recovery(&original.id, &owner, "first", NOW.into())
            .await
            .unwrap(),
        admitted
    );
    assert_eq!(read_document().await, before);
    assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), Some(parent));
    client.database(&name).drop().await.unwrap();
}
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_prepare_recovery_refuses_any_historical_agent_and_preserves_failed_workspace() {
    use crate::store::sandbox_mongo::start_transaction;
    use crate::store::workspace_admission::commit::read_removal_children;
    use layer2_core::sandbox::store::WorktreeStore;
    use layer2_core::sandbox::{Worktree, WorktreeStatus};
    use mongodb::bson::doc;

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
    let historical = agent(&parent, "agt_deleted", AgentStatus::Deleted);
    let removed = Worktree {
        id: historical.worktree_id.clone(),
        workspace_id: original.id.clone(),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        name: "wt-1".into(),
        path: format!("{}/.worktrees/wt-1", original.path),
        branch: "cma/wt-1".into(),
        base_commit: "a".repeat(40),
        status: WorktreeStatus::Removed,
        agent_id: Some(historical.id.clone()),
        revision: 1,
    };
    store.create_worktree(removed.clone()).await.unwrap();
    store.create_agent(historical.clone()).await.unwrap();

    let mut tx = client.start_session().await.unwrap();
    start_transaction(&mut tx).await.unwrap();
    let Ok(children) = read_removal_children(&store, &original, &mut tx).await else {
        panic!("the historical Agent and its removed Worktree must qualify");
    };
    tx.abort_transaction().await.unwrap();
    assert_eq!(children.agents, [historical]);
    assert_eq!(children.worktrees.get(&removed.id), Some(&removed));

    let filter = doc! {"_id": original.id.as_str()};
    let before = store
        .workspaces
        .find_one(filter.clone())
        .await
        .unwrap()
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
    assert_eq!(
        store.workspaces.find_one(filter).await.unwrap(),
        Some(before)
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_prepare_recovery_admits_a_successor_only_after_confirmed_discard() {
    use crate::sandbox::binding_lifecycle_test_support::WorkspaceWorker;
    use crate::store::workspace_prepare_recovery::DISCARDED_INITIALIZATION_LEASE;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase};
    use layer2_core::sandbox::store::WorkspaceWorkerStore;
    use layer2_core::sandbox::SandboxCredentialAuthority;
    use mongodb::bson::doc;
    use std::time::{Duration, SystemTime};

    let (client, name, _) = database("prepare_recovery_fence").await;
    let (store, selectors) = guarded_effects::observe_workspace_writes(&name).await;
    let mut parent = sandbox(
        "sbx_discard",
        "owner",
        "discard",
        SandboxStatus::Active,
        "fixture",
    );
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
    store.sandboxes.update_one(
        doc! {"_id": parent.id.as_str()},
        doc! {"$set": {"shard_id": i32::from(layer2_core::sandbox_shard_id(parent.id.as_str()))}},
    ).await.unwrap();
    let original = failed(&parent);
    store.create_workspace(original.clone()).await.unwrap();
    let actor = Caller::new(
        original.owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let now = SystemTime::now();
    let at = layer2_core::rfc3339_at(now);
    store
        .begin_workspace_prepare_recovery(&original.id, &actor, "first", at.clone())
        .await
        .unwrap();
    let claim = store
        .claim_workspace_work(
            &original.id,
            "fixture-member",
            at.clone(),
            layer2_core::rfc3339_at(now + Duration::from_secs(30)),
        )
        .await
        .unwrap()
        .unwrap();
    let (lease, _) = store.workspace_operation(&claim).await.unwrap();
    store
        .pin_workspace_effect_target(&claim, &lease, &parent, &[])
        .await
        .unwrap();
    let id = doc! {"_id": original.id.as_str()};
    store
        .workspaces
        .update_one(
            id.clone(),
            doc! {"$set": {
                "op_lease.deadline_at_ms": 1_i64,
                "workspace_operation_claim.deadline_at_ms": 1_i64,
            }},
        )
        .await
        .unwrap();
    let (expired, _) = store.workspace_operation(&claim).await.unwrap();
    store
        .fence_expired_workspace_effect(&claim, &expired)
        .await
        .unwrap();
    let (rollback, _) = store.workspace_operation(&claim).await.unwrap();
    assert_eq!(rollback.phase, OpExecPhase::FencingRollback);
    let pending = store
        .workspaces
        .find_one(id.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store
            .begin_workspace_prepare_recovery(&original.id, &actor, "second", at.clone())
            .await,
        Err(SandboxStoreError::WorkspaceRecoveryConflict),
    );
    assert_eq!(
        store
            .workspaces
            .find_one(id.clone())
            .await
            .unwrap()
            .unwrap(),
        pending
    );

    selectors.lock().unwrap().clear();
    let discarded = store
        .publish_workspace_initialization_discard(&claim, &parent, &rollback, &at)
        .await
        .unwrap();
    guarded_effects::assert_workspace_write_selector(
        &selectors.lock().unwrap(),
        &claim,
        &rollback,
        "workspace_effect_target",
    );
    assert_eq!(discarded.status, WorkspaceStatus::Failed);
    let settled = store
        .workspaces
        .find_one(id.clone())
        .await
        .unwrap()
        .unwrap();
    for field in [
        "op_lease",
        "workspace_operation_claim",
        "workspace_effect_target",
    ] {
        assert!(!settled.contains_key(field), "retained {field}");
    }
    assert_eq!(
        settled
            .get_document(DISCARDED_INITIALIZATION_LEASE)
            .unwrap(),
        pending.get_document("op_lease").unwrap()
    );
    let recovered = store
        .begin_workspace_prepare_recovery(&original.id, &actor, "second", at.clone())
        .await
        .unwrap();
    assert_eq!(recovered.status, WorkspaceStatus::Preparing);
    assert_eq!(recovered.revision, discarded.revision + 1);
    let row = store
        .workspaces
        .find_one(id.clone())
        .await
        .unwrap()
        .unwrap();
    let successor: ActiveOpLease =
        mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
            .unwrap();
    assert_eq!(successor.op_kind, rollback.op_kind);
    assert_eq!(successor.op_fence, rollback.op_fence + 1);
    assert_eq!(successor.op_id, "second");
    assert_eq!(
        store
            .publish_workspace_initialization_discard(&claim, &parent, &rollback, &at)
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(store.workspaces.find_one(id).await.unwrap().unwrap(), row);

    let store = std::sync::Arc::new(store);
    let (worker, requests) = WorkspaceWorker::initialize_reply_loss_fixture(store.clone(), &parent);
    assert!(worker
        .run_one(&original.id, SystemTime::now())
        .await
        .unwrap());
    let expected_key = successor
        .effect_keys(original.id.as_str())
        .supervisor_operation_key("initialize-workspace")
        .to_string();
    {
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].request.rt_op_id, expected_key);
        assert!(requests[0].authority_fence > successor.op_fence);
    }
    let pending = store.get_workspace(&original.id).await.unwrap().unwrap();
    assert_eq!(pending.status, WorkspaceStatus::Preparing);
    assert_eq!(pending.work.attempts, 1);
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
    use layer2_core::sandbox::store::{
        WorkspaceAdmission, WorkspaceAdmissionKind, WorkspaceWorkerStore,
    };
    use mongodb::bson::doc;
    use std::time::{Duration, SystemTime};
    let (client, name, store) = database("workspace_preempt").await;
    let parent = sandbox(
        "sbx_preempt",
        "owner",
        "preempt",
        SandboxStatus::Active,
        "fixture-image",
    );
    store.create_sandbox(parent.clone()).await.unwrap();
    let shard = layer2_core::sandbox_shard_id(parent.id.as_str());
    store
        .sandboxes
        .update_one(
            doc! {"_id": parent.id.as_str()},
            doc! {"$set": {"shard_id": i32::from(shard)}},
        )
        .await
        .unwrap();
    let mut proposed = workspace(&parent);
    proposed.status = WorkspaceStatus::Preparing;
    proposed.work.reset_schedule(NOW.into());
    proposed.ready_at = None;
    proposed.resolved_commit = None;
    let admitted_at = layer2_core::rfc3339_at(SystemTime::now());
    store
        .admit_workspace(WorkspaceAdmission {
            binding: None,
            workspace: proposed.clone(),
            kind: WorkspaceAdmissionKind::Manual,
            event_at: admitted_at.clone(),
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
    let now = mongodb::bson::DateTime::parse_rfc3339_str(&admitted_at)
        .unwrap()
        .timestamp_millis();
    assert_eq!(original.op_kind, MajorOpKind::CreateWorkspace);
    assert_eq!(original.op_fence, 1);
    assert_eq!(original.deadline_at_ms, now + 180_000);

    let claim = || async {
        let now = SystemTime::now();
        store
            .claim_workspace_work(
                &proposed.id,
                "fixture-member",
                layer2_core::rfc3339_at(now),
                layer2_core::rfc3339_at(now + Duration::from_secs(15)),
            )
            .await
            .unwrap()
            .unwrap()
    };
    let creating = claim().await;
    let (create_lease, _) = store.workspace_operation(&creating).await.unwrap();
    let remove = || {
        store.begin_workspace_removal(
            &proposed.id,
            &proposed.owner,
            layer2_core::rfc3339_at(SystemTime::now()),
        )
    };
    let first = remove().await.unwrap();
    let successor = read_lease().await;
    assert_eq!(first.status, WorkspaceStatus::Removing);
    assert_eq!(successor.op_kind, MajorOpKind::RemoveWorkspace);
    assert_eq!(successor.op_fence, create_lease.op_fence + 1);
    assert_ne!(successor.op_id, original.op_id);
    assert_eq!(remove().await.unwrap(), first);
    assert_eq!(read_lease().await, successor);
    assert_eq!(
        store.workspace_operation(&creating).await,
        Err(SandboxStoreError::Conflict)
    );
    let removing = claim().await;
    let (removal_lease, originating_fence) = store.workspace_operation(&removing).await.unwrap();
    assert_eq!(removal_lease.op_kind, MajorOpKind::RemoveWorkspace);
    assert_eq!(originating_fence, successor.op_fence);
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
    use layer2_core::sandbox::{lifecycle::MajorOpKind, store::WorkspaceWorkerStore};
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
    ready_for_claim.work.reset_schedule(NOW.into());
    let mut refused_rows = Vec::new();
    for id in 0..3 {
        let name = format!("refused-{id}");
        let mut refused = ready_for_claim.clone();
        refused.id = WorkspaceId(format!("wks_a_refused_{id}"));
        refused.name = name.clone();
        refused.path = format!("/home/cma/{name}");
        refused.work.next_fence = 2;
        refused.work.attempts = 1;
        store.create_workspace(refused.clone()).await.unwrap();
        refused_rows.push(refused);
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
    let scoped_claim = store
        .claim_workspace_work_in(
            &scope,
            &page.candidates[0],
            timestamp.clone(),
            expiry.clone(),
        )
        .await
        .unwrap()
        .unwrap();
    for refused in refused_rows {
        assert!(store
            .claim_workspace_work(
                &refused.id,
                scope.member_instance_id,
                timestamp.clone(),
                expiry.clone(),
            )
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            store.get_workspace(&refused.id).await.unwrap(),
            Some(refused)
        );
    }

    let mut by_id = ready_for_claim;
    by_id.id = WorkspaceId("wks_by_id_first_claim".into());
    by_id.name = "by-id".into();
    by_id.path = "/home/cma/by-id".into();
    store.create_workspace(by_id.clone()).await.unwrap();
    let by_id_claim = store
        .claim_workspace_work(&by_id.id, scope.member_instance_id, timestamp, expiry)
        .await
        .unwrap()
        .unwrap();
    for claimed in [scoped_claim, by_id_claim] {
        let (lease, origin) = store.workspace_operation(&claimed).await.unwrap();
        assert_eq!(claimed.operation_lease(), Some(&lease));
        assert_eq!(lease.op_kind, MajorOpKind::CreateWorkspace);
        assert_eq!(lease.op_id, format!("workspace:{}:create", claimed.id));
        assert_eq!(lease.op_fence, 1);
        assert_eq!(origin, 1);
        assert_eq!(lease.owner_member, scope.member_instance_id);
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn workspace_sweeps_advance_past_a_full_page_of_blocked_parents() {
    use crate::agent_manager::shard_router::{DispatchFixture, DispatchRouting};
    use crate::sandbox::binding_lifecycle_test_support::{
        WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
    };
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
    use mongodb::bson::doc;

    for scoped in [false, true] {
        let (client, name, store) = database("workspace_sweep_cursor").await;
        let store = Arc::new(store);
        let blocked = sandbox(
            "sbx_held",
            "owner",
            "held",
            SandboxStatus::Active,
            "fixture",
        );
        let ready = sandbox(
            "sbx_ready",
            "owner",
            "ready",
            SandboxStatus::Active,
            "fixture",
        );
        for parent in [&blocked, &ready] {
            store.create_sandbox(parent.clone()).await.unwrap();
            let shard = layer2_core::sandbox_shard_id(parent.id.as_str());
            store
                .sandboxes
                .update_one(
                    doc! {"_id": parent.id.as_str()},
                    doc! {"$set": {"shard_id": i32::from(shard)}},
                )
                .await
                .unwrap();
        }
        let pause = ActiveOpLease::successor(
            None,
            "fixture-pause".into(),
            MajorOpKind::PauseSandbox,
            "fixture-member".into(),
            0,
        )
        .unwrap();
        let now = std::time::SystemTime::now();
        let at = layer2_core::rfc3339_at(now);
        for index in 0..50 {
            let mut target = workspace(&blocked);
            target.id = WorkspaceId(format!("wks_a_{index:02}"));
            target.name = format!("blocked-{index}");
            target.path = format!("/home/cma/{}", target.name);
            store.create_workspace(target.clone()).await.unwrap();
            store
                .begin_workspace_removal(&target.id, &target.owner, at.clone())
                .await
                .unwrap();
        }
        let mut eligible = workspace(&ready);
        eligible.id = WorkspaceId("wks_z_eligible".into());
        store.create_workspace(eligible.clone()).await.unwrap();
        store
            .begin_workspace_removal(&eligible.id, &eligible.owner, at.clone())
            .await
            .unwrap();
        store
            .sandboxes
            .update_one(
                doc! {"_id": blocked.id.as_str()},
                doc! {"$set": {"ledger_maintenance": true}},
            )
            .await
            .unwrap();
        let mut paused = sandbox(
            "sbx_ready",
            "owner",
            "ready",
            SandboxStatus::Paused,
            "fixture",
        );
        retain_test_home(&mut paused);
        let mut fields = crate::store::sandboxes::sandbox_replacement_fields(&paused).unwrap();
        fields.insert(
            "op_lease",
            mongodb::bson::serialize_to_bson(&pause).unwrap(),
        );
        store
            .sandboxes
            .update_one(doc! {"_id": ready.id.as_str()}, doc! {"$set": fields})
            .await
            .unwrap();

        let (adapter, backend) = CodexAdapter::in_memory(CodexSandboxSpec::default());
        let worker = WorkspaceWorker::new(
            WorkspaceWorkerDependencies {
                store: store.clone(),
                adapter: Arc::new(adapter),
            },
            WorkspaceWorkerConfig::new("fixture-member", "test"),
        );
        let routing = DispatchRouting::fixture();
        let sweep = || async {
            if scoped {
                worker.run_due_in(now, &routing).await
            } else {
                worker.run_due(now).await
            }
        };
        assert_eq!(sweep().await.unwrap(), 0);
        assert_eq!(
            store
                .get_workspace(&eligible.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            WorkspaceStatus::Removing
        );
        assert_eq!(sweep().await.unwrap(), 1);
        assert_eq!(
            store
                .get_workspace(&eligible.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            WorkspaceStatus::Removed
        );
        assert!(backend.requests().await.is_empty());
        client.database(&name).drop().await.unwrap();
    }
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
        let read_target = || async {
            store
                .workspaces
                .find_one(doc! {"_id": target.id.as_str()})
                .await
                .unwrap()
                .unwrap()
                .get("workspace_effect_target")
                .cloned()
        };
        let mut changed_runtime = parent.clone();
        changed_runtime.runtime.as_mut().unwrap().runtime_id = "different-runtime".into();
        let mut changed_boot = parent.clone();
        changed_boot.runtime.as_mut().unwrap().boot_id = Some("b".repeat(32));
        let mut changed_generation = parent.clone();
        changed_generation
            .runtime
            .as_mut()
            .unwrap()
            .provision_generation = Some(2);
        changed_generation.lifecycle.runtime_generation_high_water = 2;
        let mut changed_home = parent.clone();
        changed_home
            .lifecycle
            .home
            .as_mut()
            .unwrap()
            .receipt
            .as_mut()
            .unwrap()
            .storage_generation = "different-storage-generation".into();
        let alternatives = [
            changed_runtime,
            changed_boot,
            changed_generation,
            changed_home,
        ];
        for other in &alternatives {
            assert_eq!(
                store
                    .pin_workspace_effect_target(&claimed, &lease, other, &[])
                    .await,
                Err(SandboxStoreError::Conflict)
            );
            assert!(read_target().await.is_none());
        }
        if timely {
            store
                .pin_workspace_effect_target(&claimed, &lease, &parent, &[])
                .await
                .unwrap();
        }
        let original_pin = read_target().await;
        assert_eq!(original_pin.is_some(), timely);
        store
            .workspaces
            .update_one(
                doc! {"_id": target.id.as_str()},
                doc! {"$set": {"op_lease.deadline_at_ms": 1_i64, "workspace_operation_claim.deadline_at_ms": 1_i64}},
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
        for other in &alternatives {
            assert_eq!(
                store
                    .pin_workspace_effect_target(&claimed, &recovery, other, &[])
                    .await,
                Err(SandboxStoreError::Conflict)
            );
            assert_eq!(read_target().await, original_pin);
        }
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
async fn offline_workspace_removal_rejects_changes_to_the_admitted_victim_set() {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::store::WorktreeStore;
    use layer2_core::sandbox::{Worktree, WorktreeStatus};
    use mongodb::bson::doc;
    use mongodb::error::{ErrorKind, WriteFailure};

    for status in [SandboxStatus::Paused, SandboxStatus::Retired] {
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
        let admitted_agent = agent(&parent, "agt_admitted", AgentStatus::Deleted);
        let admitted_worktree = Worktree {
            id: admitted_agent.worktree_id.clone(),
            workspace_id: target.id.clone(),
            sandbox_id: parent.id.clone(),
            owner: parent.owner.clone(),
            name: "wt-1".into(),
            path: "/home/cma/project/.worktrees/wt-1".into(),
            branch: "fixture".into(),
            base_commit: "b".repeat(40),
            status: WorktreeStatus::Removed,
            agent_id: Some(admitted_agent.id.clone()),
            revision: 1,
        };
        store
            .create_worktree(admitted_worktree.clone())
            .await
            .unwrap();
        store.create_agent(admitted_agent.clone()).await.unwrap();
        let remove = || store.begin_workspace_removal(&target.id, &target.owner, NOW.into());
        let removing = remove().await.unwrap();
        assert_eq!(removing.status, WorkspaceStatus::Removing);
        let orphan = if status == SandboxStatus::Retired {
            let mut orphan_parent = target.clone();
            orphan_parent.id = WorkspaceId("wks_retired_orphan".into());
            orphan_parent.name = "retired-orphan".into();
            orphan_parent.path = "/home/cma/retired-orphan".into();
            store.create_workspace(orphan_parent.clone()).await.unwrap();
            let mut orphan = admitted_worktree.clone();
            orphan.id = WorktreeId("wkt_retired_orphan".into());
            orphan.workspace_id = orphan_parent.id.clone();
            orphan.path = format!("{}/.worktrees/{}", orphan_parent.path, orphan.name);
            orphan.agent_id = None;
            orphan.status = WorktreeStatus::Ready;
            store.create_worktree(orphan.clone()).await.unwrap();
            let admission = store
                .begin_workspace_removal(&orphan_parent.id, &orphan_parent.owner, NOW.into())
                .await
                .unwrap();
            assert_eq!(admission.status, WorkspaceStatus::Removing);
            Some((admission, orphan))
        } else {
            None
        };

        let mut offline = sandbox(
            id,
            "owner",
            "offline",
            SandboxStatus::Paused,
            "fixture-image",
        );
        if status == SandboxStatus::Paused {
            retain_test_home(&mut offline);
        } else {
            offline.status = SandboxStatus::Retired;
            offline.retired_at = Some(NOW.into());
            offline.lifecycle.checkpoints.latest = None;
        }
        offline.validate().unwrap();
        let mut fields = crate::store::sandboxes::sandbox_replacement_fields(&offline).unwrap();
        if status == SandboxStatus::Paused {
            let pause = ActiveOpLease::successor(
                None,
                "fixture-pause".into(),
                MajorOpKind::PauseSandbox,
                "fixture-member".into(),
                0,
            )
            .unwrap();
            fields.insert(
                "op_lease",
                mongodb::bson::serialize_to_bson(&pause).unwrap(),
            );
        }
        store
            .sandboxes
            .update_one(doc! {"_id": id}, doc! {"$set": fields})
            .await
            .unwrap();

        if let Some((admission, worktree)) = orphan {
            let settle =
                || store.begin_workspace_removal(&admission.id, &admission.owner, NOW.into());
            assert_eq!(settle().await, Err(SandboxStoreError::SandboxNotReady));
            assert_eq!(
                store.get_workspace(&admission.id).await.unwrap().as_ref(),
                Some(&admission)
            );
            assert_eq!(
                store.get_worktree(&worktree.id).await.unwrap().as_ref(),
                Some(&worktree)
            );
            let mut settled = worktree.clone();
            settled.revision += 1;
            settled.status = WorktreeStatus::Removed;
            store
                .save_worktree(worktree.revision, settled.clone())
                .await
                .unwrap();
            assert_eq!(settle().await.unwrap().status, WorkspaceStatus::Removed);
            assert_eq!(
                store.get_worktree(&worktree.id).await.unwrap(),
                Some(settled)
            );
        }

        let mut other_worktree = admitted_worktree.clone();
        other_worktree.id = WorktreeId("wkt_substitute".into());
        other_worktree.name = "wt-2".into();
        other_worktree.path = "/home/cma/project/.worktrees/wt-2".into();
        other_worktree.agent_id = None;
        store.create_worktree(other_worktree.clone()).await.unwrap();
        assert!(matches!(remove().await, Err(SandboxStoreError::Conflict)));
        store
            .worktrees
            .delete_one(doc! {"_id": other_worktree.id.as_str()})
            .await
            .unwrap();
        store
            .worktrees
            .delete_one(doc! {"_id": admitted_worktree.id.as_str()})
            .await
            .unwrap();
        assert!(matches!(remove().await, Err(SandboxStoreError::Conflict)));
        other_worktree.name = admitted_worktree.name.clone();
        other_worktree.path = admitted_worktree.path.clone();
        store.create_worktree(other_worktree.clone()).await.unwrap();
        assert!(matches!(remove().await, Err(SandboxStoreError::Conflict)));
        assert_eq!(
            store.get_worktree(&other_worktree.id).await.unwrap(),
            Some(other_worktree.clone())
        );
        store
            .worktrees
            .delete_one(doc! {"_id": other_worktree.id.as_str()})
            .await
            .unwrap();
        store.create_worktree(admitted_worktree).await.unwrap();

        // Inject row drift beneath the public creation port, which correctly
        // refuses registration on Paused and Retired parents.
        let admitted_row = store
            .agents
            .find_one(doc! {"_id": admitted_agent.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let other_agent = agent(&parent, "agt_substitute", AgentStatus::Deleted);
        let other_row = crate::store::agents::agent_document(&other_agent).unwrap();
        store.agents.insert_one(other_row).await.unwrap();
        assert!(matches!(remove().await, Err(SandboxStoreError::Conflict)));
        store
            .agents
            .delete_one(doc! {"_id": admitted_agent.id.as_str()})
            .await
            .unwrap();
        assert!(matches!(remove().await, Err(SandboxStoreError::Conflict)));
        assert_eq!(
            store.get_agent(&other_agent.id).await.unwrap(),
            Some(other_agent.clone())
        );
        store
            .agents
            .delete_one(doc! {"_id": other_agent.id.as_str()})
            .await
            .unwrap();
        assert!(matches!(remove().await, Err(SandboxStoreError::Conflict)));
        let mut successor = target.clone();
        successor.id = WorkspaceId("wks_same_name_successor".into());
        // These parents are offline. Check the name reservation independently
        // of the separate parent guard on the public creation path.
        let successor_row = crate::store::workspaces::workspace_document(&successor).unwrap();
        let duplicate = store
            .workspaces
            .insert_one(&successor_row)
            .await
            .unwrap_err();
        assert!(matches!(
            duplicate.kind.as_ref(),
            ErrorKind::Write(WriteFailure::WriteError(error))
                if error.code == 11000 && error.message.contains("workspaces_sandbox_name_live")
        ));
        assert_eq!(
            store.get_workspace(&target.id).await.unwrap(),
            Some(removing)
        );
        assert!(store.get_workspace(&successor.id).await.unwrap().is_none());
        assert!(store
            .sandboxes
            .find_one(doc! {"_id": id})
            .await
            .unwrap()
            .unwrap()
            .get("pending_dir_tombstones")
            .is_none());

        store.agents.insert_one(admitted_row).await.unwrap();
        let receipt = remove().await.unwrap();
        assert_eq!(receipt.status, WorkspaceStatus::Removed);
        store.workspaces.insert_one(successor_row).await.unwrap();
        assert_eq!(remove().await.unwrap(), receipt);
        assert_eq!(
            store.get_workspace(&successor.id).await.unwrap(),
            Some(successor)
        );
        let current = store
            .sandboxes
            .find_one(doc! {"_id": id})
            .await
            .unwrap()
            .unwrap();
        if status == SandboxStatus::Paused {
            let tombstones = current.get_array("pending_dir_tombstones").unwrap();
            let ids = tombstones
                .iter()
                .map(|entry| {
                    entry
                        .as_document()
                        .unwrap()
                        .get_str("incarnation_id")
                        .unwrap()
                })
                .collect::<Vec<_>>();
            assert_eq!(ids, ["agt_admitted", target.id.as_str()]);
        } else {
            assert!(current.get("pending_dir_tombstones").is_none());
        }
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn workspace_renewal_binds_both_leases_to_the_claimed_operation() {
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::lifecycle::ActiveOpLease;
    use layer2_core::sandbox::store::{
        WorkspaceAdmission, WorkspaceAdmissionKind, WorkspaceWorkerStore,
    };
    use mongodb::bson::{doc, Bson, DateTime, Document};
    use std::time::{Duration, SystemTime};

    let (client, name, store) = database("workspace_operation_renewal").await;
    let parent = sandbox(
        "sbx_operation_renewal",
        "owner",
        "renewal",
        SandboxStatus::Active,
        "fixture-image",
    );
    store.create_sandbox(parent.clone()).await.unwrap();
    let shard = layer2_core::sandbox_shard_id(parent.id.as_str());
    store
        .sandboxes
        .update_one(
            doc! {"_id": parent.id.as_str()},
            doc! {"$set": {"shard_id": i32::from(shard)}},
        )
        .await
        .unwrap();
    let mut proposed = workspace(&parent);
    proposed.status = WorkspaceStatus::Preparing;
    proposed.ready_at = None;
    proposed.resolved_commit = None;
    proposed.work.reset_schedule(NOW.into());
    store
        .admit_workspace(WorkspaceAdmission {
            binding: None,
            workspace: proposed.clone(),
            kind: WorkspaceAdmissionKind::Manual,
            event_at: NOW.into(),
        })
        .await
        .unwrap();

    let at = |seconds| layer2_core::rfc3339_at(SystemTime::now() + Duration::from_secs(seconds));
    let id = doc! {"_id": proposed.id.as_str()};
    let read = || async {
        store
            .workspaces
            .find_one(id.clone())
            .await
            .unwrap()
            .unwrap()
    };
    let read_lease = |document: &Document| {
        mongodb::bson::deserialize_from_document::<ActiveOpLease>(
            document.get_document("op_lease").unwrap().clone(),
        )
        .unwrap()
    };
    let claim = async |holder, workspace_id: &WorkspaceId| {
        let scope = WorkScope {
            member_instance_id: holder,
            protocol: PROTOCOL_VERSION,
            buckets: &[shard],
            placement_revision: 1,
        };
        let page = store
            .due_workspace_work_in(&scope, &at(0), None, 10)
            .await
            .unwrap();
        let candidate = page
            .candidates
            .iter()
            .find(|row| &row.id.id == workspace_id)
            .expect("Workspace should be discoverable at canonical expiry");
        store
            .claim_workspace_work_in(&scope, candidate, at(0), at(15))
            .await
            .unwrap()
    };
    let renew = async |claimed: &Workspace| {
        store
            .renew_workspace_authority(claimed, &at(0), &at(15))
            .await
            .unwrap()
    };
    let wait_for_expiry = async |lease: &ActiveOpLease| {
        let until = DateTime::from_millis(lease.lease_until_ms).to_system_time();
        tokio::time::sleep(until.duration_since(SystemTime::now()).unwrap_or_default()).await;
    };
    let assert_expiry = |row: &Document, expires_at: &str, operation: &ActiveOpLease| {
        let millis = DateTime::parse_rfc3339_str(expires_at)
            .unwrap()
            .timestamp_millis();
        assert!(millis <= operation.lease_until_ms);
        assert!(operation.lease_until_ms - millis < 1_000);
        assert_eq!(row.get_str("work_lease_expires_at").unwrap(), expires_at);
        assert_eq!(
            row.get_document("record")
                .unwrap()
                .get_document("work")
                .unwrap()
                .get_document("lease")
                .unwrap()
                .get_str("expires_at")
                .unwrap(),
            expires_at,
        );
    };

    let admitted = read_lease(&read().await);
    let origin = admitted.originating_fence();
    let first = claim("departed", &proposed.id).await.unwrap();
    let first_row = read().await;
    let first_lease = read_lease(&first_row);
    assert!(first_lease.op_fence > admitted.op_fence);
    assert_eq!(first_lease.originating_fence(), origin);
    assert_expiry(
        &first_row,
        &first.work.lease.as_ref().unwrap().expires_at,
        &first_lease,
    );

    // The first holder disappears before its first heartbeat. Discovery and
    // takeover use the production claim writes and elapsed time alone.
    wait_for_expiry(&first_lease).await;
    let successor = claim("successor", &proposed.id).await.unwrap();
    let successor_row = read().await;
    let successor_lease = read_lease(&successor_row);
    assert!(successor_lease.op_fence > first_lease.op_fence);
    assert_eq!(successor_lease.originating_fence(), origin);
    assert_expiry(
        &successor_row,
        &successor.work.lease.as_ref().unwrap().expires_at,
        &successor_lease,
    );
    assert_eq!(renew(&first).await, None);

    let mut stale_revision = successor.clone();
    stale_revision.revision -= 1;
    assert_eq!(renew(&stale_revision).await, None);
    assert_eq!(read().await, successor_row);

    let grant = renew(&successor).await.unwrap();
    assert!(grant.valid_for <= ActiveOpLease::LEASE_DURATION);
    let renewed_row = read().await;
    let renewed_lease = read_lease(&renewed_row);
    assert_eq!(renewed_lease.originating_fence(), origin);
    assert_expiry(&renewed_row, &grant.expires_at, &renewed_lease);

    let active = renewed_row.get_document("op_lease").unwrap().clone();
    let binding = renewed_row
        .get_document("workspace_operation_claim")
        .unwrap()
        .clone();
    let fence = i64::try_from(renewed_lease.op_fence).unwrap();
    for (path, invalid) in [
        ("op_lease.lease_until_ms", Some(Bson::Int64(0))),
        (
            "op_lease.lease_until_ms",
            Some(Bson::String("9999-01-01".into())),
        ),
        (
            "op_lease.lease_until_ms",
            Some(Bson::DateTime(DateTime::from_millis(i64::MAX))),
        ),
        (
            "op_lease.deadline_at_ms",
            Some(Bson::String("9999-01-01".into())),
        ),
        ("op_lease.op_fence", Some(Bson::Int64(fence + 1))),
        ("op_lease.op_id", Some(Bson::String("replacement".into()))),
        (
            "op_lease.op_kind",
            Some(Bson::String("remove_workspace".into())),
        ),
        (
            "op_lease.phase",
            Some(Bson::String("fencing_rollback".into())),
        ),
        ("op_lease.admitted_fence", Some(Bson::Int64(fence))),
        ("op_lease.admitted_fence", None),
        ("op_lease.admitted_fence", Some(Bson::String("1".into()))),
        (
            "workspace_operation_claim.admitted_fence",
            Some(Bson::Int64(fence)),
        ),
        ("workspace_operation_claim.admitted_fence", None),
        ("workspace_operation_claim.admitted_fence", Some(Bson::Null)),
        ("workspace_operation_claim.originating_fence", None),
        (
            "workspace_operation_claim.originating_fence",
            Some(Bson::Double(origin as f64)),
        ),
        (
            "workspace_operation_claim.op_fence",
            Some(Bson::Double(fence as f64)),
        ),
        (
            "workspace_operation_claim.deadline_at_ms",
            Some(Bson::Double(renewed_lease.deadline_at_ms as f64)),
        ),
        ("workspace_operation_claim", None),
        ("op_lease", None),
    ] {
        let mutation = match invalid {
            Some(value) => doc! {"$set": {path: value}},
            None => doc! {"$unset": {path: ""}},
        };
        store
            .workspaces
            .update_one(id.clone(), mutation)
            .await
            .unwrap();
        let before = read().await;
        assert_eq!(renew(&successor).await, None, "{path}");
        assert_eq!(read().await, before, "{path} changed the work record");
        store
            .workspaces
            .update_one(
                id.clone(),
                doc! {"$set": {
                    "op_lease": &active, "workspace_operation_claim": &binding,
                }},
            )
            .await
            .unwrap();
    }

    store
        .workspaces
        .update_one(
            id.clone(),
            doc! {"$unset": {
                "op_lease.admitted_fence": "",
                "workspace_operation_claim.admitted_fence": "",
            }},
        )
        .await
        .unwrap();
    let before = read().await;
    assert_eq!(renew(&successor).await, None);
    assert_eq!(read().await, before);
    store
        .workspaces
        .update_one(
            id.clone(),
            doc! {"$set": {
                "op_lease": &active, "workspace_operation_claim": &binding,
            }},
        )
        .await
        .unwrap();

    wait_for_expiry(&renewed_lease).await;
    for malformed in [
        doc! {"$set": {"op_lease.admitted_fence": fence}},
        doc! {"$unset": {"op_lease.admitted_fence": ""}},
        doc! {"$set": {"op_lease.admitted_fence": "1"}},
        doc! {"$unset": {"workspace_operation_claim": ""}},
        doc! {"$set": {"workspace_operation_claim.originating_fence": fence}},
        doc! {"$set": {"workspace_operation_claim.originating_fence": 1.0}},
    ] {
        store
            .workspaces
            .update_one(id.clone(), malformed.clone())
            .await
            .unwrap();
        let before = read().await;
        for holder in ["successor", "third-member"] {
            assert!(
                claim(holder, &proposed.id).await.is_none(),
                "{holder}: {malformed:?}"
            );
            assert_eq!(read().await, before, "{holder}: {malformed:?}");
        }
        store
            .workspaces
            .update_one(
                id.clone(),
                doc! {"$set": {
                    "op_lease": &active, "workspace_operation_claim": &binding,
                }},
            )
            .await
            .unwrap();
    }
    let reacquired = claim("successor", &proposed.id).await.unwrap();
    let reacquired_row = read().await;
    let reacquired_lease = read_lease(&reacquired_row);
    assert!(reacquired_lease.op_fence > successor_lease.op_fence);
    assert_eq!(reacquired_lease.originating_fence(), origin);
    assert_expiry(
        &reacquired_row,
        &reacquired.work.lease.as_ref().unwrap().expires_at,
        &reacquired_lease,
    );
    assert_eq!(renew(&successor).await, None);
    assert!(renew(&reacquired).await.is_some());

    // A historical unclaimed row mints its first operation at acquisition.
    // A first operation has no separately stored admitted fence in either copy.
    let mut historical = proposed;
    historical.id = WorkspaceId("wks_historical_claim".into());
    historical.name = "historical-claim".into();
    historical.path = "/home/cma/historical-claim".into();
    store.create_workspace(historical.clone()).await.unwrap();
    let initial = claim("historical", &historical.id).await.unwrap();
    let row = store
        .workspaces
        .find_one(doc! {"_id": historical.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    for field in ["op_lease", "workspace_operation_claim"] {
        assert!(!row
            .get_document(field)
            .unwrap()
            .contains_key("admitted_fence"));
    }
    assert!(renew(&initial).await.is_some());
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn workspace_effect_custody_refuses_changed_create_and_remove_bindings() {
    use layer2_core::sandbox::store::{
        WorkspaceAdmission, WorkspaceAdmissionKind, WorkspaceWorkerStore,
    };
    use layer2_core::sandbox::SandboxCredentialAuthority;
    use mongodb::bson::doc;
    use std::time::{Duration, SystemTime};

    let (client, name, store) = database("workspace_effect_binding").await;
    for removing in [false, true] {
        let id = format!("sbx_effect_binding_{removing}");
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
        let shard = layer2_core::sandbox_shard_id(parent.id.as_str());
        store
            .sandboxes
            .update_one(
                doc! {"_id": parent.id.as_str()},
                doc! {"$set": {"shard_id": i32::from(shard)}},
            )
            .await
            .unwrap();
        let mut target = workspace(&parent);
        target.id = WorkspaceId(format!("wks_effect_binding_{removing}"));
        let now = SystemTime::now();
        let at = layer2_core::rfc3339_at(now);
        if removing {
            store.create_workspace(target.clone()).await.unwrap();
            store
                .begin_workspace_removal(&target.id, &target.owner, at.clone())
                .await
                .unwrap();
        } else {
            target.status = WorkspaceStatus::Preparing;
            target.ready_at = None;
            target.resolved_commit = None;
            target.work.reset_schedule(at.clone());
            store
                .admit_workspace(WorkspaceAdmission {
                    binding: None,
                    workspace: target.clone(),
                    kind: WorkspaceAdmissionKind::Manual,
                    event_at: at.clone(),
                })
                .await
                .unwrap();
        }
        let held = store
            .claim_workspace_work(
                &target.id,
                "holder",
                at,
                layer2_core::rfc3339_at(now + Duration::from_secs(15)),
            )
            .await
            .unwrap()
            .unwrap();
        let parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
        let (lease, _) = store.workspace_operation(&held).await.unwrap();
        let key = doc! {"_id": held.id.as_str()};
        let row = store
            .workspaces
            .find_one(key.clone())
            .await
            .unwrap()
            .unwrap();
        let active = row.get_document("op_lease").unwrap();
        let binding = row.get_document("workspace_operation_claim").unwrap();
        let opposite = if removing {
            "create_workspace"
        } else {
            "remove_workspace"
        };
        for mutation in [
            doc! {"$set": {"op_lease.op_id": "replacement"}},
            doc! {"$set": {"workspace_operation_claim.op_id": "replacement"}},
            doc! {"$set": {"op_lease.op_kind": opposite}},
            doc! {"$set": {"op_lease.phase": "fencing_rollback"}},
            doc! {"$set": {"op_lease.deadline_at_ms": lease.deadline_at_ms + 1}},
            doc! {"$set": {"workspace_operation_claim.work_fence": 200_i64}},
        ] {
            store
                .workspaces
                .update_one(key.clone(), mutation.clone())
                .await
                .unwrap();
            assert!(
                matches!(
                    store.workspace_operation(&held).await,
                    Err(SandboxStoreError::Conflict)
                ),
                "{removing}: {mutation:?}"
            );
            assert!(
                matches!(
                    store
                        .pin_workspace_effect_target(&held, &lease, &parent, &[])
                        .await,
                    Err(SandboxStoreError::Conflict)
                ),
                "{removing}: {mutation:?}"
            );
            let refused = store
                .workspaces
                .find_one(key.clone())
                .await
                .unwrap()
                .unwrap();
            assert!(!refused.contains_key("workspace_effect_target"));
            store
                .workspaces
                .update_one(
                    key.clone(),
                    doc! {"$set": {
                        "op_lease": active, "workspace_operation_claim": binding,
                    }},
                )
                .await
                .unwrap();
        }
        store
            .pin_workspace_effect_target(&held, &lease, &parent, &[])
            .await
            .unwrap();
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_workspace_retired_replay_requires_its_own_removal_operation() {
    use layer2_core::sandbox::lifecycle::ActiveOpLease;
    use mongodb::bson::doc;

    for form in ["original", "takeover", "successor"] {
        let (client, name, store) = database("retired_workspace_removal_operation").await;
        let mut parent = sandbox(
            "sbx_retired_operation",
            "owner",
            "retired-operation",
            SandboxStatus::Active,
            "fixture-image",
        );
        store.create_sandbox(parent.clone()).await.unwrap();
        let workspace = workspace(&parent);
        store.create_workspace(workspace.clone()).await.unwrap();
        let remove = || store.begin_workspace_removal(&workspace.id, &workspace.owner, NOW.into());
        let removing = remove().await.unwrap();
        assert_eq!(removing.status, WorkspaceStatus::Removing);
        let filter = doc! {"_id": workspace.id.as_str()};
        let read = || async {
            store
                .workspaces
                .find_one(filter.clone())
                .await
                .unwrap()
                .unwrap()
        };
        let original: ActiveOpLease =
            mongodb::bson::deserialize_from_bson(read().await.get("op_lease").unwrap().clone())
                .unwrap();
        parent.status = SandboxStatus::Retired;
        parent.runtime = None;
        parent.retired_at = Some(NOW.into());
        parent.lifecycle.checkpoints.latest = None;
        let parent_fields = crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap();
        store
            .sandboxes
            .update_one(
                doc! {"_id": parent.id.as_str()},
                doc! {"$set": parent_fields},
            )
            .await
            .unwrap();
        store
            .workspaces
            .update_one(
                filter.clone(),
                doc! {"$set": {
                    "op_lease.op_id": format!("workspace:wks_foreign:remove:{}", removing.revision)
                }},
            )
            .await
            .unwrap();
        let before = read().await;
        assert_eq!(remove().await, Err(SandboxStoreError::Conflict));
        assert_eq!(read().await, before);
        assert!(store
            .sandbox_events(&parent.id, 0, 20)
            .await
            .unwrap()
            .is_empty());
        let valid = match form {
            "original" => original,
            "takeover" => original
                .take_over("worker".into(), original.lease_until_ms)
                .unwrap(),
            "successor" => {
                use cma_operation_runner::writer::{
                    plan_removal, ClaimRequest, LeasePlan, ObservedCustody, RemovalSnapshot,
                };
                let LeasePlan::Restart(successor) = plan_removal(
                    RemovalSnapshot {
                        workspace_status: removing.status,
                        lease: &original,
                        custody: ObservedCustody::Mongo {
                            binding_matches: None,
                            origin_key_present: false,
                        },
                        target_present: false,
                        valid_removal: removing.has_valid_removal_lease(&original),
                        successor_id: removing.removal_successor_id(&original),
                    },
                    ClaimRequest {
                        holder: "worker".into(),
                        now_ms: original.deadline_at_ms,
                    },
                ) else {
                    panic!("unpinned removal must restart at the deadline");
                };
                successor
            }
            _ => unreachable!(),
        };
        store
            .workspaces
            .update_one(
                filter,
                doc! {"$set": {
                    "op_lease": mongodb::bson::serialize_to_bson(&valid).unwrap()
                }},
            )
            .await
            .unwrap();
        let removed = remove().await.unwrap();
        assert_eq!(removed.status, WorkspaceStatus::Removed, "{form}");
        assert_eq!(remove().await, Ok(removed));
        assert_eq!(
            store.sandbox_events(&parent.id, 0, 20).await.unwrap().len(),
            1
        );
        client.database(&name).drop().await.unwrap();
    }
}
