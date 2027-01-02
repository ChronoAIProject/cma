use cma_operation_runner::fenced_timeout::remove_workspace_offline::*;

#[test]
fn directory_segment_keeps_only_one_safe_component() {
    for allowed in ["workspace-7", "三", "a.b", "..."] {
        assert!(removal_directory_segment(allowed));
    }
    for denied in ["", ".", "..", "agent/child", "a\u{009f}b", "\n"] {
        assert!(!removal_directory_segment(denied));
    }
}

#[test]
fn directory_root_binds_the_validated_name() {
    assert!(removal_directory_root(
        "/home/cma/",
        "project",
        true,
        "/home/cma/project"
    ));
    assert!(!removal_directory_root(
        "/home/cma/",
        "project",
        false,
        "/home/cma/project"
    ));
    assert!(!removal_directory_root(
        "/home/cma/",
        "project",
        true,
        "/home/cma/other"
    ));
}

#[test]
fn worktree_path_binds_the_root_and_exact_name() {
    let root = "/home/cma/project";
    let name = "wt-01";
    let path = "/home/cma/project/.worktrees/wt-01";
    assert!(removal_directory_worktree(root, name, Some(1), path));
    assert!(!removal_directory_worktree(root, name, Some(0), path));
    assert!(!removal_directory_worktree(root, name, None, path));
    assert!(!removal_directory_worktree(
        root,
        name,
        Some(1),
        "/home/cma/project/.worktrees/wt-1"
    ));
}

#[test]
fn home_identity_preserves_missing_corrupt_and_exact() {
    assert_eq!(
        removal_home_identity::<&str, &str>(None),
        Err(RemovalHomeError::NotReady)
    );
    assert_eq!(
        removal_home_identity::<&str, _>(Some(Err("decode"))),
        Err(RemovalHomeError::Corrupt("decode"))
    );
    assert_eq!(
        removal_home_identity::<_, &str>(Some(Ok("identity"))),
        Ok("identity")
    );
}

use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind, OpExecPhase},
    status::AgentStatus,
};

#[test]
fn child_entry_requires_the_existing_or_selected_delete() {
    assert!(offline_removal_child_entry(AgentStatus::Deleting, None));
    assert!(offline_removal_child_entry(
        AgentStatus::Stopped,
        Some(MajorOpKind::DeleteAgent)
    ));
    assert!(!offline_removal_child_entry(
        AgentStatus::Stopped,
        Some(MajorOpKind::StopAgent)
    ));
}

#[test]
fn stop_and_delete_require_executing_custody() {
    let mut lease = LeaseObservation {
        id: "stop",
        kind: MajorOpKind::StopAgent,
        fence: 2,
        owner: "holder",
        until_ms: 10,
        deadline_ms: 45,
        phase: OpExecPhase::Executing,
        origin: 1,
    };
    assert_eq!(
        offline_removal_stop_reason(
            AgentStatus::Stopping,
            Some(LeaseObservation { ..lease }),
            Some("reason")
        ),
        Ok(Some("reason"))
    );
    lease.phase = OpExecPhase::FencingRollback;
    assert_eq!(
        offline_removal_stop_reason(
            AgentStatus::Stopping,
            Some(LeaseObservation { ..lease }),
            Some("reason")
        ),
        Err(())
    );
    assert_eq!(
        offline_removal_stop_reason(AgentStatus::Stopped, None, Some("reason")),
        Ok(None)
    );
    lease.kind = MajorOpKind::DeleteAgent;
    assert!(!offline_removal_delete_lease(
        AgentStatus::Deleting,
        Some(LeaseObservation { ..lease })
    ));
    lease.phase = OpExecPhase::Executing;
    assert!(offline_removal_delete_lease(
        AgentStatus::Deleting,
        Some(LeaseObservation { ..lease })
    ));
    assert!(!offline_removal_delete_lease(
        AgentStatus::Deleted,
        Some(LeaseObservation { ..lease })
    ));
    lease.fence = 0;
    assert!(!offline_removal_delete_lease(
        AgentStatus::Deleting,
        Some(LeaseObservation { ..lease })
    ));
}

#[test]
fn projection_pauses_only_the_live_states() {
    for status in [
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
    ] {
        assert!(offline_removal_child_pause(status));
    }
    for status in [
        AgentStatus::Stopping,
        AgentStatus::Deleting,
        AgentStatus::Paused,
    ] {
        assert!(!offline_removal_child_pause(status));
    }
}

#[test]
fn history_tail_and_first_message_keep_their_exact_inputs() {
    assert!(offline_removal_history_tail(None, 0));
    assert!(!offline_removal_history_tail(None, 1));
    assert!(offline_removal_history_tail(Some(3), 3));
    assert!(!offline_removal_history_tail(Some(3), 2));
    assert!(matches!(
        offline_removal_first_message::<&str>(None),
        OfflineRemovalFirstMessage::Preserve
    ));
    assert!(matches!(
        offline_removal_first_message(Some(("terminal", true, false))),
        OfflineRemovalFirstMessage::Preserve
    ));
    assert!(matches!(
        offline_removal_first_message(Some(("queued", false, true))),
        OfflineRemovalFirstMessage::FailBeforeDispatch("queued")
    ));
    assert!(matches!(
        offline_removal_first_message(Some(("attempted", false, false))),
        OfflineRemovalFirstMessage::FailAttempted("attempted")
    ));
}

#[test]
fn worktree_backlink_names_the_exact_workspace_and_agent() {
    assert!(offline_removal_worktree_backlink(
        "workspace",
        "agent",
        "workspace",
        Some("agent")
    ));
    assert!(!offline_removal_worktree_backlink(
        "workspace",
        "agent",
        "other",
        Some("agent")
    ));
    assert!(!offline_removal_worktree_backlink(
        "workspace",
        "agent",
        "workspace",
        None
    ));
    assert!(!offline_removal_worktree_backlink(
        "workspace",
        "agent",
        "workspace",
        Some("other")
    ));
}
