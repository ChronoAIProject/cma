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
    state.worktrees.insert(tree.id.clone(), tree.clone());
    assert!(victims_match(&state, &workspace, &effect));
    assert_eq!(
        observed_claimed_roster(&state, &workspace, &effect),
        MemoryRemovalRoster::Matched
    );
    assert!(!claimed_victims_are_terminal(&state, &workspace, &effect));

    let mut wrong_reverse = tree.clone();
    wrong_reverse.agent_id = Some(AgentId("agt_different".into()));
    state.worktrees.insert(tree.id.clone(), wrong_reverse);
    assert_eq!(
        observed_claimed_roster(&state, &workspace, &effect),
        MemoryRemovalRoster::Corrupt
    );
    let child = state
        .agents
        .get_mut(&AgentId("agt_original".into()))
        .unwrap();
    child.status = AgentStatus::Deleted;
    assert_eq!(
        observed_claimed_roster(&state, &workspace, &effect),
        MemoryRemovalRoster::Conflict
    );

    let mut foreign = tree;
    foreign.owner = crate::SubjectId("different-owner".into());
    state.worktrees.insert(foreign.id.clone(), foreign);
    effect.agents.clear();
    let roster = observed_claimed_roster(&state, &workspace, &effect);
    assert_eq!(roster, MemoryRemovalRoster::Corrupt);
    assert_eq!(
        claimed_roster_evidence(&state, &effect, roster, true),
        Err(SandboxStoreError::Corrupt(
            "workspace child lineage is inconsistent".into()
        ))
    );
}

