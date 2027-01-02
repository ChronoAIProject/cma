use cma_operation_runner::fenced_timeout::prepared_store_postimage_rules::{
    prepared_child_fence, prepared_child_graph_matches, prepared_child_resources_match,
    prepared_ready_sequence, prepared_startup_receipt, prepared_workspace_authority,
    PreparedChildFence, PreparedChildProvider, PreparedChildResources, PreparedChildRows,
    PreparedReadySequence, PreparedStartupSource,
};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

#[test]
fn prepared_publication_binds_provider_receipt_to_the_stored_children() {
    let graph = |agent_owner, worktree_agent| PreparedChildRows {
        workspace_id: "workspace",
        workspace_owner: "owner",
        workspace_sandbox: "sandbox",
        worktree_id: "tree",
        worktree_owner: "owner",
        worktree_sandbox: "sandbox",
        worktree_workspace: "workspace",
        worktree_agent,
        agent_id: "agent",
        agent_owner,
        agent_sandbox: "sandbox",
        agent_workspace: "workspace",
        agent_worktree: "tree",
    };
    assert!(prepared_child_graph_matches(
        "owner",
        "sandbox",
        graph("owner", Some("agent"))
    ));
    assert!(!prepared_child_graph_matches(
        "owner",
        "sandbox",
        graph("other-owner", Some("agent"))
    ));
    assert!(!prepared_child_graph_matches(
        "owner",
        "sandbox",
        graph("owner", None)
    ));

    let resources = |reservation_conversation, tree_path| PreparedChildResources {
        agent: "agent",
        conversation: Some("conversation"),
        reservation_conversation,
        workspace_commit: Some("commit"),
        tree_commit: "commit",
        tree_path,
        branch: "branch",
        home: "home",
    };
    let provider = |stream| PreparedChildProvider {
        agent: "agent",
        conversation: "conversation",
        commit: "commit",
        path: "path",
        branch: "branch",
        home: "home",
        stream,
    };
    assert!(prepared_child_resources_match(
        resources(Some("conversation"), "path"),
        provider(7)
    ));
    assert!(!prepared_child_resources_match(
        resources(Some("conversation"), "path"),
        provider(0)
    ));
    assert!(!prepared_child_resources_match(
        resources(Some("other"), "path"),
        provider(7)
    ));
    assert!(!prepared_child_resources_match(
        resources(Some("conversation"), "other-path"),
        provider(7)
    ));
}

#[test]
fn prepared_startup_preserves_the_original_held_receipt() {
    use PreparedStartupSource::{Publication, Rollback};
    let check = prepared_startup_receipt::<u8, u64>;
    assert_eq!(check(Publication(Some(23)), true, Some(41)), Some(Some(41)));
    assert_eq!(check(Publication(None), false, None), Some(None));
    assert_eq!(check(Publication(None), true, Some(41)), None);
    assert_eq!(check(Publication(Some(23)), true, None), None);
    assert_eq!(check(Rollback, true, Some(41)), Some(Some(41)));
    assert_eq!(check(Rollback, false, Some(41)), None);
}

#[test]
fn prepared_children_keep_both_fences_and_ordered_ready_events() {
    assert_eq!(
        prepared_child_fence(18, 22, 5),
        Some(PreparedChildFence {
            receiver: 22,
            next: 23
        })
    );
    assert_eq!(
        prepared_child_fence(23, 16, 41),
        Some(PreparedChildFence {
            receiver: 23,
            next: 41
        })
    );
    assert_eq!(prepared_child_fence(18, i64::MAX as u64, 0), None);
    assert_eq!(
        prepared_ready_sequence(u64::MAX - 2),
        Some(PreparedReadySequence {
            opened: u64::MAX - 1,
            ready: u64::MAX
        })
    );
    assert_eq!(prepared_ready_sequence(u64::MAX - 1), None);
}

#[test]
fn prepared_workspace_requires_its_original_executing_custody() {
    use MajorOpKind::{ClaimPreparedSandbox, CreateWorkspace};
    use OpExecPhase::{Executing, FencingRollback};

    let authority = |key, kind, fence, origin, phase| {
        prepared_workspace_authority(key, "child", kind, fence, origin, 17, phase)
    };
    assert!(authority("child", CreateWorkspace, 17, 17, Executing));
    assert!(!authority("other", CreateWorkspace, 17, 17, Executing));
    assert!(!authority("child", ClaimPreparedSandbox, 17, 17, Executing));
    assert!(!authority("child", CreateWorkspace, 18, 17, Executing));
    assert!(!authority("child", CreateWorkspace, 17, 16, Executing));
    assert!(!authority(
        "child",
        CreateWorkspace,
        17,
        17,
        FencingRollback
    ));
}
