use cma_core_store::agent_tool_open_identity::{
    tool_open_conversation, tool_open_generation, tool_open_initial, tool_open_origin,
    tool_open_published_row, tool_open_read, tool_open_restart_reply, tool_open_settlement,
    tool_open_workspace, OpenSettlement, RestartOpenReply, ToolOpenRead,
};
use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus};

#[test]
fn only_initial_open_without_restart_is_eligible() {
    assert!(tool_open_initial(Some(1), AgentStatus::Ready, None));
    assert!(tool_open_initial(
        Some(1),
        AgentStatus::Starting,
        Some(MajorOpKind::StartAgent)
    ));
    assert!(!tool_open_initial(None, AgentStatus::Ready, None));
    assert!(!tool_open_initial(Some(2), AgentStatus::Ready, None));
    assert!(!tool_open_initial(Some(1), AgentStatus::Restarting, None));
    assert!(!tool_open_initial(
        Some(1),
        AgentStatus::Ready,
        Some(MajorOpKind::RestartAgent)
    ));
}

#[test]
fn requested_resume_binds_exact_conversation() {
    assert!(tool_open_conversation(None, None));
    assert!(tool_open_conversation(None, Some("b")));
    assert!(tool_open_conversation(Some("a"), Some("a")));
    assert!(!tool_open_conversation(Some("a"), None));
    assert!(!tool_open_conversation(Some("a"), Some("b")));
}

#[test]
fn published_runtime_requires_both_equal_generations() {
    assert!(tool_open_generation(Some(0), Some(0)));
    assert!(tool_open_generation(Some(5), Some(5)));
    assert!(!tool_open_generation(Some(4), Some(5)));
    assert!(!tool_open_generation(None, Some(5)));
    assert!(!tool_open_generation(Some(5), None));
    assert!(!tool_open_generation(None, None));
}

#[test]
fn publication_read_uses_exact_original_statuses() {
    use AgentStatus::*;
    for status in [Starting, Restarting] {
        assert_eq!(tool_open_read(status), ToolOpenRead::Pending);
    }
    for status in [Ready, Working, WaitingApproval] {
        assert_eq!(tool_open_read(status), ToolOpenRead::Published);
    }
    for status in [Paused, Stopping, Stopped, Deleting, Failed, Deleted] {
        assert_eq!(tool_open_read(status), ToolOpenRead::Absent);
    }
}

#[test]
fn published_read_refuses_either_history_field() {
    assert!(tool_open_published_row(AgentStatus::Working, false, false));
    assert!(!tool_open_published_row(AgentStatus::Working, true, false));
    assert!(!tool_open_published_row(AgentStatus::Working, false, true));
    assert!(!tool_open_published_row(AgentStatus::Paused, false, false));
}

#[test]
fn retained_settlement_matches_operation_fence_and_generation() {
    let current = OpenSettlement {
        operation: Some("operation-a"),
        fence: Some(19),
        generation: Some(29),
    };
    assert!(tool_open_settlement(current, "operation-a", 19, 29));
    assert!(tool_open_settlement(current, "operation-a", 19, 30));
    assert!(!tool_open_settlement(current, "operation-a", 19, 28));
    assert!(!tool_open_settlement(current, "operation-b", 19, 29));
    assert!(!tool_open_settlement(current, "operation-a", 18, 29));
    for missing in [
        OpenSettlement {
            operation: None,
            ..current
        },
        OpenSettlement {
            fence: None,
            ..current
        },
        OpenSettlement {
            generation: None,
            ..current
        },
    ] {
        assert!(!tool_open_settlement(missing, "operation-a", 19, 29));
    }
}

#[test]
fn runtime_requires_the_exact_present_workspace() {
    assert!(tool_open_workspace(
        Some("workspace-a"),
        Some("workspace-a")
    ));
    assert!(!tool_open_workspace(
        Some("workspace-a"),
        Some("workspace-b")
    ));
    assert!(!tool_open_workspace(Some("workspace-a"), None));
    assert!(!tool_open_workspace(None, Some("workspace-a")));
    assert!(!tool_open_workspace(None, None));
}

#[test]
fn origin_is_positive_and_at_most_the_write_fence() {
    assert!(tool_open_origin(2, 3));
    assert!(tool_open_origin(3, 3));
    assert!(!tool_open_origin(4, 3));
    assert!(!tool_open_origin(0, 3));
}

#[test]
fn restart_reply_requires_exact_present_conversation_and_authority() {
    let expected = RestartOpenReply {
        fence: 19,
        effect: "effect",
        agent: "agent",
        conversation: Some("conversation"),
    };
    assert!(tool_open_restart_reply(expected, expected));
    for foreign in [
        RestartOpenReply {
            fence: 18,
            ..expected
        },
        RestartOpenReply {
            effect: "other",
            ..expected
        },
        RestartOpenReply {
            agent: "other",
            ..expected
        },
        RestartOpenReply {
            conversation: Some("other"),
            ..expected
        },
        RestartOpenReply {
            conversation: None,
            ..expected
        },
    ] {
        assert!(!tool_open_restart_reply(foreign, expected));
        assert!(!tool_open_restart_reply(expected, foreign));
    }
}
