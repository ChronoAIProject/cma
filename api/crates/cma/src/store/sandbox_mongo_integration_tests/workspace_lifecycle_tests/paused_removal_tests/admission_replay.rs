use super::*;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, QuiescenceTarget,
};
use crate::store::sandbox_mongo::{commit_transaction, CommitOutcome};
use crate::store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests::stage_pause;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReplayCase {
    OrphanWorktree,
    MissingPauseFence,
    FencingRollback,
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_workspace_removal_replay_preserves_an_admission_after_guarded_pause() {
    for case in [
        ReplayCase::OrphanWorktree,
        ReplayCase::MissingPauseFence,
        ReplayCase::FencingRollback,
    ] {
        verify_paused_removal_replay(case).await;
    }
}

async fn verify_paused_removal_replay(case: ReplayCase) {
    let (client, name) = database("workspace_paused_admission_replay").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let parent = MongoSandboxStore::retained_pause_fixture_sandbox();
    store.create_sandbox(parent.clone()).await.unwrap();
    let workspace = ready_workspace(&parent, "wks_atomic", "project");
    store.create_workspace(workspace.clone()).await.unwrap();
    let (mut tree, mut child) = worktree_and_agent(&parent.id);
    let child = if case == ReplayCase::OrphanWorktree {
        tree.agent_id = None;
        assert_eq!(tree.status, WorktreeStatus::Ready);
        None
    } else {
        tree.status = WorktreeStatus::Creating;
        child.status = AgentStatus::Stopped;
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
    store.create_worktree(tree.clone()).await.unwrap();

    let now = SystemTime::now();
    let at = rfc3339_at(now);
    let remove = || store.begin_workspace_removal(&workspace.id, &workspace.owner, at.clone());
    let removing = remove().await.unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    let workspace_filter = doc! {"_id": workspace.id.as_str()};
    if case == ReplayCase::FencingRollback {
        let phase = mongodb::bson::serialize_to_bson(&OpExecPhase::FencingRollback).unwrap();
        let result = store
            .workspaces
            .update_one(
                workspace_filter.clone(),
                doc! {"$set": {"op_lease.phase": phase}},
            )
            .await
            .unwrap();
        assert_eq!(result.modified_count, 1);
    }
    let before = store
        .workspaces
        .find_one(workspace_filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        before.get_document("workspace_removal_victims").unwrap(),
        &doc! {"agents": child.iter().map(|id| id.as_str()).collect::<Vec<_>>(),
        "worktrees": [tree.id.as_str()]}
    );
    let operation: ActiveOpLease =
        mongodb::bson::deserialize_from_bson(before.get("op_lease").unwrap().clone()).unwrap();
    assert_eq!(operation.op_kind, MajorOpKind::RemoveWorkspace);

    let mut session = client.start_session().await.unwrap();
    let (session, pausing, lease) =
        stage_pause(&store, &mut session, &parent, "fixture-pause", &at)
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
                    at.clone(),
                )
                .unwrap();
            Ok(paused)
        })
        .await
        .unwrap();
    assert!(matches!(result, Confirmed::Applied(())));
    let paused = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(paused.workspace_offline_pause_fence(), Some(lease.op_fence));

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
    assert_eq!(remove().await, Ok(removing.clone()), "{case:?}");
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
    assert_eq!(remove().await, Err(SandboxStoreError::Conflict), "{case:?}");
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
