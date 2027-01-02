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

mod admission_replay;
mod channel_route;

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

pub(super) fn retain_test_home(parent: &mut Sandbox) {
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
async fn memory_worker_initialization_replays_lost_reply_and_settles_discard() {
    use layer2_core::sandbox::store::InMemorySandboxStore;

    let store = Arc::new(InMemorySandboxStore::default());
    let now = SystemTime::now();
    let mut parent = sandbox("sbx_memory_initialize_replay");
    retain_test_home(&mut parent);
    parent.runtime = Some(RuntimeBinding {
        boot_id: Some("a".repeat(32)),
        runtime_id: "fixture-runtime".into(),
        runtime_version: "fixture-image".into(),
        provision_generation: Some(1),
        bound_at: NOW.into(),
    });
    store.create_sandbox(parent.clone()).await.unwrap();

    let mut proposed = workspace(&parent, "wks_memory_initialize_replay", "project");
    proposed.work.execution = Some(Default::default());
    let mut admission = workspace_admission(proposed.clone());
    admission.event_at = rfc3339_at(now);
    store.admit_workspace(admission).await.unwrap();
    let parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let (worker, requests) = WorkspaceWorker::initialize_reply_loss_fixture(store.clone(), &parent);

    // The in-memory claim clock uses the caller's whole-second timestamp.
    let first = now + Duration::from_secs(1);
    assert!(worker.run_one(&proposed.id, first).await.unwrap());
    let pending = store.get_workspace(&proposed.id).await.unwrap().unwrap();
    assert_eq!(pending.status, WorkspaceStatus::Preparing);
    assert_eq!(pending.work.attempts, 1);
    assert!(pending.resolved_commit.is_none());

    let after_expiry = first + Duration::from_secs(6);
    assert!(worker.run_one(&proposed.id, after_expiry).await.unwrap());
    let ready = store.get_workspace(&proposed.id).await.unwrap().unwrap();
    assert_eq!(ready.status, WorkspaceStatus::Ready);
    assert_eq!(ready.resolved_commit, Some("c".repeat(40)));
    assert!(!worker.run_one(&proposed.id, after_expiry).await.unwrap());
    {
        let calls = requests.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[1].request, calls[0].request);
        assert_eq!(calls[1].provenance, calls[0].provenance);
        assert!(calls[1].authority_fence > calls[0].authority_fence);
    }

    let mut discarded = workspace(&parent, "wks_memory_discarded", "discarded");
    discarded.work.execution = Some(Default::default());
    let mut admission = workspace_admission(discarded.clone());
    admission.event_at = rfc3339_at(now);
    store.admit_workspace(admission).await.unwrap();
    assert!(worker.run_one(&discarded.id, after_expiry).await.unwrap());
    let failed = store.get_workspace(&discarded.id).await.unwrap().unwrap();
    assert_eq!(failed.status, WorkspaceStatus::Failed);
    assert!(failed.removed_at.is_none());
    assert!(!worker.run_one(&discarded.id, after_expiry).await.unwrap());
    assert_eq!(requests.lock().unwrap().len(), 3);
    assert_eq!(
        store.get_workspace(&proposed.id).await.unwrap(),
        Some(ready)
    );

    let events = store.sandbox_events(&parent.id, 0, 50).await.unwrap();
    assert_eq!(events.iter().filter(|event| matches!(&event.kind,
        SandboxEventKind::WorkspaceReady { workspace_id, .. } if workspace_id == &proposed.id
    )).count(), 1);
    assert_eq!(events.iter().filter(|event| matches!(&event.kind,
        SandboxEventKind::WorkspaceFailed { workspace_id, .. } if workspace_id == &discarded.id
    )).count(), 1);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn c2_workspace_initialize_reply_loss() {
    use futures_util::FutureExt as _;
    let (client, name) = database("workspace_initialize_reply_loss").await;
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let mut parent = sandbox("sbx_initialize_replay");
    retain_test_home(&mut parent);
    parent.runtime = Some(RuntimeBinding {
        boot_id: Some("a".repeat(32)),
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
    admission.event_at = rfc3339_at(SystemTime::now());
    store.admit_workspace(admission).await.unwrap();
    let parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let (worker, replacement, requests) =
        WorkspaceWorker::initialize_reply_loss_takeover_fixture(store.clone(), &parent);
    let mut agent_admitted = Box::pin(store.agent_admitted.notified());
    let mut parent_ready = Box::pin(store.agent_parent_ready.notified());
    let mut access_admitted = Box::pin(store.access_admitted.notified());
    assert!(!agent_admitted.as_mut().enable());
    assert!(!parent_ready.as_mut().enable());
    assert!(!access_admitted.as_mut().enable());

    assert!(worker
        .run_one(&proposed.id, SystemTime::now())
        .await
        .unwrap());
    let pending = store.get_workspace(&proposed.id).await.unwrap().unwrap();
    assert_eq!(pending.status, WorkspaceStatus::Preparing);
    assert_eq!(pending.work.attempts, 1);
    assert!(agent_admitted.as_mut().now_or_never().is_none());
    assert!(parent_ready.as_mut().now_or_never().is_none());
    assert!(access_admitted.as_mut().now_or_never().is_none());
    let read_lease = || async {
        let row = store
            .workspaces
            .find_one(doc! {"_id": proposed.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        row.get_document("op_lease").unwrap().clone()
    };
    let original_lease = read_lease().await;
    assert_eq!(
        original_lease.get_str("owner_member").unwrap(),
        "fixture-workspace-incumbent"
    );
    let pinned = store
        .workspaces
        .find_one(doc! {"_id": proposed.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(pinned.get_document("workspace_effect_target").is_ok());
    let too_early = replacement.run_one(&proposed.id, SystemTime::now()).await;
    assert!(
        matches!(too_early, Ok(false) | Err(SandboxStoreError::Conflict)),
        "{too_early:?}"
    );
    assert_eq!(requests.lock().unwrap().len(), 1);
    assert_eq!(read_lease().await, original_lease);
    let expire_claim = || async {
        let update = doc! {
            "$set": {"op_lease.lease_until_ms": 0_i64, "work_lease_expires_at": Bson::Null},
            "$unset": {"record.work.lease": ""},
        };
        store
            .workspaces
            .update_one(doc! {"_id": proposed.id.as_str()}, update)
            .await
            .unwrap();
    };
    let replace_parent = |sandbox: &Sandbox| {
        let record = cma_am_mongo_primitives::record_bson(sandbox).unwrap();
        let generation = i64::try_from(sandbox.lifecycle.runtime_generation_high_water).unwrap();
        let store = &store;
        let id = &parent.id;
        async move {
            store
                .sandboxes
                .update_one(
                    doc! {"_id": id.as_str()},
                    doc! {"$set": {"record": record, "runtime_generation": generation}},
                )
                .await
                .unwrap();
        }
    };
    // Each new runtime passes inspection on its own. The durable Workspace
    // pin must prevent it from receiving the original initialization.
    for changed in WorkspaceWorker::initialization_displacement_cases(&parent) {
        replace_parent(&changed).await;
        expire_claim().await;
        let (other, calls) =
            WorkspaceWorker::initialize_reply_loss_fixture(store.clone(), &changed);
        assert!(matches!(
            other.run_one(&proposed.id, SystemTime::now()).await,
            Err(SandboxStoreError::Conflict)
        ));
        assert!(calls.lock().unwrap().is_empty());
    }
    replace_parent(&parent).await;
    expire_claim().await;

    assert!(replacement
        .run_one(&proposed.id, SystemTime::now())
        .await
        .unwrap());
    let ready = store.get_workspace(&proposed.id).await.unwrap().unwrap();
    assert_eq!(ready.status, WorkspaceStatus::Ready);
    assert_eq!(ready.resolved_commit, Some("c".repeat(40)));
    assert!(agent_admitted.as_mut().now_or_never().is_some());
    assert!(parent_ready.as_mut().now_or_never().is_some());
    assert!(access_admitted.as_mut().now_or_never().is_some());
    let successor_lease = read_lease().await;
    assert_eq!(
        successor_lease.get_str("owner_member").unwrap(),
        "fixture-workspace-successor"
    );
    assert_eq!(original_lease["op_id"], successor_lease["op_id"]);
    assert!(
        successor_lease.get_i64("op_fence").unwrap() > original_lease.get_i64("op_fence").unwrap()
    );
    assert_eq!(
        original_lease["deadline_at_ms"],
        successor_lease["deadline_at_ms"]
    );
    let requests = requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].request, requests[1].request);
    assert_eq!(requests[0].provenance, requests[1].provenance);
    assert!(requests[1].authority_fence > requests[0].authority_fence);
    let events = store.sandbox_events(&parent.id, 0, 50).await.unwrap();
    assert_eq!(events.iter().filter(|event| matches!(&event.kind,
        SandboxEventKind::WorkspaceReady { workspace_id, .. } if workspace_id == &proposed.id
    )).count(), 1);

    let mut discarded = workspace(&parent, "wks_discarded", "discarded");
    discarded.work.execution = Some(Default::default());
    let mut admission = workspace_admission(discarded.clone());
    admission.event_at = rfc3339_at(SystemTime::now());
    store.admit_workspace(admission).await.unwrap();
    assert!(worker
        .run_one(&discarded.id, SystemTime::now())
        .await
        .unwrap());
    let failed = store.get_workspace(&discarded.id).await.unwrap().unwrap();
    assert_eq!(failed.status, WorkspaceStatus::Failed);
    assert!(failed.removed_at.is_none());
    assert!(!worker
        .run_one(&discarded.id, SystemTime::now())
        .await
        .unwrap());
    let successor = workspace(&parent, "wks_discarded_successor", "discarded");
    let mut admission = workspace_admission(successor.clone());
    admission.event_at = rfc3339_at(SystemTime::now());
    store.admit_workspace(admission).await.unwrap();
    assert_eq!(
        store
            .get_workspace(&successor.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorkspaceStatus::Preparing,
    );
    let events = store.sandbox_events(&parent.id, 0, 50).await.unwrap();
    assert_eq!(events.iter().filter(|event| matches!(&event.kind,
        SandboxEventKind::WorkspaceFailed { workspace_id, .. } if workspace_id == &discarded.id
    )).count(), 1);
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
            parent.work = SandboxWorkState::settled(NOW.into());
            parent.lifecycle.checkpoints.latest = Some(checkpoint(1));
            parent.lifecycle.checkpoint_epoch_high_water = 1;
            store.create_sandbox(parent.clone()).await.unwrap();
        } else {
            use crate::store::agent_log_segments::transaction_scope::TransactionScope;
            use crate::store::sandbox_controls::atomic_pause_revive::{
                RetainedPause, RetainedPauseCause,
            };
            use crate::store::sandbox_mongo::{commit_transaction, CommitOutcome};
            use crate::store::sandbox_mongo_integration_tests::released_runtime_revival_tests::retained_sandbox;
            use crate::store::sandbox_transactions::ApplyError;
            use layer2_core::sandbox::lifecycle::MajorOpKind;

            parent = retained_sandbox(parent.id.as_str());
            parent.name = format!("refuse-{suffix}");
            store.create_sandbox(parent.clone()).await.unwrap();
            let mut session = store.client.start_session().await.unwrap();
            let scope = TransactionScope::start(&mut session).await.unwrap();
            let (session, pausing, lease) = match store
                .stage_retained_pause_with_agents(
                    scope,
                    &parent,
                    RetainedPause {
                        operation_id: "removal-pause",
                        owner_member: "fixture-member",
                        owner_epoch: 1,
                        at: NOW,
                        cause: RetainedPauseCause::Manual,
                        notice: None,
                    },
                )
                .await
            {
                Ok(staged) => staged,
                Err(ApplyError::Domain(error)) => {
                    panic!("Pause fixture admission refused: {error}")
                }
                Err(ApplyError::Driver(error)) => panic!("Pause fixture admission failed: {error}"),
            };
            assert!(matches!(
                commit_transaction(session).await,
                CommitOutcome::Committed
            ));
            parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
            assert_eq!(parent, pausing);
            assert_eq!(parent.status, SandboxStatus::Pausing);
            assert_eq!(lease.op_kind, MajorOpKind::PauseSandbox);
            assert_eq!(parent.operation_lease(), Some(&lease));
        }

        let target = ready_workspace(&parent, &format!("wks_target_{suffix}"), "alpha");
        let sibling = ready_workspace(&parent, &format!("wks_sibling_{suffix}"), "beta");
        store.create_workspace(target.clone()).await.unwrap();
        store.create_workspace(sibling.clone()).await.unwrap();

        assert_eq!(
            store
                .begin_workspace_removal(&target.id, &target.owner, NOW.into())
                .await,
            Err(if status == SandboxStatus::Paused {
                SandboxStoreError::WorkspaceRemovalSandboxPaused
            } else {
                SandboxStoreError::SandboxNotReady
            })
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
async fn removal_write_requires_the_live_workspace_fence_on_its_session() {
    use cma_core_store::{
        workspace_admission_retry::ApplyError,
        workspace_operation_custody::SettlementPort,
        workspaces::{workspace_document, workspace_replacement_fields},
    };
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use mongodb::error::{ErrorKind, WriteFailure};

    let (client, name) = database("workspace_removal_write").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let parent = sandbox("sbx_removal_write");
    store.create_sandbox(parent.clone()).await.unwrap();

    let mut target = ready_workspace(&parent, "wks_removal_write", "removing");
    target
        .transition(WorkspaceStatus::Removing, NOW.into(), None)
        .unwrap();
    target.work.reset_schedule(NOW.into());
    let other = ready_workspace(&parent, "wks_removal_ready", "ready");
    let lease = ActiveOpLease::successor(
        None,
        "fixture-remove".into(),
        MajorOpKind::RemoveWorkspace,
        "fixture-member".into(),
        0,
    )
    .unwrap();
    let encoded_lease = mongodb::bson::serialize_to_bson(&lease).unwrap();
    let mut before = workspace_document(&target).unwrap();
    let mut other_before = workspace_document(&other).unwrap();
    before.insert("op_lease", encoded_lease.clone());
    other_before.insert("op_lease", encoded_lease);
    let target_filter = doc! {"_id": target.id.as_str()};
    let other_filter = doc! {"_id": other.id.as_str()};
    store
        .workspaces
        .insert_many([before.clone(), other_before.clone()])
        .await
        .unwrap();

    target.work.reset_schedule(NOW.into());
    target
        .transition(WorkspaceStatus::Removed, NOW.into(), None)
        .unwrap();
    let fields = workspace_replacement_fields(&target).unwrap();
    let mut session = client.start_session().await.unwrap();
    session.start_transaction().await.unwrap();

    for (id, fence) in [
        (target.id.as_str(), lease.op_fence + 1),
        (other.id.as_str(), lease.op_fence),
        ("wks_removal_missing", lease.op_fence),
    ] {
        let result = store
            .write_removed(&mut session, id, fence, fields.clone())
            .await;
        assert!(
            matches!(result, Err(ApplyError::Domain(SandboxStoreError::Conflict))),
            "{id} at fence {fence}"
        );
    }

    let out_of_range = store
        .write_removed(&mut session, target.id.as_str(), u64::MAX, fields.clone())
        .await;
    assert!(matches!(
        out_of_range,
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(detail)))
            if detail == "op_fence exceeds the BSON integer range"
    ));

    assert!(
        store
            .write_removed(
                &mut session,
                target.id.as_str(),
                lease.op_fence,
                fields.clone()
            )
            .await
            .is_ok()
    );
    let written = store
        .workspaces
        .find_one(target_filter.clone())
        .session(&mut session)
        .await
        .unwrap()
        .unwrap();
    let mut expected = before.clone();
    expected.extend(fields);
    assert_eq!(written, expected);
    let untouched = store
        .workspaces
        .find_one(other_filter)
        .session(&mut session)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(untouched, other_before);
    session.abort_transaction().await.unwrap();
    assert_eq!(
        store
            .workspaces
            .find_one(target_filter.clone())
            .await
            .unwrap(),
        Some(before.clone())
    );

    // MongoDB reports ImmutableField (66) when an update changes the document's _id.
    const IMMUTABLE_FIELD: i32 = 66;
    let failed = store
        .write_removed(
            &mut session,
            target.id.as_str(),
            lease.op_fence,
            doc! {"_id": other.id.as_str()},
        )
        .await;
    assert!(matches!(
        failed,
        Err(ApplyError::Driver(error))
            if matches!(error.kind.as_ref(), ErrorKind::Write(WriteFailure::WriteError(write))
                if write.code == IMMUTABLE_FIELD)
    ));
    assert_eq!(
        store.workspaces.find_one(target_filter).await.unwrap(),
        Some(before)
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn c2_workspace_paused_delete_cascades_without_runtime() {
    use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::{record, request};
    use layer2_core::sandbox::agent_io::{AgentCommandStore, AgentResponseStatus};
    use layer2_core::sandbox::binding::{BindingState, BindingStore as _};
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::store::{
        AgentControlStore, AgentControlStoreError, AgentControlTarget, AgentDeleteRequest,
    };
    use mongodb::bson::Bson;
    let (client, name) = database("workspace_paused_cascade").await;
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let mut parent = sandbox("sbx_paused_cascade");
    parent.status = SandboxStatus::Paused;
    parent.work.settle(NOW.into());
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
    store
        .append_agent_log(
            &agent.id,
            NOW.into(),
            AgentLogKind::Created {
                workspace_id: removed.id.clone(),
                worktree_id: worktree.id.clone(),
            },
        )
        .await
        .unwrap();
    let (adapter, backend) = CodexAdapter::in_memory(CodexSandboxSpec::default());
    let now = SystemTime::now();
    let at = rfc3339_at(now);
    let parent_before = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let agent_before = store.get_agent(&agent.id).await.unwrap().unwrap();
    let mut reservation = request(&agent_before, &parent_before, "offline-workspace-removal");
    reservation.admitted_at = at.clone();
    reservation.queue_deadline = rfc3339_at(now + Duration::from_secs(120));
    let command = record(store.reserve_command(reservation).await.unwrap());
    assert_eq!(command.status, AgentResponseStatus::Queued);
    let command_id = &command.receipt.envelope.command_id;
    let database = client.database(&name);
    let binding = channel_route::seed(&store, &database, &agent, &at).await;
    let debts = database.collection::<Document>("outbox_debts");
    let route =
        doc! {"kind": "channel_unbind", "resource_kind": "agent", "resource_id": agent.id.as_str()};
    let history_before = store.agent_log(&agent.id, 0, 10).await.unwrap();
    let events_before = store.sandbox_events(&parent.id, 0, 100).await.unwrap();
    let filter = doc! {"_id": agent.id.as_str()};
    for workspace_name in [None, Some("wrong-workspace")] {
        if let Some(workspace_name) = workspace_name {
            store
                .agents
                .update_one(
                    filter.clone(),
                    doc! {"$set": {"startup_open_payload": {
                        "rt_op_id": "c".repeat(64),
                        "resources": {"agent_id": agent.id.as_str(), "worktree": {
                            "workspace": workspace_name, "name": &worktree.name,
                        }},
                    }}},
                )
                .await
                .unwrap();
        }
        assert_eq!(
            store
                .begin_workspace_removal(&removed.id, &removed.owner, at.clone())
                .await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(
            store.get_workspace(&removed.id).await.unwrap().as_ref(),
            Some(&removed)
        );
        assert_eq!(
            store.get_workspace(&sibling.id).await.unwrap().as_ref(),
            Some(&sibling)
        );
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap().as_ref(),
            Some(&agent_before)
        );
        assert_eq!(
            store.get_command(command_id).await.unwrap().as_ref(),
            Some(&command)
        );
        assert_eq!(
            store.get_worktree(&worktree.id).await.unwrap().as_ref(),
            Some(&worktree)
        );
        assert_eq!(
            store.get_sandbox(&parent.id).await.unwrap().as_ref(),
            Some(&parent_before)
        );
        assert_eq!(
            store.agent_log(&agent.id, 0, 10).await.unwrap(),
            history_before
        );
        assert_eq!(
            store.sandbox_events(&parent.id, 0, 100).await.unwrap(),
            events_before
        );
        assert_eq!(debts.count_documents(route.clone()).await.unwrap(), 0);
        assert_eq!(
            store.binding(&binding.binding_id).await.unwrap().as_ref(),
            Some(&binding)
        );
        assert!(backend.requests().await.is_empty());
    }

    // A materialized Worktree needs its original Open identity for offline purge.
    store
        .agents
        .update_one(
            filter,
            doc! {"$set": {"startup_open_payload": {
                "rt_op_id": "c".repeat(64),
                "resources": {"agent_id": agent.id.as_str(), "worktree": {
                    "workspace": &removed.name, "name": &worktree.name,
                }},
            }}},
        )
        .await
        .unwrap();

    let (mut unopened_tree, mut unopened) = worktree_and_agent(&parent.id);
    unopened.id = layer2_core::AgentId("agt_cascade_never_opened".into());
    unopened.creation_key = "cascade-never-opened".into();
    unopened_tree.id = layer2_core::WorktreeId("wkt_cascade_never_opened".into());
    unopened_tree.agent_id = Some(unopened.id.clone());
    unopened_tree.name = "wt-2".into();
    unopened_tree.path = format!("{}/.worktrees/{}", removed.path, unopened_tree.name);
    unopened_tree.branch = "cma/wt-2".into();
    unopened_tree.status = WorktreeStatus::Creating;
    unopened.worktree_id = unopened_tree.id.clone();
    store.create_worktree(unopened_tree.clone()).await.unwrap();
    store.create_agent(unopened.clone()).await.unwrap();
    store
        .append_agent_log(
            &unopened.id,
            at.clone(),
            AgentLogKind::Created {
                workspace_id: removed.id.clone(),
                worktree_id: unopened_tree.id.clone(),
            },
        )
        .await
        .unwrap();
    let mut startup_fields = Document::new();
    let startup =
        crate::store::agents::insert_startup_lease(&unopened, &mut startup_fields).unwrap();
    let unopened_filter = doc! {"_id": unopened.id.as_str()};
    let update = store
        .agents
        .update_one(unopened_filter.clone(), doc! {"$set": startup_fields})
        .await
        .unwrap();
    assert_eq!(update.matched_count, 1);

    let original_unopened = store
        .agents
        .find_one(unopened_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let original_unopened_history = store.agent_log(&unopened.id, 0, 10).await.unwrap();
    let sandbox_filter = doc! {"_id": parent.id.as_str()};
    let original_sandbox = store
        .sandboxes
        .find_one(sandbox_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let workspace_filter = doc! {"_id": removed.id.as_str()};
    let original_workspace = store
        .workspaces
        .find_one(workspace_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let removing_workspace = store.workspaces.find_one_and_update(
        workspace_filter.clone(),
        doc! {"$set": {"status": "removing", "record.status": "removing", "work_pending": true}},
    )
    .return_document(mongodb::options::ReturnDocument::After)
    .await.unwrap().unwrap();
    let current = store.get_agent(&unopened.id).await.unwrap().unwrap();
    let standalone = store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&current),
            requested_at: at.clone(),
        })
        .await;
    assert_eq!(
        standalone,
        Err(AgentControlStoreError::Unavailable(
            SandboxStoreError::Conflict.to_string()
        ))
    );
    assert_eq!(
        store
            .workspaces
            .find_one(workspace_filter.clone())
            .await
            .unwrap(),
        Some(removing_workspace)
    );
    assert_eq!(
        store
            .agents
            .find_one(unopened_filter.clone())
            .await
            .unwrap()
            .as_ref(),
        Some(&original_unopened)
    );
    assert_eq!(
        store.agent_log(&unopened.id, 0, 10).await.unwrap(),
        original_unopened_history
    );
    assert_eq!(
        store
            .sandboxes
            .find_one(sandbox_filter.clone())
            .await
            .unwrap()
            .as_ref(),
        Some(&original_sandbox)
    );
    assert!(backend.requests().await.is_empty());
    store
        .workspaces
        .replace_one(workspace_filter.clone(), original_workspace.clone())
        .await
        .unwrap();

    for (field, value) in [
        (
            "runtime_attachment",
            Bson::Document(doc! {"generation": 1_i64}),
        ),
        ("agent_startup_claim_revision", Bson::Int64(1)),
        ("startup_receiver_epoch", Bson::Int64(1)),
        ("startup_open_payload", Bson::Null),
        ("owner_stop_acknowledgement", Bson::Null),
    ] {
        let witness = Document::from_iter([(field.to_owned(), value)]);
        let contradictory = store
            .agents
            .find_one_and_update(unopened_filter.clone(), doc! {"$set": witness})
            .return_document(mongodb::options::ReturnDocument::After)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            store
                .begin_workspace_removal(&removed.id, &removed.owner, at.clone())
                .await,
            Err(SandboxStoreError::Conflict),
            "unexpected cascade result with {field}"
        );
        assert_eq!(
            store
                .agents
                .find_one(unopened_filter.clone())
                .await
                .unwrap(),
            Some(contradictory)
        );
        assert_eq!(
            store.agent_log(&unopened.id, 0, 10).await.unwrap(),
            original_unopened_history
        );
        assert_eq!(
            store
                .get_worktree(&unopened_tree.id)
                .await
                .unwrap()
                .as_ref(),
            Some(&unopened_tree)
        );
        assert_eq!(
            store
                .workspaces
                .find_one(workspace_filter.clone())
                .await
                .unwrap()
                .as_ref(),
            Some(&original_workspace)
        );
        assert_eq!(
            store.sandbox_events(&parent.id, 0, 100).await.unwrap(),
            events_before
        );
        assert_eq!(
            store
                .sandboxes
                .find_one(sandbox_filter.clone())
                .await
                .unwrap()
                .as_ref(),
            Some(&original_sandbox)
        );
        assert!(backend.requests().await.is_empty());
        store
            .agents
            .replace_one(unopened_filter.clone(), original_unopened.clone())
            .await
            .unwrap();
    }

    let receipt = store
        .begin_workspace_removal(&removed.id, &removed.owner, at.clone())
        .await
        .unwrap();
    assert_eq!(receipt.status, WorkspaceStatus::Removed);
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap().unwrap().status,
        AgentStatus::Deleted
    );
    assert_eq!(
        store.get_agent(&unopened.id).await.unwrap().unwrap().status,
        AgentStatus::Deleted
    );
    assert_eq!(
        store
            .get_worktree(&unopened_tree.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorktreeStatus::Removed
    );
    let unopened_row = store
        .agents
        .find_one(unopened_filter)
        .await
        .unwrap()
        .unwrap();
    let deleted_operation = unopened_row.get_document("op_lease").unwrap();
    assert_eq!(
        deleted_operation.get_str("op_kind").unwrap(),
        "delete_agent"
    );
    assert_eq!(
        deleted_operation.get_i64("op_fence").unwrap(),
        i64::try_from(startup.op_fence + 1).unwrap()
    );
    let unopened_history = store.agent_log(&unopened.id, 0, 10).await.unwrap();
    assert_eq!(unopened_history.len(), 2);
    assert!(matches!(
        unopened_history[0].kind,
        AgentLogKind::Created { .. }
    ));
    assert!(matches!(unopened_history[1].kind, AgentLogKind::Deleted));
    let history = store.agent_log(&agent.id, 0, 10).await.unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].seq, 1);
    assert!(matches!(history[0].kind, AgentLogKind::Created { .. }));
    assert_eq!(history[1].seq, 2);
    assert!(matches!(history[1].kind, AgentLogKind::Deleted));
    let interrupted = store.get_command(command_id).await.unwrap().unwrap();
    assert_eq!(interrupted.status, AgentResponseStatus::Cancelled);
    assert_eq!(interrupted.revision, command.revision + 1);
    let command_row = store
        .agent_commands
        .find_one(doc! {"_id": command_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let interruption = command_row.get_document("interruption").unwrap();
    assert_eq!(command_row.get_str("status").unwrap(), "interrupted");
    assert_eq!(interruption.get_i64("event_cursor").unwrap(), 1);
    let delete_row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let lease = delete_row.get_document("op_lease").unwrap();
    assert_eq!(
        interruption.get_str("op_id").unwrap(),
        lease.get_str("op_id").unwrap()
    );
    assert_eq!(
        interruption.get_i64("op_fence").unwrap(),
        lease.get_i64("op_fence").unwrap()
    );
    let obligation = debts.find_one(route.clone()).await.unwrap().unwrap();
    assert_eq!(
        obligation.get_str("op_id").unwrap(),
        lease.get_str("op_id").unwrap()
    );
    let targets = obligation
        .get_document("payload")
        .unwrap()
        .get_array("targets")
        .unwrap();
    assert_eq!(targets.len(), 1);
    let target = targets[0].as_document().unwrap();
    assert_eq!(target.get_str("binding_id").unwrap(), binding.binding_id);
    assert_eq!(
        target.get_str("channel_id").unwrap(),
        "offline-fixture-channel"
    );
    assert_eq!(target.get_i64("version").unwrap(), 7);
    let retired = store.binding(&binding.binding_id).await.unwrap().unwrap();
    assert_eq!(retired.state, BindingState::Retired);
    assert_eq!(retired.revision, binding.revision + 1);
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
            .begin_workspace_removal(&removed.id, &removed.owner, at)
            .await
            .unwrap(),
        receipt
    );
    assert_eq!(
        store.get_command(command_id).await.unwrap(),
        Some(interrupted)
    );
    assert_eq!(debts.count_documents(route.clone()).await.unwrap(), 1);
    assert_eq!(debts.find_one(route).await.unwrap(), Some(obligation));
    assert_eq!(
        store.binding(&binding.binding_id).await.unwrap(),
        Some(retired)
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn workspace_removal_requires_historical_deleted_agent_worktree() {
    let (client, name) = database("workspace_historical_delete").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let parent = sandbox("sbx_historical_delete");
    store.create_sandbox(parent.clone()).await.unwrap();
    let workspace = ready_workspace(&parent, "wks_atomic", "project");
    store.create_workspace(workspace.clone()).await.unwrap();
    let (mut worktree, mut agent) = worktree_and_agent(&parent.id);
    let at = rfc3339_at(SystemTime::now());
    agent.status = AgentStatus::Deleted;
    agent.deleted_at = Some(at.clone());
    worktree.status = WorktreeStatus::Removed;
    store.create_agent(agent.clone()).await.unwrap();
    for kind in [
        AgentLogKind::Created {
            workspace_id: workspace.id.clone(),
            worktree_id: worktree.id.clone(),
        },
        AgentLogKind::Deleted,
    ] {
        store
            .append_agent_log(&agent.id, at.clone(), kind)
            .await
            .unwrap();
    }
    let workspace_filter = doc! {"_id": workspace.id.as_str()};
    let before = store
        .workspaces
        .find_one(workspace_filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert!(!before.contains_key("workspace_removal_victims"));
    let events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
    let remove = || store.begin_workspace_removal(&workspace.id, &workspace.owner, at.clone());
    assert_eq!(remove().await, Err(SandboxStoreError::Conflict));

    let mut unlinked = worktree.clone();
    unlinked.agent_id = None;
    store.create_worktree(unlinked.clone()).await.unwrap();
    assert_eq!(remove().await, Err(SandboxStoreError::Conflict));
    assert_eq!(
        store.workspaces.find_one(workspace_filter).await.unwrap(),
        Some(before)
    );
    assert_eq!(
        store.get_worktree(&unlinked.id).await.unwrap(),
        Some(unlinked)
    );
    assert_eq!(
        store.sandbox_events(&parent.id, 0, 20).await.unwrap(),
        events
    );

    let revision = worktree.revision;
    worktree.revision += 1;
    store.save_worktree(revision, worktree).await.unwrap();
    let removal = store
        .begin_workspace_removal(&workspace.id, &workspace.owner, at)
        .await
        .unwrap();
    assert_eq!(removal.status, WorkspaceStatus::Removing);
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
    store.install_sandbox_admission_routing_fixture().unwrap();
    let (adapter, backend) = CodexAdapter::in_memory(CodexSandboxSpec::default());
    let mut parent = sandbox("sbx_mongo_paused_removal");
    parent.lifecycle.home = Some(Box::new(
        crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home(&parent.id),
    ));
    parent.lifecycle.runtime_generation_high_water = 1;
    parent.runtime = Some(RuntimeBinding {
        boot_id: Some("a".repeat(32)),
        runtime_id: "fixture-original-runtime".into(),
        runtime_version: format!("fixture-image@sha256:{}", "a".repeat(64)),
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
    paused.lifecycle.suspended_runtime = paused.runtime.take().map(Box::new);
    paused.work = SandboxWorkState::settled(at.clone());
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
            doc! {"$set": {
                "op_lease": serialize_to_bson(&pause).unwrap(),
                "shard_id": i32::from(layer2_core::sandbox_shard_id(parent.id.as_str())),
                "owner_epoch": 1_i64,
            }},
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
    assert_eq!(current.status, SandboxStatus::Reviving);
    let revive = current.in_flight_operation().unwrap();
    assert_eq!(revive.op_kind, MajorOpKind::ReviveSandbox);
    assert!(revive.op_fence > pause.op_fence);
    let authority = TombstoneParent {
        sandbox: &current,
        op_fence: revive.op_fence,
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
