use super::*;
use crate::profiles::WorkspaceProfileRef;
use crate::sandbox::lifecycle_test_support::{agent, sandbox, NOW};
use crate::sandbox::store::workspace_worker::tests::workspace;
use crate::WorkspaceProfileId;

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
async fn workspace_removal_replay_preserves_an_admission_after_guarded_pause() {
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
async fn workspace_removal_matrix_qualified_pause() {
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
async fn claimed_paused_removal_settles_an_eligible_child() {
    verify_paused_removal(ReplayCase::Eligible, true).await;
}

#[tokio::test]
async fn claimed_workspace_removal_offline_settlement() {
    verify_claimed_offline_removal(SandboxStatus::Paused).await;
    verify_claimed_offline_removal(SandboxStatus::Retired).await;
}

async fn verify_claimed_offline_removal(offline_status: SandboxStatus) {
    use crate::sandbox::lifecycle_test_support::retained_launch_home;
    use std::time::{Duration, SystemTime};

    let store = InMemorySandboxStore::default();
    let mut parent = sandbox();
    parent.revision = 1;
    parent.lifecycle.home = Some(Box::new(retained_launch_home(&parent.id)));
    parent.lifecycle.runtime_generation_high_water = 1;
    let runtime = parent.runtime.as_mut().unwrap();
    runtime.boot_id = Some("a".repeat(32));
    runtime.provision_generation = Some(1);
    let mut workspace = workspace(
        &parent,
        WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_claimed_offline".into()),
            revision: 1,
        },
    );
    workspace.status = WorkspaceStatus::Ready;
    workspace.ready_at = Some(NOW.into());
    let mut tree = Worktree {
        id: WorktreeId("wkt_claimed_offline".into()),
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
    store.create_sandbox(parent.clone()).await.unwrap();
    store.create_workspace(workspace.clone()).await.unwrap();
    store.create_worktree(tree.clone()).await.unwrap();

    let now = SystemTime::now();
    let at = crate::rfc3339_at(now);
    let removing = store
        .begin_workspace_removal(&workspace.id, &workspace.owner, at.clone())
        .await
        .unwrap();
    let claimed = store
        .claim_workspace_work(
            &removing.id,
            "remove-worker",
            at.clone(),
            crate::rfc3339_at(now + Duration::from_secs(60)),
        )
        .await
        .unwrap()
        .unwrap();
    let settle = || store.settle_offline_workspace_work(&claimed, at.clone());
    assert_eq!(settle().await, Ok(false));

    let offline_parent = if offline_status == SandboxStatus::Paused {
        guarded_pause(&store, &parent, &at).await
    } else {
        // Persist a legacy Retired row with an admitted removal still held.
        let mut retired = sandbox();
        retired.revision = parent.revision + 1;
        retired.status = SandboxStatus::Retired;
        retired.runtime = None;
        retired.retired_at = Some(at.clone());
        assert!(super::offline_parent(&retired));
        store
            .lock()
            .sandboxes
            .insert(retired.id.clone(), retired.clone());
        retired
    };
    let offline_events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
    assert_eq!(settle().await, Ok(false));
    assert_eq!(
        store.get_workspace(&claimed.id).await.unwrap(),
        Some(claimed.clone())
    );
    assert!(store.lock().workspace_effects[&claimed.id]
        .directory_removal
        .is_none());
    assert_eq!(
        store.sandbox_events(&parent.id, 0, 20).await.unwrap(),
        offline_events
    );

    let previous_revision = tree.revision;
    tree.revision += 1;
    tree.status = WorktreeStatus::Removed;
    store
        .save_worktree(previous_revision, tree.clone())
        .await
        .unwrap();
    {
        let mut state = store.lock();
        let mut wrong_status = claimed.clone();
        wrong_status.status = WorkspaceStatus::Ready;
        assert_eq!(
            super::settle_claimed_offline_memory(&mut state, &wrong_status, &at),
            Err(SandboxStoreError::Conflict)
        );
    }
    if offline_status == SandboxStatus::Retired {
        let mut invalid = offline_parent.clone();
        invalid.limits.max_workspaces = 0;
        store.lock().sandboxes.insert(parent.id.clone(), invalid);
        assert_eq!(settle().await, Ok(false));
        assert_eq!(store.sandbox_events(&parent.id, 0, 20).await.unwrap(), offline_events);
        store.lock().sandboxes.insert(parent.id.clone(), offline_parent.clone());
    }
    assert_eq!(settle().await, Ok(true));
    let removed = store.get_workspace(&claimed.id).await.unwrap().unwrap();
    assert_eq!(removed.status, WorkspaceStatus::Removed);
    assert_eq!(removed.revision, claimed.revision + 1);
    assert_eq!(removed.removed_at.as_deref(), Some(at.as_str()));
    assert_eq!(store.get_worktree(&tree.id).await.unwrap(), Some(tree));
    if offline_status == SandboxStatus::Paused {
        assert_eq!(
            store
                .pending_workspace_removal_paths(&offline_parent)
                .unwrap(),
            vec![(workspace.id.to_string(), workspace.path)]
        );
    } else {
        assert!(store.lock().workspace_effects[&claimed.id]
            .directory_removal
            .is_none());
    }
    assert_eq!(settle().await, Err(SandboxStoreError::Conflict));
    let finished_events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
    assert!(finished_events.starts_with(&offline_events));
    let [event] = &finished_events[offline_events.len()..] else {
        panic!("expected a single removal event");
    };
    assert_eq!(
        event.kind,
        SandboxEventKind::WorkspaceRemoved {
            workspace_id: claimed.id
        }
    );
}

async fn verify_paused_removal_replay(case: ReplayCase) {
    verify_paused_removal(case, false).await;
}

async fn verify_paused_removal(case: ReplayCase, claimed_worker: bool) {
    use crate::sandbox::lifecycle_test_support::retained_launch_home;
    use std::time::{Duration, SystemTime};

    let store = InMemorySandboxStore::default();
    let mut parent = sandbox();
    parent.revision = 1;
    parent.lifecycle.home = Some(Box::new(retained_launch_home(&parent.id)));
    parent.lifecycle.runtime_generation_high_water = 1;
    let runtime = parent.runtime.as_mut().unwrap();
    runtime.boot_id = Some("a".repeat(32));
    runtime.provision_generation = Some(1);
    let mut workspace = workspace(
        &parent,
        WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_removal_replay".into()),
            revision: 1,
        },
    );
    workspace.status = WorkspaceStatus::Ready;
    workspace.ready_at = Some(NOW.into());
    let mut tree = Worktree {
        id: WorktreeId("wkt_paused_replay".into()),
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
    store.create_sandbox(parent.clone()).await.unwrap();
    store.create_workspace(workspace.clone()).await.unwrap();
    let child = if !case.has_child() {
        None
    } else {
        let mut child = agent("agt_paused_replay", "paused-replay", 0);
        child.revision = 1;
        child.workspace_id = workspace.id.clone();
        child.worktree_id = tree.id.clone();
        child.status = AgentStatus::Stopped;
        if matches!(
            case,
            ReplayCase::Eligible | ReplayCase::MixedOrphan | ReplayCase::FencingRollback
        ) {
            child.origin = crate::sandbox::AgentOrigin::Lifecycle {
                operation_id: "fixture-lifecycle-admission".into(),
            };
            child.ready_at = None;
        }
        child.stopped_at = Some(NOW.into());
        child.stop_reason = Some(crate::sandbox::AgentStopReason::Owner);
        child.conversation.conversation_id = None;
        child.conversation.runtime_generation = None;
        child.work.settle(NOW.into());
        if matches!(child.origin, crate::sandbox::AgentOrigin::Lifecycle { .. }) {
            assert!(child.has_no_runtime_effects());
        }
        tree.agent_id = Some(child.id.clone());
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
        store.create_agent(child.clone()).await.unwrap();
        let created = store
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
        child.conversation.last_seq = created.seq;
        child.revision += 1;
        store
            .save_agent(child.revision - 1, child.clone())
            .await
            .unwrap();
        Some(child)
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
    let at = if claimed_worker {
        crate::rfc3339_at(now)
    } else {
        NOW.into()
    };
    let remove = || store.begin_workspace_removal(&workspace.id, &workspace.owner, at.clone());
    let removing = remove().await.unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    {
        let mut state = store.lock();
        let effect = state.workspace_effects.get_mut(&workspace.id).unwrap();
        effect.lease.phase = case.phase();
        case.timing()
            .apply(&mut effect.lease, workspace_timestamp_ms(&at).unwrap());
        if case == ReplayCase::FencingRollback {
            effect.target = Some(WorkspaceEffectTarget::from_parent(&workspace, &parent).unwrap());
        }
    }
    let claim = if claimed_worker {
        Some(
            store
                .claim_workspace_work(
                    &workspace.id,
                    "remove-worker",
                    at.clone(),
                    crate::rfc3339_at(now + Duration::from_secs(60)),
                )
                .await
                .unwrap()
                .unwrap(),
        )
    } else {
        None
    };
    let before = store.lock().workspace_effects[&workspace.id].clone();
    assert_eq!(
        before.agents,
        child
            .iter()
            .map(|agent| agent.id.clone())
            .collect::<Vec<_>>()
    );
    assert_eq!(before.worktrees, admitted_trees);
    assert_eq!(before.lease.op_kind, MajorOpKind::RemoveWorkspace);

    let mut paused = guarded_pause(&store, &parent, &at).await;

    if case == ReplayCase::MissingPauseFence {
        paused.hydrate_operation_lease(None);
        let mut state = store.lock();
        state.sandboxes.insert(paused.id.clone(), paused.clone());
        assert_eq!(paused.workspace_offline_pause_fence(), None);
    }
    if case == ReplayCase::CorruptLineage {
        let revision = tree.revision;
        tree.revision += 1;
        tree.agent_id = None;
        store.save_worktree(revision, tree.clone()).await.unwrap();
    }
    let events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
    let child_history = child
        .as_ref()
        .map(|agent| store.lock().agent_logs.get(&agent.id).cloned());
    if case.finishes() {
        let removed = if let Some(claim) = &claim {
            assert_eq!(
                store.settle_offline_workspace_work(claim, at.clone()).await,
                Ok(true)
            );
            store.get_workspace(&claim.id).await.unwrap().unwrap()
        } else {
            remove()
                .await
                .unwrap_or_else(|error| panic!("{case:?}: {error}"))
        };
        assert_eq!(removed.status, WorkspaceStatus::Removed, "{case:?}");
        assert_eq!(
            removed.revision,
            claim.as_ref().unwrap_or(&removing).revision + 1
        );
        let finished_events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
        assert!(finished_events.starts_with(&events));
        assert_eq!(
            finished_events.iter().filter(|event| matches!(
                &event.kind,
                SandboxEventKind::WorkspaceRemoved { workspace_id } if workspace_id == &workspace.id
            )).count(),
            1
        );
        let tombstones = store.pending_workspace_removal_paths(&paused).unwrap();
        assert!(tombstones
            .iter()
            .any(|entry| entry.0 == workspace.id.as_str()));
        if let Some(child) = child {
            let deleted = store.get_agent(&child.id).await.unwrap().unwrap();
            assert_eq!(deleted.status, AgentStatus::Deleted);
            if claim.is_some() {
                assert_eq!(deleted.deleted_at.as_deref(), Some(at.as_str()));
                assert!(tombstones.contains(&(
                    child.id.to_string(),
                    format!("/home/cma/.cma/agents/{}/home", child.id)
                )));
                let state = store.lock();
                assert!(qualified_child_delete(&state, &deleted));
                assert_eq!(
                    state.agent_delete_witnesses[&child.id].lease.op_kind,
                    MajorOpKind::DeleteAgent
                );
            }
        }
        if let Some(claim) = &claim {
            assert_eq!(
                store.settle_offline_workspace_work(claim, at.clone()).await,
                Err(SandboxStoreError::Conflict)
            );
        } else {
            assert_eq!(remove().await, Ok(removed));
        }
        assert_eq!(
            store.sandbox_events(&parent.id, 0, 20).await.unwrap(),
            finished_events
        );
        assert_eq!(
            store.pending_workspace_removal_paths(&paused).unwrap(),
            tombstones
        );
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
        Some(removing.clone())
    );
    assert_eq!(
        store.get_worktree(&tree.id).await.unwrap(),
        Some(tree.clone())
    );
    let mut unexpected = tree;
    unexpected.id = WorktreeId("wkt_unexpected".into());
    unexpected.name = "unexpected".into();
    unexpected.path = format!("{}/.worktrees/{}", workspace.path, unexpected.name);
    unexpected.agent_id = None;
    unexpected.revision = 1;
    store.create_worktree(unexpected).await.unwrap();
    if case == ReplayCase::CorruptLineage {
        assert!(matches!(remove().await, Err(SandboxStoreError::Corrupt(_))));
    } else {
        assert_eq!(remove().await, Err(SandboxStoreError::Conflict), "{case:?}");
    }
    assert_eq!(
        store.get_workspace(&workspace.id).await.unwrap(),
        Some(removing)
    );
    assert_eq!(
        store.sandbox_events(&parent.id, 0, 20).await.unwrap(),
        events
    );
    {
        let state = store.lock();
        if let Some(child) = &child {
            assert_eq!(state.agents.get(&child.id), Some(child));
            assert_eq!(
                Some(state.agent_logs.get(&child.id).cloned()),
                child_history
            );
        }
        assert_eq!(state.sandboxes.get(&paused.id), Some(&paused));
        let after = &state.workspace_effects[&workspace.id];
        assert_eq!(after.lease, before.lease);
        assert_eq!(after.originating_fence, before.originating_fence);
        assert_eq!(after.agents, before.agents);
        assert_eq!(after.worktrees, before.worktrees);
        assert!(after.target == before.target);
        assert!(after.directory_removal.is_none());
    }
    assert!(store
        .pending_workspace_removal_paths(&paused)
        .unwrap()
        .is_empty());
}

async fn guarded_pause(store: &InMemorySandboxStore, parent: &Sandbox, at: &str) -> Sandbox {
    let lease = ActiveOpLease::successor(
        parent.operation_lease(),
        "fixture-pause".into(),
        MajorOpKind::PauseSandbox,
        "fixture-worker".into(),
        workspace_timestamp_ms(at).unwrap(),
    )
    .unwrap();
    let mut pausing = parent.clone();
    pausing.begin_pause(at.into(), None, lease.clone()).unwrap();
    store
        .save_sandbox(parent.revision, pausing.clone())
        .await
        .unwrap();
    let mut paused = pausing.clone();
    paused
        .complete_lifecycle_runtime_suspension(&lease.owner_member, lease.op_fence, at.into())
        .unwrap();
    store
        .commit_sandbox_lifecycle(SandboxLifecycleMutation {
            guard: SandboxMutationGuard::capture(&pausing),
            sandbox: paused.clone(),
            agents: Vec::new(),
            agent_scope: SandboxLifecycleAgentScope::Touched,
            appended_at: at.into(),
            events: vec![SandboxEventKind::StatusChanged {
                from: SandboxStatus::Pausing,
                to: SandboxStatus::Paused,
            }],
        })
        .await
        .unwrap();
    assert_eq!(paused.workspace_offline_pause_fence(), Some(lease.op_fence));

    paused
}
