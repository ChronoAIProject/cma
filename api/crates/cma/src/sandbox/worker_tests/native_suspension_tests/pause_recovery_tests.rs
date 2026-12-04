use super::*;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, RollbackCause, TimeoutPersistence,
};
use crate::store::{ImageUpdateBatchDispatch, ImageUpdatePublication};
use layer2_core::sandbox::store::{
    AgentStore, SandboxEventStore, SandboxLifecycleCommand, SandboxLifecycleCommandStore,
    SandboxStoreError, WorkspaceStore,
};
use layer2_core::sandbox::SandboxEventKind;
use mongodb::bson::{self, doc, Document};

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn unpublished_recovery_reopens_then_resumes_owner_pause_exactly_once() {
    crate::dependency_test_support::on_test_stack(|| async {
        exercise_owner_pause(false, Some("Paused by you.".into())).await;
        exercise_owner_pause(false, None).await;
    });
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn unpublished_recovery_anchor_reopens_then_resumes_owner_pause() {
    crate::dependency_test_support::on_test_stack(|| async {
        exercise_owner_pause(true, Some("Paused by you.".into())).await;
    });
}

/// Both owner-Pause scenarios above with every worker step spawned as the
/// production scheduler's sweep task on 2 MiB Tokio workers.
#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn unpublished_recovery_reopens_then_resumes_owner_pause_exactly_once_on_2mib_production_workers() {
    FencedNativeFixture::on_production_workers("recovery resumes owner Pause", || async {
        exercise_owner_pause(false, Some("Paused by you.".into())).await;
        exercise_owner_pause(false, None).await;
    });
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn unpublished_recovery_anchor_reopens_then_resumes_owner_pause_on_2mib_production_workers() {
    FencedNativeFixture::on_production_workers("recovery anchor resumes owner Pause", || async {
        exercise_owner_pause(true, Some("Paused by you.".into())).await;
    });
}

async fn exercise_owner_pause(rollback: bool, notice: Option<String>) {
    let f = FencedNativeFixture::new().await;
    let created = f.create_with_empty_bootstrap_roster().await;
    let active = f
        .drive(&created.id, SandboxStatus::Active, &runtime_image())
        .await;
    f.store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            active.id.clone(),
            active.owner.clone(),
            layer2_core::now_rfc3339(),
            notice.clone(),
        ))
        .await
        .unwrap();
    let pausing = f.stored(&active.id).await;
    assert_eq!(pausing.status, SandboxStatus::Pausing);
    let original_pause = pausing.in_flight_operation().unwrap().clone();
    assert_eq!(original_pause.op_kind, MajorOpKind::PauseSandbox);
    let now = SystemTime::now();
    let (snapshot, workspace) =
        prepare_stalled(&*f.store, &f.provider.backend, pausing, now, None).await;
    assert_eq!(
        snapshot
            .sandbox
            .retained_home_recovery()
            .unwrap()
            .resume_pause
            .as_ref()
            .unwrap()
            .notice,
        notice
    );
    let verifier = crate::sandbox::unpublished_recovery::UnpublishedRuntimeRecovery::new(
        f.adapter(TARGET),
        "test".into(),
    );
    let proof = verifier.verify(&snapshot).await.unwrap();
    let admitted = f
        .store
        .admit_unpublished_runtime_recovery(SandboxUnpublishedRecoveryRequest {
            snapshot,
            proof,
            target_runtime_version: TARGET.into(),
            released_runtime: None,
            automatic: false,
            requested_at: rfc3339_at(now),
        })
        .await
        .unwrap();
    assert_eq!(
        admitted
            .retained_home_recovery()
            .unwrap()
            .resume_pause
            .as_ref()
            .unwrap()
            .notice,
        notice
    );
    assert_ne!(admitted.lifecycle.paused_notice, notice);
    let recorded = record_quiescence(&f, &admitted).await;
    let mut ctx = f.context(&admitted.id).await;
    if rollback {
        let cause = RollbackCause::EffectRefused;
        assert_eq!(
            f.store
                .sandbox_phases("rotating")
                .mark_fencing_rollback(&ctx, Some(cause))
                .await
                .unwrap(),
            Confirmed::Applied(cause)
        );
        ctx.lease.phase = OpExecPhase::FencingRollback;
    }
    let resumed = f.drive(&admitted.id, SandboxStatus::Pausing, TARGET).await;
    let successor = resumed.in_flight_operation().unwrap().clone();
    let successor_key = ctx
        .keys()
        .supervisor_operation_key("update.recovery_resume_pause");
    assert_eq!(successor.op_kind, MajorOpKind::PauseSandbox);
    assert_eq!(successor.op_id, successor_key.as_str());
    assert_ne!(successor.op_id, original_pause.op_id);
    assert_eq!(successor.originating_fence(), ctx.lease.op_fence + 1);
    assert_eq!(resumed.lifecycle.paused_notice, notice);
    assert!(resumed.lifecycle.unpublished_recovery.is_none());
    assert!(resumed
        .retained_home_recovery()
        .unwrap()
        .resume_pause
        .is_none());
    assert_eq!(resumed.lifecycle.home, recorded.lifecycle.home);
    let runtime = resumed.runtime.as_ref().unwrap();
    assert_eq!(
        runtime.runtime_version,
        if rollback {
            active.runtime.as_ref().unwrap().runtime_version.as_str()
        } else {
            TARGET
        }
    );
    assert_eq!(
        runtime.provision_generation,
        Some(if rollback { 4 } else { 3 })
    );
    assert_eq!(
        f.store.get_workspace(&workspace.id).await.unwrap(),
        Some(workspace)
    );
    let rows = f.database().collection::<Document>("sandboxes");
    let id = doc! {"_id": admitted.id.as_str()};
    let row = rows.find_one(id.clone()).await.unwrap().unwrap();
    let receipt = row.get_document("op_image_update_result").unwrap();
    assert_eq!(receipt.get_bool("rollback").unwrap(), rollback);
    assert_eq!(receipt.get_str("operation_id").unwrap(), ctx.lease.op_id);
    assert_eq!(
        receipt.get_i64("write_fence").unwrap(),
        i64::try_from(ctx.lease.op_fence).unwrap()
    );
    let handoff = receipt.get_document("recovery_pause").unwrap();
    assert_eq!(handoff.get_str("operation_id").unwrap(), successor.op_id);
    assert_eq!(
        handoff.get("notice"),
        Some(&bson::serialize_to_bson(&notice).unwrap())
    );
    if !rollback {
        assert_replay(&f, &ctx, &row).await;
    }
    let finished = f.drive(&admitted.id, SandboxStatus::Paused, TARGET).await;
    assert_eq!(finished.lifecycle.paused_notice, notice);
    assert_eq!(finished.operation_lease().unwrap().op_id, successor.op_id);
    assert_eq!(
        finished.operation_lease().unwrap().originating_fence(),
        successor.originating_fence()
    );
    assert_eq!(finished.lifecycle.home, active.lifecycle.home);
    assert!(finished.runtime.is_none());
    assert_eq!(
        finished.retained_runtime_binding().unwrap().runtime_version,
        runtime.runtime_version
    );
    let events = f.store.sandbox_events(&admitted.id, 0, 200).await.unwrap();
    let count = |from, to| {
        events.iter().filter(|event| matches!(event.kind, SandboxEventKind::StatusChanged {from: previous, to: next} if previous == from && next == to)).count()
    };
    assert_eq!(count(SandboxStatus::Rotating, SandboxStatus::Active), 1);
    assert_eq!(count(SandboxStatus::Active, SandboxStatus::Pausing), 2); // owner admission and one recovery successor
    assert_eq!(count(SandboxStatus::Pausing, SandboxStatus::Paused), 1);
    if !rollback {
        assert_replay(&f, &ctx, &row).await;
    }
    f.finish().await;
}

