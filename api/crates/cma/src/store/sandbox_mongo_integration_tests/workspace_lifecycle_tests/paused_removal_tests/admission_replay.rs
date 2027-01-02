use super::*;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, QuiescenceTarget,
};
use crate::store::sandbox_mongo::{commit_transaction, CommitOutcome};
use crate::store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests::stage_pause;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::WorkspaceWorkerStore as _;
use layer2_core::WorktreeId;

mod materialization_tests;
mod parent_rows;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReplayCase {
    OrphanWorktree,
    MissingPauseFence,
    FencingRollback,
    Empty(OpExecPhase, Timing),
    Terminal(OpExecPhase),
    Eligible,
    ChildRefusal,
    RemovedTreeWithoutAgentProof,
    CorruptLineage,
    MixedOrphan,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Timing {
    Live,
    HolderExpired,
    DeadlineElapsed,
    BothElapsed,
}

impl Timing {
    fn apply(self, lease: &mut ActiveOpLease, at_ms: i64) {
        lease.lease_until_ms = match self {
            Self::Live | Self::DeadlineElapsed => at_ms + 1_000,
            Self::HolderExpired | Self::BothElapsed => at_ms,
        };
        lease.deadline_at_ms = match self {
            Self::Live | Self::HolderExpired => at_ms + 10_000,
            Self::DeadlineElapsed | Self::BothElapsed => at_ms,
        };
    }
}

impl ReplayCase {
    fn phase(self) -> OpExecPhase {
        match self {
            Self::FencingRollback => OpExecPhase::FencingRollback,
            Self::Empty(phase, _) | Self::Terminal(phase) => phase,
            _ => OpExecPhase::Executing,
        }
    }

    fn timing(self) -> Timing {
        match self {
            Self::Empty(_, timing) => timing,
            Self::FencingRollback | Self::Terminal(_) => Timing::BothElapsed,
            _ => Timing::HolderExpired,
        }
    }

    fn has_child(self) -> bool {
        matches!(
            self,
            Self::MissingPauseFence
                | Self::FencingRollback
                | Self::Eligible
                | Self::ChildRefusal
                | Self::RemovedTreeWithoutAgentProof
                | Self::CorruptLineage
                | Self::MixedOrphan
        )
    }

