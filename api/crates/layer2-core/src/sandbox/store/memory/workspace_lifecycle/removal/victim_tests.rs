use super::*;
use crate::profiles::WorkspaceProfileRef;
use crate::sandbox::lifecycle_test_support::{agent, sandbox, NOW};
use crate::sandbox::store::workspace_worker::admit_workspace_effect;
use crate::sandbox::store::workspace_worker::tests::workspace;
use crate::WorkspaceProfileId;

#[test]
fn workspace_removal_keeps_exact_agent_and_worktree_victims() {
    let parent = sandbox();
    let mut workspace = workspace(
        &parent,
        WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_removal_victims".into()),
            revision: 1,
        },
    );
    workspace.status = WorkspaceStatus::Removing;
    let mut child = agent("agt_original", "original-conversation", 1);
    child.workspace_id = workspace.id.clone();
    let tree = Worktree {
        id: child.worktree_id.clone(),
        workspace_id: workspace.id.clone(),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        name: "wt-1".into(),
        path: format!("{}/.worktrees/wt-1", workspace.path),
        branch: "cma/wt-1".into(),
        base_commit: "a".repeat(40),
        status: WorktreeStatus::Ready,
        agent_id: Some(child.id.clone()),
        revision: 1,
    };
    let mut state = State::default();
    state.agents.insert(child.id.clone(), child.clone());
    state.worktrees.insert(tree.id.clone(), tree.clone());
    let mut effect =
        admit_workspace_effect(None, &workspace, MajorOpKind::RemoveWorkspace, 0).unwrap();
    (effect.agents, effect.worktrees) = workspace_victims(&state, &workspace);
    assert!(victims_match(&state, &workspace, &effect));

    let mut substitute = child.clone();
    substitute.id = AgentId("agt_replacement".into());
    state
        .agents
        .insert(substitute.id.clone(), substitute.clone());
    assert!(!victims_match(&state, &workspace, &effect));
    state.agents.remove(&child.id).unwrap();
    assert!(!victims_match(&state, &workspace, &effect));
    state.agents.remove(&substitute.id).unwrap();
    assert!(!victims_match(&state, &workspace, &effect));
    state.agents.insert(child.id.clone(), child);

    let mut substitute = tree.clone();
    substitute.id = WorktreeId("wkt_same_path".into());
    state
        .worktrees
        .insert(substitute.id.clone(), substitute.clone());
    assert!(!victims_match(&state, &workspace, &effect));
    state.worktrees.remove(&tree.id).unwrap();
    assert!(!victims_match(&state, &workspace, &effect));
    state.worktrees.remove(&substitute.id).unwrap();
    assert!(!victims_match(&state, &workspace, &effect));

    let mut wrongly_linked = tree.clone();
    wrongly_linked.agent_id = None;
    state.worktrees.insert(tree.id.clone(), wrongly_linked);
    assert!(!victims_match(&state, &workspace, &effect));
    state.worktrees.insert(tree.id.clone(), tree);
    assert!(victims_match(&state, &workspace, &effect));
}