/// The authentic receipt replays identically twice in a row and a stale
/// digest is refused; no call changes the majority parent, its events or any
/// child row.
async fn assert_replay(f: &FencedNativeFixture, ctx: &OperationContext, receipt_row: &Document) {
    let rows = f.database().collection::<Document>("sandboxes");
    let identity = doc! {"_id": ctx.sandbox_id.as_str()};
    let majority = || {
        rows.find_one(identity.clone())
            .read_concern(mongodb::options::ReadConcern::majority())
    };
    let before = majority().await.unwrap().unwrap();
    let children = companions(f, &ctx.sandbox_id).await;
    let events = f
        .store
        .sandbox_events(&ctx.sandbox_id, 0, 200)
        .await
        .unwrap();
    let dispatch: ImageUpdateBatchDispatch = bson::deserialize_from_document(
        receipt_row
            .get_document("op_image_update_target_dispatch")
            .unwrap()
            .clone(),
    )
    .unwrap();
    let receipt = receipt_row
        .get_document("op_image_update_result")
        .unwrap()
        .get_str("receipt_sha256")
        .unwrap();
    let custody = f.credential_custody();
    let sandbox = f.stored(&ctx.sandbox_id).await;
    for (digest, outcome) in [
        (receipt, Confirmed::Replayed(())),
        (receipt, Confirmed::Replayed(())),
        (&"f".repeat(64), Confirmed::StaleFence),
    ] {
        assert_eq!(
            f.store
                .publish_image_update_reopen(
                    ctx,
                    ImageUpdatePublication {
                        dispatch: &dispatch,
                        receipt_sha256: digest,
                        custody: &custody,
                        credential: sandbox.credential.current.as_ref().unwrap(),
                        rollback: None,
                    },
                    |_| panic!("old receipt must never re-publish the successor")
                )
                .await
                .unwrap(),
            outcome
        );
        assert_eq!(majority().await.unwrap(), Some(before.clone()));
        assert_eq!(
            f.store
                .sandbox_events(&ctx.sandbox_id, 0, 200)
                .await
                .unwrap(),
            events
        );
        assert_eq!(companions(f, &ctx.sandbox_id).await, children);
    }
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn unpublished_recovery_resumes_owner_pause_only_with_complete_pinned_roster() {
    crate::dependency_test_support::on_test_stack(|| async {
        exercise_pinned_resume(false).await;
        exercise_pinned_resume(true).await;
    });
}

/// A Ready Workspace whose synthetic pin appears after the original owner
/// Pause and before the reopen publication; `slot` adds its quiet Agent.
async fn pin_after_pause(f: &FencedNativeFixture, sandbox: &Sandbox, slot: bool) -> Workspace {
    let now = SystemTime::now();
    let stamp = rfc3339_at(now);
    let mut agent = crate::sandbox::worker_tests::lifecycle_queue_tests::ready_agent(sandbox, now);
    let id = layer2_core::WorkspaceId::generate();
    let workspace = Workspace {
        id: id.clone(),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId::generate(),
            revision: 1,
            digest: "a".repeat(64),
            content: WorkspaceProfileContent {
                name: "pinned".into(),
                location: WorkspaceLocation::Directory {
                    name: "pinned".into(),
                },
                setup_commands: vec![],
                agent_profiles: vec![layer2_core::profiles::AgentProfileRef::new(
                    agent.profile.id.clone(),
                    agent.profile.revision,
                )],
            },
        },
        name: "pinned".into(),
        path: "/home/cma/pinned".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: Some("a".repeat(40)),
        status: WorkspaceStatus::Ready,
        work: WorkspaceWorkState::new(stamp.clone()),
        next_worktree_number: 1,
        created_at: stamp.clone(),
        ready_at: Some(stamp),
        failed: None,
        removed_at: None,
        revision: 1,
    };
    f.store.create_workspace(workspace.clone()).await.unwrap();
    if slot {
        agent.workspace_id = id.clone();
        agent.origin = layer2_core::sandbox::AgentOrigin::WorkspaceProfile { index: 0 };
        agent.creation_key = format!("workspace-profile:{id}:0");
        f.store.create_agent(agent).await.unwrap();
    }
    workspace
}