    fn finishes(self) -> bool {
        matches!(self, Self::Empty(..) | Self::Terminal(_) | Self::Eligible)
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_workspace_removal_replay_preserves_an_admission_after_guarded_pause() {
    for case in [
        ReplayCase::OrphanWorktree,
        ReplayCase::MissingPauseFence,
        ReplayCase::FencingRollback,
        ReplayCase::MixedOrphan,
    ] {
        verify_paused_removal_replay(case).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_workspace_removal_matrix_qualified_pause() {
    for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
        for timing in [
            Timing::Live,
            Timing::HolderExpired,
            Timing::DeadlineElapsed,
            Timing::BothElapsed,
        ] {
            verify_paused_removal_replay(ReplayCase::Empty(phase, timing)).await;
        }
        verify_paused_removal_replay(ReplayCase::Terminal(phase)).await;
    }
    verify_paused_removal_replay(ReplayCase::Eligible).await;
    verify_paused_removal_replay(ReplayCase::ChildRefusal).await;
    verify_paused_removal_replay(ReplayCase::RemovedTreeWithoutAgentProof).await;
    verify_paused_removal_replay(ReplayCase::CorruptLineage).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn claimed_paused_workspace_removal_rereads_the_settled_agent() {
    verify_paused_removal(ReplayCase::Eligible, true).await;
}

async fn verify_paused_removal_replay(case: ReplayCase) {
    verify_paused_removal(case, false).await;
}

async fn verify_paused_removal(case: ReplayCase, claim: bool) {
    let (client, name) = database("workspace_paused_admission_replay").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let parent = MongoSandboxStore::retained_pause_fixture_sandbox();
    store.create_sandbox(parent.clone()).await.unwrap();
    let workspace = ready_workspace(&parent, "wks_atomic", "project");
    store.create_workspace(workspace.clone()).await.unwrap();
    let (mut tree, mut child) = worktree_and_agent(&parent.id);
    let child = if !case.has_child() {
        tree.agent_id = None;
        assert_eq!(tree.status, WorktreeStatus::Ready);
        None
    } else {
        tree.status = if matches!(
            case,
            ReplayCase::Eligible
                | ReplayCase::MixedOrphan
                | ReplayCase::FencingRollback
                | ReplayCase::RemovedTreeWithoutAgentProof
        ) {
            WorktreeStatus::Removed
        } else {
            WorktreeStatus::Creating
        };
        child.status = AgentStatus::Stopped;
        if matches!(
            case,
            ReplayCase::Eligible | ReplayCase::MixedOrphan | ReplayCase::FencingRollback
        ) {
            child.origin = layer2_core::sandbox::AgentOrigin::Lifecycle {
                operation_id: "fixture-lifecycle-admission".into(),
            };
            child.ready_at = None;
            assert!(child.has_no_runtime_effects());
        }
        child.stopped_at = Some(NOW.into());
        child.stop_reason = Some(layer2_core::sandbox::AgentStopReason::Owner);
        store.create_agent(child.clone()).await.unwrap();
        store
            .append_agent_log(
                &child.id,
                NOW.into(),
                AgentLogKind::Created {
                    workspace_id: workspace.id.clone(),
                    worktree_id: tree.id.clone(),
                },
            )
            .await
            .unwrap();
        Some(child.id)
    };
    if matches!(case, ReplayCase::Terminal(_)) {
        tree.status = WorktreeStatus::Removed;
    }
    let mut admitted_trees = Vec::new();
    if !matches!(case, ReplayCase::Empty(..)) {
        store.create_worktree(tree.clone()).await.unwrap();
        admitted_trees.push(tree.id.clone());
    }
    if case == ReplayCase::MixedOrphan {
        let mut orphan = tree.clone();
        orphan.id = WorktreeId("wkt_replay_orphan".into());
        orphan.name = "wt-2".into();
        orphan.path = format!("{}/.worktrees/{}", workspace.path, orphan.name);
        orphan.agent_id = None;
        orphan.status = WorktreeStatus::Ready;
        store.create_worktree(orphan.clone()).await.unwrap();
        admitted_trees.push(orphan.id);
        admitted_trees.sort();
    }

    let now = SystemTime::now();
    let at = rfc3339_at(now);
    let remove = || store.begin_workspace_removal(&workspace.id, &workspace.owner, at.clone());
    let removing = remove().await.unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    let workspace_filter = doc! {"_id": workspace.id.as_str()};
    let held = if claim {
        super::super::place_sandbox(&store, &parent).await;
        let held = store
            .claim_workspace_work(
                &workspace.id,
                "fixture-offline-worker",
                at.clone(),
                rfc3339_at(now + Duration::from_secs(60)),
            )
            .await
            .unwrap()
            .unwrap();
        let lease = held.operation_lease().unwrap();
        assert_eq!(lease.op_kind, MajorOpKind::RemoveWorkspace);
        assert_eq!(lease.phase, OpExecPhase::Executing);
        Some(held)
    } else {
        let admitted = store
            .workspaces
            .find_one(workspace_filter.clone())
            .await
            .unwrap()
            .unwrap();
        let mut lease: ActiveOpLease =
            mongodb::bson::deserialize_from_bson(admitted.get("op_lease").unwrap().clone())
                .unwrap();
        lease.phase = case.phase();
        let at_ms = mongodb::bson::DateTime::parse_rfc3339_str(&at)
            .unwrap()
            .timestamp_millis();
        case.timing().apply(&mut lease, at_ms);
        let mut custody = doc! {"op_lease": mongodb::bson::serialize_to_bson(&lease).unwrap()};
        if case == ReplayCase::FencingRollback {
            let target =
                crate::store::workspace_admission::commit::effect_runtime_target(&lease, &parent)
                    .unwrap();
            custody.insert("workspace_effect_target", target);
        }
        store
            .workspaces
            .update_one(workspace_filter.clone(), doc! {"$set": custody})
            .await
            .unwrap();
        None
    };
    let before = store
        .workspaces
        .find_one(workspace_filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        before.get_document("workspace_removal_victims").unwrap(),
        &doc! {"agents": child.iter().map(|id| id.as_str()).collect::<Vec<_>>(),
        "worktrees": admitted_trees.iter().map(|id| id.as_str()).collect::<Vec<_>>()}
    );
    let operation: ActiveOpLease =
        mongodb::bson::deserialize_from_bson(before.get("op_lease").unwrap().clone()).unwrap();
    assert_eq!(operation.op_kind, MajorOpKind::RemoveWorkspace);

    guarded_pause(&client, &store, &parent, &at).await;

    let parent_filter = doc! {"_id": parent.id.as_str()};
    if case == ReplayCase::MissingPauseFence {
        let result = store
            .sandboxes
            .update_one(parent_filter.clone(), doc! {"$unset": {"op_lease": ""}})
            .await
            .unwrap();
        assert_eq!(result.modified_count, 1);
        let unproved = store.get_sandbox(&parent.id).await.unwrap().unwrap();
        assert_eq!(unproved.status, SandboxStatus::Paused);
        assert_eq!(unproved.workspace_offline_pause_fence(), None);
    }
    let paused_row = store
        .sandboxes
        .find_one(parent_filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert!(!paused_row.contains_key("pending_dir_tombstones"));
    if case == ReplayCase::CorruptLineage {
        let revision = tree.revision;
        tree.revision += 1;
        tree.agent_id = None;
        store.save_worktree(revision, tree.clone()).await.unwrap();
    }
    let events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
    let child_before = if let Some(child) = &child {
        Some((
            store
                .agents
                .find_one(doc! {"_id": child.as_str()})
                .await
                .unwrap()
                .unwrap(),
            store.agent_log(child, 0, 20).await.unwrap(),
        ))
    } else {
        None
    };
    let removing = store.get_workspace(&workspace.id).await.unwrap().unwrap();
    if case.finishes() {
        let removed = if let Some(held) = &held {
            let child = child
                .as_ref()
                .expect("a claimed Paused removal has a child");
            assert_eq!(
                store.get_agent(child).await.unwrap().unwrap().status,
                AgentStatus::Stopped
            );
            assert!(store
                .settle_offline_workspace_work(held, layer2_core::now_rfc3339())
                .await
                .unwrap());
            store.get_workspace(&held.id).await.unwrap().unwrap()
        } else {
            remove()
                .await
                .unwrap_or_else(|error| panic!("{case:?}: {error}"))
        };
        assert_eq!(removed.status, WorkspaceStatus::Removed, "{case:?}");
        assert_eq!(removed.revision, removing.revision + 1);
        let finished_events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
        assert!(finished_events.starts_with(&events));
        assert_eq!(
            finished_events.iter().filter(|event| matches!(
                &event.kind,
                SandboxEventKind::WorkspaceRemoved { workspace_id } if workspace_id == &workspace.id
            )).count(),
            1
        );
        let sandbox = store
            .sandboxes
            .find_one(parent_filter.clone())
            .await
            .unwrap()
            .unwrap();
        assert!(sandbox
            .get_array("pending_dir_tombstones")
            .unwrap()
            .iter()
            .any(|entry| {
                entry
                    .as_document()
                    .and_then(|row| row.get_str("incarnation_id").ok())
                    == Some(workspace.id.as_str())
            }));
        if let Some(child) = child {
            assert_eq!(
                store.get_agent(&child).await.unwrap().unwrap().status,
                AgentStatus::Deleted
            );
            if let Some(held) = &held {
                let log = store.agent_log(&child, 0, 20).await.unwrap();
                assert!(log
                    .last()
                    .is_some_and(|entry| entry.kind == AgentLogKind::Deleted));
                assert_eq!(
                    log.iter()
                        .filter(|entry| entry.kind == AgentLogKind::Deleted)
                        .count(),
                    1
                );
                assert_eq!(
                    store
                        .settle_offline_workspace_work(held, layer2_core::now_rfc3339())
                        .await,
                    Err(SandboxStoreError::Conflict)
                );
            }
        }
        assert_eq!(remove().await, Ok(removed));
        assert_eq!(
            store.sandbox_events(&parent.id, 0, 20).await.unwrap(),
            finished_events
        );
        assert_eq!(
            store.sandboxes.find_one(parent_filter).await.unwrap(),
            Some(sandbox)
        );
        client.database(&name).drop().await.unwrap();
        return;
    }
    if case == ReplayCase::CorruptLineage {
        assert!(matches!(remove().await, Err(SandboxStoreError::Corrupt(_))));
    } else {
        let expected = if matches!(
            case,
            ReplayCase::ChildRefusal | ReplayCase::RemovedTreeWithoutAgentProof
        ) {
            Err(SandboxStoreError::Conflict)
        } else {
            Ok(removing.clone())
        };
        assert_eq!(remove().await, expected, "{case:?}");
    }
    assert_eq!(
        store.get_workspace(&workspace.id).await.unwrap(),
        Some(removing)
    );
    assert_eq!(
        store.get_worktree(&tree.id).await.unwrap(),
        Some(tree.clone())
    );
    let mut unexpected = tree;
    unexpected.id = layer2_core::WorktreeId("wkt_unexpected".into());
    unexpected.name = "unexpected".into();
    unexpected.path = format!("{}/.worktrees/{}", workspace.path, unexpected.name);
    unexpected.agent_id = None;
    store
        .worktrees
        .insert_one(crate::store::worktrees::worktree_document(&unexpected).unwrap())
        .await
        .unwrap();
    if case == ReplayCase::CorruptLineage {
        assert!(matches!(remove().await, Err(SandboxStoreError::Corrupt(_))));
    } else {
        assert_eq!(remove().await, Err(SandboxStoreError::Conflict), "{case:?}");
    }
    if let (Some(child), Some((row, history))) = (child, child_before) {
        assert_eq!(
            store
                .agents
                .find_one(doc! {"_id": child.as_str()})
                .await
                .unwrap(),
            Some(row)
        );
        assert_eq!(store.agent_log(&child, 0, 20).await.unwrap(), history);
    }
    assert_eq!(
        store.sandbox_events(&parent.id, 0, 20).await.unwrap(),
        events
    );
    assert_eq!(
        store.workspaces.find_one(workspace_filter).await.unwrap(),
        Some(before)
    );
    assert_eq!(
        store.sandboxes.find_one(parent_filter).await.unwrap(),
        Some(paused_row)
    );
    client.database(&name).drop().await.unwrap();
}

async fn guarded_pause(
    client: &mongodb::Client,
    store: &MongoSandboxStore,
    parent: &Sandbox,
    at: &str,
) -> Sandbox {
    let mut session = client.start_session().await.unwrap();
    let (session, pausing, lease) = stage_pause(store, &mut session, parent, "fixture-pause", at)
        .await
        .unwrap();
    assert!(matches!(
        commit_transaction(session).await,
        CommitOutcome::Committed
    ));
    let runtime = pausing.runtime.as_ref().unwrap();
    let context = OperationContext {
        resource: OperationResource::Sandbox,
        sandbox_id: pausing.id.clone(),
        lease: lease.clone(),
        owner_epoch: 1,
        attempt: 0,
        runtime_generation: runtime.provision_generation.unwrap(),
        quiescence_target: QuiescenceTarget::RetainedRuntime {
            runtime_id: runtime.runtime_id.clone(),
            boot_id: runtime.boot_id.clone().unwrap(),
            home_identity: pausing
                .retained_home_recovery()
                .unwrap()
                .home_identity
                .clone(),
        },
    };
    let result = store
        .publish_retained_pause(&context, &"b".repeat(64), |current| {
            let mut paused = current.clone();
            paused
                .complete_lifecycle_runtime_suspension(
                    &lease.owner_member,
                    lease.op_fence,
                    at.into(),
                )
                .unwrap();
            Ok(paused)
        })
        .await
        .unwrap();
    assert!(matches!(result, Confirmed::Applied(())));
    let paused = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(paused.workspace_offline_pause_fence(), Some(lease.op_fence));

    paused
}