#[test]
fn workspace_removal_requires_the_guarded_memory_delete_publication() {
    use crate::profiles::{SkillRef, SkillSource};
    use crate::sandbox::{AgentCleanupDebt, AgentSkillInstallation};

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

    let mut unfinished = child.clone();
    unfinished.work.cleanup_debt.push(AgentCleanupDebt::open(
        "fixture-open".into(),
        "a".repeat(64),
    ));
    assert!(!qualified_child_delete(&state, &unfinished));
    unfinished.work.cleanup_debt.clear();
    unfinished.work.cleanup_not_before = Some(NOW.into());
    assert!(!qualified_child_delete(&state, &unfinished));
    unfinished.work.cleanup_not_before = None;
    assert!(qualified_child_delete(&state, &unfinished));

    let pending = AgentSkillInstallation::new(SkillRef {
        source: SkillSource::Ornn,
        id: crate::SkillId("fixture-skill".into()),
        version: Some("1".into()),
    });
    let mut installed = pending.clone();
    installed.status = AgentSkillInstallStatus::Installed;
    unfinished.work.live_skills = vec![pending.clone(), installed.clone()];
    assert!(qualified_child_delete(&state, &unfinished));
    unfinished.work.live_skills = vec![installed, pending];
    assert!(!qualified_child_delete(&state, &unfinished));
    unfinished.work.live_skills[1].status = AgentSkillInstallStatus::Failed;
    assert!(qualified_child_delete(&state, &unfinished));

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
            "successor" => {
                use cma_operation_runner::writer::{
                    plan_removal, ClaimRequest, LeasePlan, ObservedCustody, RemovalSnapshot,
                };
                let LeasePlan::Restart(successor) = plan_removal(
                    RemovalSnapshot {
                        workspace_status: removing.status,
                        lease: &original,
                        custody: ObservedCustody::Memory,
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
        (false, false, true, false),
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

        let mut stale_parent = parent.clone();
        stale_parent.revision += 1;
        assert_eq!(
            store
                .advance_workspace_removal_children(&claimed, &stale_parent, &lease, NOW)
                .await,
            Err(SandboxStoreError::Conflict)
        );
        if !terminal {
            assert_eq!(store.lock().agents.get(&child.id), Some(&child));
        }
        if !terminal && !mismatch && !corrupt {
            let captured = store.lock().sandboxes.remove(&parent.id).unwrap();
            assert_eq!(
                store
                    .advance_workspace_removal_children(&claimed, &parent, &lease, NOW)
                    .await,
                Err(SandboxStoreError::Conflict)
            );
            let mut changed = captured.clone();
            changed.last_activity_at = "2026-12-02T00:00:00Z".into();
            store.lock().sandboxes.insert(changed.id.clone(), changed);
            assert_eq!(
                store
                    .advance_workspace_removal_children(&claimed, &captured, &lease, NOW)
                    .await,
                Err(SandboxStoreError::Conflict)
            );
            assert_eq!(store.lock().agents.get(&child.id), Some(&child));
            store.lock().sandboxes.insert(captured.id.clone(), captured);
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
            if rollback || corrupt || mismatch {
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

#[tokio::test]
async fn memory_removal_writer_restarts_only_canonical_unpinned_custody_at_deadline() {
    use crate::sandbox::lifecycle_test_support::retained_launch_home;
    use std::time::{Duration, UNIX_EPOCH};

    for (id_form, elapsed, pinned, restart) in [
        ("canonical", 179_000, false, false),
        ("canonical", 180_000, false, true),
        ("canonical", 180_000, true, false),
        ("malformed", 180_000, false, false),
        ("foreign", 180_000, false, false),
    ] {
        let store = InMemorySandboxStore::default();
        let mut parent = sandbox();
        parent.lifecycle.home = Some(Box::new(retained_launch_home(&parent.id)));
        parent.lifecycle.runtime_generation_high_water = 1;
        let runtime = parent.runtime.as_mut().unwrap();
        runtime.boot_id = Some("a".repeat(32));
        runtime.provision_generation = Some(1);
        let mut removing = workspace(
            &parent,
            WorkspaceProfileRef {
                id: WorkspaceProfileId("wkp_removal_claim".into()),
                revision: 1,
            },
        );
        removing.origin = WorkspaceOrigin::Manual;
        removing.status = WorkspaceStatus::Removing;
        removing.revision = 8;
        let started = workspace_timestamp_ms(NOW).unwrap();
        let mut effect =
            admit_workspace_effect(None, &removing, MajorOpKind::RemoveWorkspace, started).unwrap();
        match id_form {
            "canonical" => {}
            "malformed" => effect.lease.op_id = format!("workspace:{}:remove:08", removing.id),
            "foreign" => effect.lease.op_id = "workspace:wks_foreign:remove:8".into(),
            _ => unreachable!(),
        }
        if pinned {
            effect.target = Some(WorkspaceEffectTarget::from_parent(&removing, &parent).unwrap());
        }
        let incumbent = effect.lease.clone();
        let target = effect.target.clone();
        {
            let mut state = store.lock();
            state.sandboxes.insert(parent.id.clone(), parent);
            state
                .workspaces
                .insert(removing.id.clone(), removing.clone());
            state.workspace_effects.insert(removing.id.clone(), effect);
        }
        let at = UNIX_EPOCH + Duration::from_millis(u64::try_from(started).unwrap() + elapsed);
        store
            .claim_workspace(
                &removing.id,
                Some(&removing),
                "replacement",
                &crate::rfc3339_at(at),
                crate::rfc3339_at(at + Duration::from_secs(5)),
            )
            .unwrap()
            .expect("expired work should be claimed");

        let state = store.lock();
        let next = &state.workspace_effects[&removing.id];
        let next_lease = &next.lease;
        assert_eq!(next_lease.op_fence, 2, "{id_form}, {elapsed}, {pinned}");
        assert_eq!(next_lease.owner_member, "replacement");
        assert!(
            next.target == target,
            "target changed for {id_form}, {elapsed}, {pinned}"
        );
        if restart {
            assert_eq!(
                next_lease.op_id,
                format!("workspace:{}:remove-after:1", removing.id)
            );
            assert_eq!(next_lease.deadline_at_ms, started + 360_000);
            assert_eq!(next.originating_fence, 2);
        } else {
            assert_eq!(next_lease.op_id, incumbent.op_id);
            assert_eq!(next_lease.deadline_at_ms, incumbent.deadline_at_ms);
            assert_eq!(next.originating_fence, 1);
        }
        assert_eq!(next_lease.originating_fence(), next.originating_fence);
    }
}

#[test]
fn claimed_children_can_settle_offline_accepts_removed_or_a_live_agent() {
    let parent = sandbox();
    let workspace = workspace(
        &parent,
        WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_offline_children".into()),
            revision: 1,
        },
    );
    let mut live = agent("agt_live", "live-conversation", 1);
    live.status = AgentStatus::Starting;
    let mut deleted = agent("agt_deleted", "deleted-conversation", 1);
    deleted.status = AgentStatus::Deleted;
    let mut state = State::default();
    state.agents.insert(live.id.clone(), live.clone());
    state.agents.insert(deleted.id.clone(), deleted.clone());
    let mut effect =
        admit_workspace_effect(None, &workspace, MajorOpKind::RemoveWorkspace, 0).unwrap();
    assert!(claimed_children_can_settle_offline(&state, &effect));

    let removed = offline_tree(
        "wkt_removed",
        &workspace,
        &parent,
        WorktreeStatus::Removed,
        Some(deleted.id.clone()),
    );
    state
        .worktrees
        .insert(removed.id.clone(), removed.clone());
    effect.worktrees = vec![removed.id.clone()];
    assert!(claimed_children_can_settle_offline(&state, &effect));

    let ready_live = offline_tree(
        "wkt_ready_live",
        &workspace,
        &parent,
        WorktreeStatus::Ready,
        Some(live.id.clone()),
    );
    state
        .worktrees
        .insert(ready_live.id.clone(), ready_live.clone());
    effect.worktrees = vec![ready_live.id.clone()];
    assert!(claimed_children_can_settle_offline(&state, &effect));

    let ready_deleted = offline_tree(
        "wkt_ready_deleted",
        &workspace,
        &parent,
        WorktreeStatus::Ready,
        Some(deleted.id.clone()),
    );
    state
        .worktrees
        .insert(ready_deleted.id.clone(), ready_deleted.clone());
    effect.worktrees = vec![ready_deleted.id.clone()];
    assert!(!claimed_children_can_settle_offline(&state, &effect));

    let ready_unlinked = offline_tree(
        "wkt_ready_unlinked",
        &workspace,
        &parent,
        WorktreeStatus::Ready,
        None,
    );
    state
        .worktrees
        .insert(ready_unlinked.id.clone(), ready_unlinked.clone());
    effect.worktrees = vec![ready_unlinked.id];
    assert!(!claimed_children_can_settle_offline(&state, &effect));

    effect.worktrees = vec![ready_live.id, ready_deleted.id];
    assert!(!claimed_children_can_settle_offline(&state, &effect));
}

fn offline_tree(
    id: &str,
    workspace: &Workspace,
    parent: &Sandbox,
    status: WorktreeStatus,
    agent_id: Option<AgentId>,
) -> Worktree {
    Worktree {
        id: WorktreeId(id.into()),
        workspace_id: workspace.id.clone(),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        name: id.into(),
        path: format!("{}/.worktrees/{id}", workspace.path),
        branch: format!("cma/{id}"),
        base_commit: "a".repeat(40),
        status,
        agent_id,
        revision: 1,
    }
}

#[test]
fn matched_claimed_victims_are_terminal_reads_agents_before_worktrees() {
    let parent = sandbox();
    let mut workspace = workspace(
        &parent,
        WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_terminal_victims".into()),
            revision: 1,
        },
    );
    workspace.status = WorkspaceStatus::Removing;
    let mut effect =
        admit_workspace_effect(None, &workspace, MajorOpKind::RemoveWorkspace, 0).unwrap();
    let state = State::default();
    assert!(super::matched_claimed_victims_are_terminal(&state, &effect));

    let ready = offline_tree(
        "wkt_ready",
        &workspace,
        &parent,
        WorktreeStatus::Ready,
        None,
    );
    let mut state = State::default();
    state.worktrees.insert(ready.id.clone(), ready.clone());
    effect.agents.clear();
    effect.worktrees = vec![ready.id.clone()];
    assert!(!super::matched_claimed_victims_are_terminal(&state, &effect));

    let removed = offline_tree(
        "wkt_removed",
        &workspace,
        &parent,
        WorktreeStatus::Removed,
        None,
    );
    state.worktrees.insert(removed.id.clone(), removed.clone());
    effect.worktrees = vec![removed.id.clone()];
    assert!(super::matched_claimed_victims_are_terminal(&state, &effect));

    let child = agent("agt_live", "live-conversation", 1);
    state.agents.insert(child.id.clone(), child.clone());
    effect.agents = vec![child.id.clone()];
    effect.worktrees = vec![WorktreeId("wkt_absent".into())];
    assert!(!super::matched_claimed_victims_are_terminal(&state, &effect));
}

#[test]
fn validate_claimed_removal_lease_requires_a_valid_lease_at_the_origin_fence() {
    let parent = sandbox();
    let mut workspace = workspace(
        &parent,
        WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_claimed_removal_lease".into()),
            revision: 1,
        },
    );
    workspace
        .transition(WorkspaceStatus::Removing, NOW.into(), None)
        .unwrap();
    workspace.revision = 8;
    let mut effect =
        admit_workspace_effect(None, &workspace, MajorOpKind::RemoveWorkspace, 0).unwrap();
    assert_eq!(effect.originating_fence, effect.lease.originating_fence());
    assert!(super::validate_claimed_removal_lease(&workspace, &effect).is_ok());

    effect.originating_fence = effect.lease.originating_fence() + 1;
    assert_eq!(
        super::validate_claimed_removal_lease(&workspace, &effect),
        Err(SandboxStoreError::Conflict)
    );

    effect.originating_fence = effect.lease.originating_fence();
    workspace.status = WorkspaceStatus::Ready;
    assert_eq!(
        super::validate_claimed_removal_lease(&workspace, &effect),
        Err(SandboxStoreError::Conflict)
    );
}

#[test]
fn claimed_terminal_facade_refuses_drift_corruption_and_incomplete_finality() {
    let parent = sandbox();
    let mut workspace = workspace(
        &parent,
        WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_claimed_terminal".into()),
            revision: 1,
        },
    );
    workspace.status = WorkspaceStatus::Removing;
    let mut effect =
        admit_workspace_effect(None, &workspace, MajorOpKind::RemoveWorkspace, 0).unwrap();
    let first = offline_tree(
        "wkt_first",
        &workspace,
        &parent,
        WorktreeStatus::Removed,
        None,
    );
    let last = offline_tree(
        "wkt_last",
        &workspace,
        &parent,
        WorktreeStatus::Removed,
        None,
    );
    let mut outside = offline_tree(
        "wkt_outside",
        &workspace,
        &parent,
        WorktreeStatus::Ready,
        None,
    );
    outside.workspace_id = WorkspaceId("wks_outside".into());
    let mut state = State::default();
    state.worktrees.insert(last.id.clone(), last.clone());
    state.worktrees.insert(first.id.clone(), first.clone());
    state.worktrees.insert(outside.id.clone(), outside);
    effect.worktrees = vec![first.id.clone(), last.id.clone()];
    assert!(claimed_victims_are_terminal(&state, &workspace, &effect));

    effect.worktrees.swap(0, 1);
    assert!(!claimed_victims_are_terminal(&state, &workspace, &effect));
    effect.worktrees.swap(0, 1);
    state.worktrees.get_mut(&last.id).unwrap().status = WorktreeStatus::Ready;
    assert!(!claimed_victims_are_terminal(&state, &workspace, &effect));
    state.worktrees.get_mut(&last.id).unwrap().status = WorktreeStatus::Removed;
    state.worktrees.get_mut(&last.id).unwrap().owner = crate::SubjectId("other-owner".into());
    assert!(!claimed_victims_are_terminal(&state, &workspace, &effect));
}