#[test]
fn workspace_removal_requires_the_guarded_memory_delete_publication() {
    let mut child = agent("agt_delete_publication", "original-conversation", 1);
    child.status = AgentStatus::Deleted;
    child.deleted_at = Some(NOW.to_owned());
    child.work.settle(NOW.to_owned());
    let tree = Worktree {
        id: child.worktree_id.clone(),
        workspace_id: child.workspace_id.clone(),
        sandbox_id: child.sandbox_id.clone(),
        owner: child.owner.clone(),
        name: "wt-1".into(),
        path: "/home/cma/project/.worktrees/wt-1".into(),
        branch: "cma/wt-1".into(),
        base_commit: "a".repeat(40),
        status: WorktreeStatus::Removed,
        agent_id: Some(child.id.clone()),
        revision: 1,
    };
    let mut state = State::default();
    state.worktrees.insert(tree.id.clone(), tree.clone());
    assert!(!qualified_child_delete(&state, &child));
    state.agent_logs.insert(
        child.id.clone(),
        vec![AgentLogEntry {
            agent_id: child.id.clone(),
            seq: child.conversation.last_seq,
            appended_at: NOW.into(),
            kind: AgentLogKind::Deleted,
        }],
    );
    assert!(qualified_child_delete(&state, &child));

    let lease = ActiveOpLease::successor(
        None,
        "exact-delete".into(),
        MajorOpKind::DeleteAgent,
        "worker".into(),
        1,
    )
    .unwrap();
    let mut executing = child.clone();
    executing.status = AgentStatus::Deleting;
    executing.hydrate_operation_lease(Some(lease.clone()));
    state.agents.insert(executing.id.clone(), executing.clone());
    assert!(!qualified_child_delete(&state, &executing));

    child.hydrate_operation_fence(lease.op_fence);
    child.revision += 1;
    assert!(!qualified_child_delete(&state, &child));
    let mut wrong_operation = lease.clone();
    wrong_operation.op_id = "different-delete".into();
    for wrong_lease in [wrong_operation, {
        let mut wrong_fence = lease.clone();
        wrong_fence.op_fence += 1;
        wrong_fence
    }] {
        assert_eq!(
            record_agent_delete_witness(&mut state, &wrong_lease, &child),
            Err(SandboxStoreError::Conflict)
        );
        assert!(!state.agent_delete_witnesses.contains_key(&child.id));
        assert_eq!(state.agents.get(&child.id), Some(&executing));
    }
    record_agent_delete_witness(&mut state, &lease, &child).unwrap();
    state.agents.insert(child.id.clone(), child.clone());
    assert!(qualified_child_delete(&state, &child));

    let mut other = child.clone();
    other.hydrate_operation_fence(lease.op_fence + 1);
    assert!(!qualified_child_delete(&state, &other));
    let mut other = child.clone();
    other.revision += 1;
    assert!(!qualified_child_delete(&state, &other));
    let mut other = tree.clone();
    other.revision += 1;
    state.worktrees.insert(tree.id.clone(), other);
    assert!(!qualified_child_delete(&state, &child));
    state.worktrees.remove(&tree.id);
    assert!(!qualified_child_delete(&state, &child));
    state.worktrees.insert(tree.id.clone(), tree);
    assert!(qualified_child_delete(&state, &child));
}

#[test]
fn retired_workspace_removal_requires_terminal_orphan_worktree() {
    let mut parent = sandbox();
    parent.status = SandboxStatus::Retired;
    parent.runtime = None;
    parent.retired_at = Some(NOW.into());
    assert!(offline_parent(&parent));
    let mut workspace = workspace(
        &parent,
        WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_retired_orphan".into()),
            revision: 1,
        },
    );
    workspace.status = WorkspaceStatus::Removing;
    let tree = Worktree {
        id: WorktreeId("wkt_retired_orphan".into()),
        workspace_id: workspace.id.clone(),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        name: "wt-1".into(),
        path: format!("{}/.worktrees/wt-1", workspace.path),
        branch: "cma/wt-1".into(),
        base_commit: "a".repeat(40),
        status: WorktreeStatus::Ready,
        agent_id: None,
        revision: 1,
    };
    let mut state = State::default();
    state.sandboxes.insert(parent.id.clone(), parent.clone());
    state
        .workspaces
        .insert(workspace.id.clone(), workspace.clone());
    state.worktrees.insert(tree.id.clone(), tree.clone());
    let mut effect =
        admit_workspace_effect(None, &workspace, MajorOpKind::RemoveWorkspace, 0).unwrap();
    effect.worktrees.push(tree.id.clone());
    state.workspace_effects.insert(workspace.id.clone(), effect);

    assert_eq!(
        settle_offline_memory(&mut state, &workspace, NOW),
        Err(SandboxStoreError::SandboxNotReady)
    );
    assert_eq!(state.workspaces.get(&workspace.id), Some(&workspace));
    assert_eq!(state.worktrees.get(&tree.id), Some(&tree));
    assert!(!state.sandbox_events.contains_key(&parent.id));

    let mut settled = tree;
    settled.revision += 1;
    settled.status = WorktreeStatus::Removed;
    state.worktrees.insert(settled.id.clone(), settled.clone());
    assert_eq!(
        settle_offline_memory(&mut state, &workspace, NOW)
            .unwrap()
            .status,
        WorkspaceStatus::Removed
    );
    assert_eq!(state.worktrees.get(&settled.id), Some(&settled));
    assert!(state.workspace_effects[&workspace.id]
        .directory_removal
        .is_none());
    assert_eq!(state.sandbox_events[&parent.id].len(), 1);
}

