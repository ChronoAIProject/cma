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