/// The companion rows and complete histories a refused publication must not
/// change: Agents, Worktrees, Workspaces, Agent logs and Sandbox events.
async fn companions(f: &FencedNativeFixture, id: &layer2_core::SandboxId) -> Vec<Vec<Document>> {
    use futures_util::TryStreamExt as _;
    let database = f.database();
    let read = |collection: &'static str, filter: Document| {
        let rows = database.collection::<Document>(collection);
        let majority = mongodb::options::ReadConcern::majority();
        async move {
            let found = rows.find(filter).sort(doc! {"_id": 1});
            let found = found.read_concern(majority).await.unwrap();
            found.try_collect::<Vec<_>>().await.unwrap()
        }
    };
    let child = doc! {"sandbox_id": id.as_str()};
    let agents = read("agents", child.clone()).await;
    let ids = agents.iter().map(|row| row.get("_id").unwrap().clone());
    let logs = doc! {"agent_id": {"$in": ids.collect::<Vec<_>>()}};
    vec![
        agents,
        read("worktrees", child.clone()).await,
        read("workspaces", child.clone()).await,
        read("agent_log", logs).await,
        read("sandbox_events", child).await,
    ]
}

/// Step the Update until its publication is refused; it never resumes Pause.
/// The refusing step leaves every companion row and history as it found them.
async fn refused_publication(
    f: &FencedNativeFixture,
    id: &layer2_core::SandboxId,
) -> SandboxStoreError {
    let worker = f.worker(TARGET);
    for _ in 0..20 {
        let before = companions(f, id).await;
        let current = f.stored(id).await;
        assert_ne!(
            current.status,
            SandboxStatus::Pausing,
            "resumed over a missing slot"
        );
        let ready = layer2_core::seconds_from_rfc3339(&current.work.ready_at)
            .map(|seconds| std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds))
            .unwrap_or(std::time::UNIX_EPOCH)
            .max(SystemTime::now());
        if let Err(error) = worker.run_one(id, ready).await {
            assert_eq!(companions(f, id).await, before);
            return error;
        }
    }
    panic!("the Update was never refused: {:?}", f.stored(id).await);
}