#[tokio::test]
async fn workspace_removal_admission_requires_a_linked_deleted_child() {
    let store = InMemorySandboxStore::default();
    let parent = sandbox();
    let mut workspace = workspace(
        &parent,
        WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_removal_finality".into()),
            revision: 1,
        },
    );
    workspace.status = WorkspaceStatus::Ready;
    workspace.ready_at = Some(NOW.into());
    let mut child = agent("agt_historical_delete", "historical-conversation", 2);
    child.workspace_id = workspace.id.clone();
    child.status = AgentStatus::Deleted;
    child.deleted_at = Some(NOW.into());
    child.work.settle(NOW.into());
    let mut tree = Worktree {
        id: child.worktree_id.clone(),
        workspace_id: workspace.id.clone(),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        name: "wt-1".into(),
        path: format!("{}/.worktrees/wt-1", workspace.path),
        branch: "cma/wt-1".into(),
        base_commit: "a".repeat(40),
        status: WorktreeStatus::Removed,
        agent_id: None,
        revision: 1,
    };
    {
        let mut state = store.lock();
        state.sandboxes.insert(parent.id.clone(), parent.clone());
        state
            .workspaces
            .insert(workspace.id.clone(), workspace.clone());
        state.agents.insert(child.id.clone(), child.clone());
        state.worktrees.insert(tree.id.clone(), tree.clone());
        state.agent_logs.insert(
            child.id.clone(),
            vec![AgentLogEntry {
                agent_id: child.id.clone(),
                seq: child.conversation.last_seq,
                appended_at: NOW.into(),
                kind: AgentLogKind::Deleted,
            }],
        );
    }
    let remove = || store.begin_workspace_removal(&workspace.id, &workspace.owner, NOW.into());
    assert_eq!(remove().await, Err(SandboxStoreError::Conflict));
    {
        let mut state = store.lock();
        assert_eq!(state.workspaces.get(&workspace.id), Some(&workspace));
        assert!(!state.workspace_effects.contains_key(&workspace.id));
        assert!(!state.sandbox_events.contains_key(&parent.id));
        assert_eq!(state.agents.get(&child.id), Some(&child));
        assert_eq!(state.worktrees.get(&tree.id), Some(&tree));
        tree.agent_id = Some(child.id);
        state.worktrees.insert(tree.id.clone(), tree);
    }
    assert_eq!(remove().await.unwrap().status, WorkspaceStatus::Removing);
}

#[tokio::test]
async fn workspace_retired_replay_requires_its_own_removal_operation() {
    for form in ["original", "takeover", "successor"] {
        let store = InMemorySandboxStore::default();
        let mut parent = sandbox();
        parent.revision = 1;
        store.create_sandbox(parent.clone()).await.unwrap();
        let workspace = workspace(
            &parent,
            WorkspaceProfileRef {
                id: WorkspaceProfileId("wkp_retired_operation".into()),
                revision: 1,
            },
        );
        store.create_workspace(workspace.clone()).await.unwrap();
        let remove = || store.begin_workspace_removal(&workspace.id, &workspace.owner, NOW.into());
        let removing = remove().await.unwrap();
        assert_eq!(removing.status, WorkspaceStatus::Removing);
        parent.status = SandboxStatus::Retired;
        parent.runtime = None;
        parent.retired_at = Some(NOW.into());
        let original = {
            let mut state = store.lock();
            state.sandboxes.insert(parent.id.clone(), parent.clone());
            let effect = state.workspace_effects.get_mut(&workspace.id).unwrap();
            let original = effect.lease.clone();
            effect.lease.op_id = format!("workspace:wks_foreign:remove:{}", removing.revision);
            original
        };
        assert_eq!(remove().await, Err(SandboxStoreError::Conflict));
        assert_eq!(
            store.get_workspace(&workspace.id).await.unwrap(),
            Some(removing.clone())
        );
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
            "successor" => removing
                .restart_undispatched_removal(&original, "worker", original.deadline_at_ms)
                .unwrap(),
            _ => unreachable!(),
        };
        {
            let mut state = store.lock();
            let effect = state.workspace_effects.get_mut(&workspace.id).unwrap();
            assert_eq!(
                effect.lease.op_id,
                format!("workspace:wks_foreign:remove:{}", removing.revision)
            );
            assert!(effect.agents.is_empty() && effect.worktrees.is_empty());
            assert!(effect.directory_removal.is_none());
            effect.originating_fence = valid.originating_fence();
            effect.lease = valid;
        }
        let removed = remove().await.unwrap();
        assert_eq!(removed.status, WorkspaceStatus::Removed, "{form}");
        assert_eq!(remove().await, Ok(removed));
        assert_eq!(
            store.sandbox_events(&parent.id, 0, 20).await.unwrap().len(),
            1
        );
    }
}

