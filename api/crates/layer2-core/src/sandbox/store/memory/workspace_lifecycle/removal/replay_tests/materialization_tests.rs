use super::*;
use crate::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
use crate::sandbox::store::memory::{agent_admission_tests::admission, startup_commands};
use crate::sandbox::store::{AgentAdmissionStore, AgentStartupPublication, AgentWorkerStore};
use std::time::SystemTime;

#[tokio::test]
async fn workspace_removal_matrix_guarded_pause_executing_materialization() {
    verify_materialization(OpExecPhase::Executing).await;
}

#[tokio::test]
async fn workspace_removal_matrix_guarded_pause_rollback_materialization() {
    verify_materialization(OpExecPhase::FencingRollback).await;
}

async fn verify_materialization(phase: OpExecPhase) {
    for timing in [
        Timing::Live,
        Timing::HolderExpired,
        Timing::DeadlineElapsed,
        Timing::BothElapsed,
    ] {
        let at = crate::now_rfc3339();
        let store = InMemorySandboxStore::default();
        let mut parent = sandbox();
        parent.revision = 1;
        startup_commands::bind_fixture_runtime(&mut parent);
        let mut workspace = workspace(
            &parent,
            WorkspaceProfileRef {
                id: WorkspaceProfileId("wkp_guarded_materialization".into()),
                revision: 1,
            },
        );
        workspace.status = WorkspaceStatus::Ready;
        workspace.ready_at = Some(at.clone());
        workspace.resolved_commit = Some("a".repeat(40));
        store.create_sandbox(parent.clone()).await.unwrap();
        store.create_workspace(workspace.clone()).await.unwrap();

        // Order the eligible sibling first so a refusal exercises rollback of
        // its staged child deletion in the same locked candidate.
        let (sibling, ready_tree, ready_key) = publish_child(&store, &workspace, "a", &at).await;
        let (target, mut removed_tree, _) = publish_child(&store, &workspace, "z", &at).await;
        removed_tree.status = WorktreeStatus::Removed;
        removed_tree.revision += 1;
        store
            .save_worktree(removed_tree.revision - 1, removed_tree.clone())
            .await
            .unwrap();

        let replay = || store.begin_workspace_removal(&workspace.id, &workspace.owner, at.clone());
        let removing = replay().await.unwrap();
        assert_eq!(removing.status, WorkspaceStatus::Removing);
        let parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
        let (effect, original, foreign) = {
            let mut state = store.lock();
            let effect = state.workspace_effects.get_mut(&workspace.id).unwrap();
            effect.lease.phase = phase;
            timing.apply(&mut effect.lease, workspace_timestamp_ms(&at).unwrap());
            if phase == OpExecPhase::FencingRollback {
                effect.target =
                    Some(WorkspaceEffectTarget::from_parent(&removing, &parent).unwrap());
            }
            let effect = effect.clone();
            assert_eq!(effect.agents, [sibling.id.clone(), target.id.clone()]);
            let mut tree_ids = [ready_tree.id.clone(), removed_tree.id.clone()];
            tree_ids.sort();
            assert_eq!(effect.worktrees, tree_ids);
            (
                effect,
                state.agent_startup[&target.id].clone(),
                state.agent_startup[&sibling.id].clone(),
            )
        };
        let paused = guarded_pause(&store, &parent, &at).await;

        let mut no_proof = original.clone();
        no_proof.open = None;
        no_proof.publication = None;
        let mut foreign_pin = foreign;
        foreign_pin.publication = None;
        let mut wrong_checkout = removed_tree.clone();
        wrong_checkout.name = "wt-99".into();
        wrong_checkout.path = format!("{}/.worktrees/{}", workspace.path, wrong_checkout.name);
        for (startup, checkout) in [
            (no_proof, &removed_tree),
            (foreign_pin, &removed_tree),
            (original.clone(), &wrong_checkout),
        ] {
            {
                let mut state = store.lock();
                state.agent_startup.insert(target.id.clone(), startup);
                state
                    .domain
                    .worktrees
                    .insert(checkout.id.clone(), checkout.clone());
            }
            let before = snapshot(&store, &paused, &workspace, &sibling, &target);
            let outcome = if phase == OpExecPhase::Executing {
                Err(SandboxStoreError::Conflict)
            } else {
                Ok(removing.clone())
            };
            assert_eq!(replay().await, outcome, "{phase:?} {timing:?}");
            assert_eq!(
                snapshot(&store, &paused, &workspace, &sibling, &target),
                before
            );
            assert!(store
                .pending_workspace_removal_paths(&paused)
                .unwrap()
                .is_empty());
        }
        {
            let mut state = store.lock();
            state.agent_startup.insert(target.id.clone(), original);
            state
                .domain
                .worktrees
                .insert(removed_tree.id.clone(), removed_tree.clone());
            let current = &state.workspace_effects[&workspace.id];
            assert_eq!(current.lease, effect.lease);
            assert_eq!(current.originating_fence, effect.originating_fence);
            assert_eq!(current.agents, effect.agents);
            assert_eq!(current.worktrees, effect.worktrees);
            assert!(current.target == effect.target);
            assert!(current.directory_removal.is_none());
        }
        let before = snapshot(&store, &paused, &workspace, &sibling, &target);
        if phase == OpExecPhase::FencingRollback {
            assert_eq!(replay().await, Ok(removing));
            assert_eq!(
                snapshot(&store, &paused, &workspace, &sibling, &target),
                before
            );
            continue;
        }
        let removed = replay().await.unwrap();
        assert_eq!(removed.status, WorkspaceStatus::Removed);
        assert_eq!(removed.revision, removing.revision + 1);
        let paths = store.pending_workspace_removal_paths(&paused).unwrap();
        assert!(paths.contains(&(ready_key, ready_tree.path)));
        assert!(paths.iter().all(|(_, path)| path != &removed_tree.path));
        let after = snapshot(&store, &paused, &workspace, &sibling, &target);
        assert_one_removal(&before, &after, &workspace.id);
        assert_eq!(replay().await, Ok(removed));
        assert_eq!(
            snapshot(&store, &paused, &workspace, &sibling, &target),
            after
        );
        assert_eq!(
            store.pending_workspace_removal_paths(&paused).unwrap(),
            paths
        );
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Snapshot {
    workspace: Workspace,
    sandbox: Sandbox,
    agents: [Agent; 2],
    trees: [Worktree; 2],
    logs: [Vec<AgentLogEntry>; 2],
    events: Vec<SandboxEvent>,
}

fn snapshot(
    store: &InMemorySandboxStore,
    parent: &Sandbox,
    workspace: &Workspace,
    sibling: &Agent,
    target: &Agent,
) -> Snapshot {
    let state = store.lock();
    let agents = [sibling, target];
    Snapshot {
        workspace: state.domain.workspaces[&workspace.id].clone(),
        sandbox: state.domain.sandboxes[&parent.id].clone(),
        agents: agents.map(|agent| state.domain.agents[&agent.id].clone()),
        trees: agents.map(|agent| state.domain.worktrees[&agent.worktree_id].clone()),
        logs: agents.map(|agent| state.domain.agent_logs[&agent.id].clone()),
        events: state.domain.sandbox_events[&parent.id].clone(),
    }
}

fn assert_one_removal(before: &Snapshot, after: &Snapshot, id: &WorkspaceId) {
    assert!(after.events.starts_with(&before.events));
    assert_eq!(after.events.iter().filter(|event| matches!(
        &event.kind, SandboxEventKind::WorkspaceRemoved { workspace_id } if workspace_id == id
    )).count(), 1);
    for index in 0..2 {
        assert_eq!(after.agents[index].status, AgentStatus::Deleted);
        assert_eq!(after.trees[index].status, WorktreeStatus::Removed);
        let logs = &after.logs[index];
        assert!(logs.starts_with(&before.logs[index]));
        assert_eq!(logs.len(), before.logs[index].len() + 1);
        assert_eq!(logs.last().unwrap().kind, AgentLogKind::Deleted);
        assert_eq!(
            logs.last().unwrap().seq,
            before.logs[index].last().unwrap().seq + 1
        );
    }
}

async fn publish_child(
    store: &InMemorySandboxStore,
    workspace: &Workspace,
    suffix: &str,
    at: &str,
) -> (Agent, Worktree, String) {
    let mut request = admission(&format!("replay-child-{suffix}"));
    request.owner = workspace.owner.clone();
    request.workspace_id = workspace.id.clone();
    request.agent_id = AgentId(format!("agt_replay_{suffix}"));
    request.worktree_id = WorktreeId(format!("wkt_replay_{suffix}"));
    request.event_at = at.into();
    let admitted = store.admit_agent(request).await.unwrap();
    let agent = &admitted.creation().agent;
    let shard = crate::sandbox_shard_id(workspace.sandbox_id.as_str());
    let scope = WorkScope {
        member_instance_id: "fixture-startup",
        protocol: PROTOCOL_VERSION,
        buckets: &[shard],
        placement_revision: 1,
    };
    let candidate = ScopedCandidate {
        id: agent.id.clone(),
        sandbox_id: workspace.sandbox_id.clone(),
        shard_id: shard,
        placement_revision: 1,
    };
    let claim = store
        .claim_in(&scope, &candidate, SystemTime::now(), None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .unwrap();
    let proof = startup_commands::fixture_startup_proof(store, &claim);
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, at)
            .await
            .unwrap(),
        AgentStartupPublication::Committed
    );
    let mut settled = store.get_agent(&agent.id).await.unwrap().unwrap();
    let previous = settled.revision;
    settled
        .transition(
            AgentStatus::Stopped,
            at.into(),
            Some(crate::sandbox::AgentStopReason::Owner),
        )
        .unwrap();
    store.save_agent(previous, settled.clone()).await.unwrap();
    let tree = store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    (settled, tree, proof.effect_key)
}