/// Owner Pause admissions and Update publications in the Sandbox history.
async fn status_changes(f: &FencedNativeFixture, id: &layer2_core::SandboxId) -> (usize, usize) {
    let events = f.store.sandbox_events(id, 0, 200).await.unwrap();
    let count = |from, to| {
        events.iter().filter(|event| matches!(event.kind, SandboxEventKind::StatusChanged {from: previous, to: next} if previous == from && next == to)).count()
    };
    (
        count(SandboxStatus::Active, SandboxStatus::Pausing),
        count(SandboxStatus::Rotating, SandboxStatus::Active),
    )
}

async fn exercise_pinned_resume(complete: bool) {
    let notice = Some("Paused by you.".to_owned());
    let f = FencedNativeFixture::new().await;
    // The original Pause starts from an empty bootstrap roster and the slot is
    // pinned after it. This recovery repairs a stalled replacement allocation
    // that never existed (`unpublished_allocation_source`), and the model
    // admits no Agent into that kind of recovery
    // (layer2-core sandbox/unpublished_recovery.rs, `validate`): a cold-Create
    // Agent parked by the original Pause is refused below, before provider
    // I/O and at admission. The fixture backend does implement the provider
    // recovery command (`recovery_plan`); Agent-bearing recovery is the
    // separate stalled-reopen kind, whose replacement runtime was bound.
    let created = f.create_with_empty_bootstrap_roster().await;
    let active = f
        .drive(&created.id, SandboxStatus::Active, &runtime_image())
        .await;
    f.store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            active.id.clone(),
            active.owner.clone(),
            layer2_core::now_rfc3339(),
            notice.clone(),
        ))
        .await
        .unwrap();
    let pausing = f.stored(&active.id).await;
    assert_eq!(pausing.status, SandboxStatus::Pausing);
    let now = SystemTime::now();
    let (snapshot, _) = prepare_stalled(&*f.store, &f.provider.backend, pausing, now, None).await;
    let verifier = crate::sandbox::unpublished_recovery::UnpublishedRuntimeRecovery::new(
        f.adapter(TARGET),
        "test".into(),
    );
    let proof = verifier.verify(&snapshot).await.unwrap();
    // A parked Agent cannot ride this allocation-source recovery: the snapshot
    // and the admission refuse it with the exact incomplete-proof error, and
    // the parent stays exactly as it was.
    let incomplete = || {
        SandboxStoreError::InvalidTransaction("unpublished runtime recovery proof is not complete")
    };
    let mut carried = snapshot.clone();
    let mut parked =
        crate::sandbox::worker_tests::lifecycle_queue_tests::ready_agent(&carried.sandbox, now);
    parked.status = layer2_core::sandbox::AgentStatus::Paused;
    carried.agents.push(parked);
    assert_eq!(carried.validate(), Err(incomplete()));
    let held = f.stored(&carried.sandbox.id).await;
    let refused = f
        .store
        .admit_unpublished_runtime_recovery(SandboxUnpublishedRecoveryRequest {
            snapshot: carried,
            proof: proof.clone(),
            target_runtime_version: TARGET.into(),
            released_runtime: None,
            automatic: false,
            requested_at: rfc3339_at(now),
        })
        .await;
    assert_eq!(refused.unwrap_err(), incomplete());
    assert_eq!(f.stored(&held.id).await, held);
    let admitted = f
        .store
        .admit_unpublished_runtime_recovery(SandboxUnpublishedRecoveryRequest {
            snapshot,
            proof,
            target_runtime_version: TARGET.into(),
            released_runtime: None,
            automatic: false,
            requested_at: rfc3339_at(now),
        })
        .await
        .unwrap();
    record_quiescence(&f, &admitted).await;
    let pinned = pin_after_pause(&f, &admitted, complete).await;
    let ctx = f.context(&admitted.id).await;
    let rows = f.database().collection::<Document>("sandboxes");
    let identity = doc! {"_id": admitted.id.as_str()};
    if !complete {
        assert_eq!(
            refused_publication(&f, &admitted.id).await,
            SandboxStoreError::Conflict
        );
        // The Update terminal receipt, successor Pause and events roll back.
        let row = rows.find_one(identity).await.unwrap().unwrap();
        assert!(!row.contains_key("op_image_update_result"));
        let held = f.stored(&admitted.id).await;
        assert_eq!(held.status, SandboxStatus::Rotating);
        assert_eq!(held.in_flight_operation().unwrap().op_id, ctx.lease.op_id);
        assert!(held
            .retained_home_recovery()
            .unwrap()
            .resume_pause
            .is_some());
        assert_eq!(status_changes(&f, &admitted.id).await, (1, 0));
        f.finish().await;
        return;
    }
    let resumed = f.drive(&admitted.id, SandboxStatus::Pausing, TARGET).await;
    let successor = resumed.in_flight_operation().unwrap().clone();
    let successor_key = ctx
        .keys()
        .supervisor_operation_key("update.recovery_resume_pause");
    assert_eq!(successor.op_kind, MajorOpKind::PauseSandbox);
    assert_eq!(successor.op_id, successor_key.as_str());
    assert_eq!(successor.originating_fence(), ctx.lease.op_fence + 1);
    assert_eq!(resumed.lifecycle.paused_notice, notice);
    assert_eq!(status_changes(&f, &admitted.id).await, (2, 1));
    let slot = f
        .store
        .list_agents(
            &admitted.owner,
            &layer2_core::sandbox::store::PageRequest::default(),
        )
        .await
        .unwrap()
        .items
        .into_iter()
        .filter(|agent| agent.workspace_id == pinned.id)
        .collect::<Vec<_>>();
    assert_eq!(slot.len(), 1, "{slot:?}");
    assert_eq!(slot[0].status, layer2_core::sandbox::AgentStatus::Paused);
    let row = rows.find_one(identity).await.unwrap().unwrap();
    assert_replay(&f, &ctx, &row).await;
    assert_eq!(status_changes(&f, &admitted.id).await, (2, 1));
    f.finish().await;
}