#[tokio::test]
async fn active_workspace_removal_orders_victim_validation_and_child_controls() {
    use crate::sandbox::{lifecycle_test_support::retained_launch_home, WorkspaceWorkLease};

    for (rollback, terminal, mismatch, corrupt) in [
        (true, true, false, false),
        (true, false, false, false),
        (true, false, true, false),
        (false, false, false, false),
        (false, false, false, true),
    ] {
        let store = InMemorySandboxStore::default();
        let mut parent = sandbox();
        parent.lifecycle.home = Some(Box::new(retained_launch_home(&parent.id)));
        parent.lifecycle.runtime_generation_high_water = 1;
        let runtime = parent.runtime.as_mut().unwrap();
        runtime.boot_id = Some("a".repeat(32));
        runtime.provision_generation = Some(1);
        let mut claimed = workspace(
            &parent,
            WorkspaceProfileRef {
                id: WorkspaceProfileId("wkp_active_cascade".into()),
                revision: 1,
            },
        );
        claimed.status = WorkspaceStatus::Removing;
        let now = workspace_clock_ms().unwrap();
        let mut effect =
            admit_workspace_effect(None, &claimed, MajorOpKind::RemoveWorkspace, now).unwrap();
        // Keep the test independent of time elapsed between fixture setup and the live store read.
        effect.lease.lease_until_ms += 60_000;
        claimed.work.lease = Some(WorkspaceWorkLease {
            holder: effect.lease.owner_member.clone(),
            fence: 1,
            expires_at: operation_expiry(&effect.lease).unwrap(),
        });
        if rollback {
            effect.lease.phase = OpExecPhase::FencingRollback;
            effect.target = Some(WorkspaceEffectTarget::from_parent(&claimed, &parent).unwrap());
        }
        let mut child = agent("agt_active_cascade", "conversation", 1);
        child.workspace_id = claimed.id.clone();
        let tree = Worktree {
            id: child.worktree_id.clone(),
            workspace_id: claimed.id.clone(),
            sandbox_id: parent.id.clone(),
            owner: parent.owner.clone(),
            name: "wt-1".into(),
            path: format!("{}/.worktrees/wt-1", claimed.path),
            branch: "cma/wt-1".into(),
            base_commit: "a".repeat(40),
            status: WorktreeStatus::Ready,
            agent_id: Some(child.id.clone()),
            revision: 1,
        };
        if !terminal {
            effect.agents.push(if mismatch {
                AgentId("agt_missing".into())
            } else {
                child.id.clone()
            });
            effect.worktrees.push(tree.id.clone());
        }
        if corrupt {
            child.owner = crate::SubjectId("different-owner".into());
        }
        let lease = effect.lease.clone();
        {
            let mut state = store.lock();
            state.sandboxes.insert(parent.id.clone(), parent.clone());
            state.workspaces.insert(claimed.id.clone(), claimed.clone());
            state.workspace_effects.insert(claimed.id.clone(), effect);
            if !terminal {
                state.agents.insert(child.id.clone(), child.clone());
                state.worktrees.insert(tree.id.clone(), tree);
            }
        }

        let result = store
            .advance_workspace_removal_children(&claimed, &parent, &lease, NOW)
            .await;
        if terminal {
            assert_eq!(result, Ok(Some(Vec::new())));
        } else if mismatch {
            assert_eq!(result, Err(SandboxStoreError::Conflict));
        } else if corrupt {
            assert_eq!(
                result,
                Err(SandboxStoreError::Corrupt(
                    "workspace child lineage is inconsistent".into()
                ))
            );
        } else {
            assert_eq!(result, Ok(None));
        }
        if !terminal {
            let state = store.lock();
            let stored = &state.agents[&child.id];
            if rollback || corrupt {
                assert_eq!(stored, &child);
            } else {
                assert_eq!(stored.status, AgentStatus::Stopping);
                assert_eq!(
                    stored.requested_stop_reason,
                    Some(crate::sandbox::AgentStopReason::Owner)
                );
            }
        }
    }
}
