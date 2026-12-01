use std::sync::Arc;
use std::time::{Duration, SystemTime};

use super::*;
use crate::sandbox::binding_lifecycle_test_support::{
    WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
};
use layer2_core::rfc3339_at;
use layer2_core::sandbox::{RuntimeBinding, SandboxCheckpointRef};
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
use layer3_adapter::{CheckpointReceipt, WriterState};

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
async fn c2_workspace_initialize_reply_loss() {
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::lifecycle::ActiveOpLease;
    use layer3_adapter::wire::v4::{InitializeWorkspaceReceipt, PublishedWorkspace};
    use layer3_adapter::wire::FencedReceipt;

    let (client, name) = database("workspace_initialize_reply_loss").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut parent = sandbox("sbx_initialize_replay");
    retain_test_home(&mut parent);
    parent.runtime = Some(RuntimeBinding {
        boot_id: Some("fixture-boot".into()),
        runtime_id: "fixture-runtime".into(),
        runtime_version: "fixture-image".into(),
        provision_generation: Some(1),
        bound_at: NOW.into(),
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
    let mut proposed = workspace(&parent, "wks_initialize_replay", "project");
    proposed.work.execution = Some(Default::default());
    let mut admission = workspace_admission(proposed.clone());
    let now = rfc3339_at(SystemTime::now());
    admission.event_at.clone_from(&now);
    store.admit_workspace(admission).await.unwrap();
    let parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let claim = |member: &'static str| {
        let store = &store;
        async move {
            let scope = WorkScope {
                member_instance_id: member,
                buckets: &[bucket],
                protocol: PROTOCOL_VERSION,
                placement_revision: 1,
            };
            let now = SystemTime::now();
            let at = rfc3339_at(now);
            let until = rfc3339_at(now + Duration::from_secs(15));
            let page = store
                .due_workspace_work_in(&scope, &at, None, 1)
                .await
                .unwrap();
            let claimed = store
                .claim_workspace_work_in(&scope, &page.candidates[0], at, until)
                .await
                .unwrap()
                .unwrap();
            let row = store
                .workspaces
                .find_one(doc! {"_id": claimed.id.as_str()})
                .await
                .unwrap()
                .unwrap();
            let lease =
                mongodb::bson::deserialize_from_bson::<ActiveOpLease>(row["op_lease"].clone())
                    .unwrap();
            (claimed, lease)
        }
    };
    let (original, original_lease) = claim("fixture-first").await;
    let first = WorkspaceWorker::initialize_request(&original, &parent, &original_lease).unwrap();
    let cached = InitializeWorkspaceReceipt {
        rt_op_id: first.request.rt_op_id.clone(),
        workspace: PublishedWorkspace {
            workspace_id: original.id.to_string(),
            name: original.name.clone(),
            path: original.path.clone(),
            resolved_commit: "c".repeat(40),
            source_commit: None,
        },
        setup_commands: vec![],
    };
    assert_eq!(
        store
            .get_workspace(&proposed.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorkspaceStatus::Preparing
    );

    // Simulate the original worker disappearing after the runtime cached the
    // receipt. Advance both persisted lease clocks without sleeping.
    store
        .workspaces
        .update_one(
            doc! {"_id": original.id.as_str()},
            doc! {"$set": {
                "op_lease.lease_until_ms": 0_i64, "work_lease_expires_at": NOW,
                "record.work.lease.expires_at": NOW,
            }},
        )
        .await
        .unwrap();
    let (successor, successor_lease) = claim("fixture-second").await;
    let retry = WorkspaceWorker::initialize_request(&successor, &parent, &successor_lease).unwrap();
    assert_eq!(retry.request, first.request);
    assert_eq!(retry.provenance, first.provenance);
    assert!(retry.authority_fence > first.authority_fence);
    assert_eq!(
        successor_lease.deadline_at_ms,
        original_lease.deadline_at_ms
    );

    let stale = WorkspaceWorker::initialized_workspace(
        original.clone(),
        &first,
        FencedReceipt::new(first.authority_fence, cached.clone()),
    )
    .unwrap();
    assert_eq!(
        store
            .publish_workspace_initialization(
                &original,
                &parent,
                &original_lease,
                stale,
                &rfc3339_at(SystemTime::now())
            )
            .await,
        Err(SandboxStoreError::Conflict)
    );
    let initialized = WorkspaceWorker::initialized_workspace(
        successor.clone(),
        &retry,
        FencedReceipt::new(retry.authority_fence, cached),
    )
    .unwrap();
    let ready = store
        .publish_workspace_initialization(
            &successor,
            &parent,
            &successor_lease,
            initialized,
            &rfc3339_at(SystemTime::now()),
        )
        .await
        .unwrap();
    assert_eq!(ready.status, WorkspaceStatus::Ready);
    assert_eq!(ready.resolved_commit, Some("c".repeat(40)));
    assert_eq!(store.get_workspace(&ready.id).await.unwrap(), Some(ready));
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
async fn c2_workspace_paused_delete_cascades_without_runtime() {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    let (client, name) = database("workspace_paused_cascade").await;
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let mut parent = sandbox("sbx_paused_cascade");
    parent.status = SandboxStatus::Paused;
    parent.work.schedule(SandboxWorkStep::None, NOW.into());
    parent.lifecycle.checkpoints.latest = Some(checkpoint(1));
    parent.lifecycle.checkpoint_epoch_high_water = 1;
    retain_test_home(&mut parent);
    store.create_sandbox(parent.clone()).await.unwrap();
    let pause = ActiveOpLease::successor(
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
            doc! {"$set": {"op_lease": mongodb::bson::serialize_to_bson(&pause).unwrap()}},
        )
        .await
        .unwrap();
    let removed = ready_workspace(&parent, "wks_atomic", "project");
    let sibling = ready_workspace(&parent, "wks_cascade_sibling", "sibling");
    let (worktree, agent) = worktree_and_agent(&parent.id);
    store.create_workspace(removed.clone()).await.unwrap();
    store.create_workspace(sibling.clone()).await.unwrap();
    store.create_worktree(worktree.clone()).await.unwrap();
    store.create_agent(agent.clone()).await.unwrap();

    let (adapter, backend) = CodexAdapter::in_memory(CodexSandboxSpec::default());
    let receipt = store
        .begin_workspace_removal(&removed.id, &removed.owner, NOW.into())
        .await
        .unwrap();
    assert_eq!(receipt.status, WorkspaceStatus::Removed);
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap().unwrap().status,
        AgentStatus::Deleted
    );
    assert_eq!(
        store
            .get_worktree(&worktree.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorktreeStatus::Removed
    );
    assert_eq!(
        store.get_workspace(&sibling.id).await.unwrap(),
        Some(sibling)
    );
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap().unwrap().status,
        SandboxStatus::Paused
    );
    let worker = WorkspaceWorker::new(
        WorkspaceWorkerDependencies {
            store: store.clone(),
            adapter: Arc::new(adapter),
        },
        WorkspaceWorkerConfig::new("fixture-paused-worker", "test"),
    );
    assert!(!worker
        .run_one(&removed.id, SystemTime::now())
        .await
        .unwrap());
    assert!(backend.requests().await.is_empty());
    assert_eq!(
        store
            .begin_workspace_removal(&removed.id, &removed.owner, NOW.into())
            .await
            .unwrap(),
        receipt
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn c2_workspace_mid_remove_recreate_survives_tombstone() {
    use crate::store::workspace_removal::TombstoneParent;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use mongodb::bson::serialize_to_bson;

    let (client, name) = database("paused_removal_worker").await;
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let (adapter, backend) = CodexAdapter::in_memory(CodexSandboxSpec::default());
    let mut parent = sandbox("sbx_mongo_paused_removal");
    retain_test_home(&mut parent);
    parent.runtime = Some(RuntimeBinding {
        boot_id: Some("fixture-original-boot".into()),
        runtime_id: "fixture-original-runtime".into(),
        runtime_version: "fixture-image".into(),
        provision_generation: Some(1),
        bound_at: NOW.into(),
    });
    parent.lifecycle.checkpoints.latest = Some(checkpoint(1));
    parent.lifecycle.checkpoint_epoch_high_water = 1;
    store.create_sandbox(parent.clone()).await.unwrap();

    let original = ready_workspace(&parent, "wks_mongo_alpha", "alpha");
    let sibling = ready_workspace(&parent, "wks_mongo_sibling", "sibling");
    store.create_workspace(original.clone()).await.unwrap();
    store.create_workspace(sibling.clone()).await.unwrap();
    let now = SystemTime::now();
    let at = rfc3339_at(now);
    let removing = store
        .begin_workspace_removal(&original.id, &original.owner, at.clone())
        .await
        .unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    let replacement = workspace(&parent, "wks_mongo_alpha_recreated", "alpha");
    assert_eq!(
        store
            .admit_workspace(workspace_admission(replacement.clone()))
            .await,
        Err(SandboxStoreError::WorkspaceNameConflict)
    );

    let mut paused = parent.clone();
    paused.status = SandboxStatus::Paused;
    paused.runtime = None;
    paused.work = SandboxWorkState::new(SandboxWorkStep::None, at.clone());
    paused.revision += 1;
    store
        .save_sandbox(parent.revision, paused.clone())
        .await
        .unwrap();
    let pause = ActiveOpLease::successor(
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
            doc! {"$set": {"op_lease": serialize_to_bson(&pause).unwrap()}},
        )
        .await
        .unwrap();

    let worker = WorkspaceWorker::new(
        WorkspaceWorkerDependencies {
            store: store.clone(),
            adapter: Arc::new(adapter),
        },
        WorkspaceWorkerConfig::new("fixture-remove-worker", "test"),
    );
    assert!(worker.run_one(&original.id, now).await.unwrap());
    let removed = store.get_workspace(&original.id).await.unwrap().unwrap();
    assert_eq!(removed.status, WorkspaceStatus::Removed);
    assert!(removed.failed.is_none());
    assert!(removed.work.lease.is_none());
    assert_eq!(removed.removed_at.as_deref(), Some(at.as_str()));
    assert_eq!(
        store.get_workspace(&sibling.id).await.unwrap(),
        Some(sibling)
    );
    assert!(!worker.run_one(&original.id, now).await.unwrap());
    assert!(backend.requests().await.is_empty());

    // Retain the original directory identity through same-name admission.
    let recreated_at = rfc3339_at(now + Duration::from_millis(10));
    let mut admission = workspace_admission(replacement.clone());
    admission.event_at = recreated_at;
    assert_eq!(
        store.admit_workspace(admission).await.unwrap(),
        WorkspaceAdmissionResult::Created(replacement.clone())
    );
    assert_eq!(
        store
            .begin_workspace_removal(&original.id, &original.owner, at)
            .await
            .unwrap(),
        removed
    );
    assert_eq!(
        store.get_workspace(&replacement.id).await.unwrap(),
        Some(replacement.clone())
    );

    let current = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let authority = TombstoneParent {
        sandbox: &current,
        op_fence: pause.op_fence,
    };
    let mut tx = client.start_session().await.unwrap();
    start_transaction(&mut tx).await.unwrap();
    let pending = store
        .read_dir_tombstones(&mut tx, &authority)
        .await
        .ok()
        .unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].incarnation_id, original.id.as_str());
    assert_eq!(pending[0].path, replacement.path);
    tx.commit_transaction().await.unwrap();
    let events = store.sandbox_events(&parent.id, 0, 50).await.unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(&event.kind,
                SandboxEventKind::WorkspaceRemoved { workspace_id } if workspace_id == &original.id
            ))
            .count(),
        1
    );
    client.database(&name).drop().await.unwrap();
}
