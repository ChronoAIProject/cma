use super::*;
use crate::profiles::WorkspaceProfileRef;
use crate::sandbox::lifecycle_test_support::{agent, sandbox, NOW};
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
        WorkspaceEffectState::admitted(None, &workspace, MajorOpKind::RemoveWorkspace, 0).unwrap();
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
    child.hydrate_operation_lease(Some(lease.clone()));
    assert!(!qualified_child_delete(&state, &child));
    child.hydrate_operation_lease(None);
    assert!(!qualified_child_delete(&state, &child));
    record_agent_delete_witness(&mut state, &lease, &child).unwrap();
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
