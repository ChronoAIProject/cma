use cma_core_store::agent_tool_attachment_admission::{
    tool_initial_attachment, tool_live_attachment, tool_retained_attachment, InitialOpenAttachment,
};
use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus};

#[test]
fn initial_attachment_checks_options_only_after_original_identity() {
    let initial = InitialOpenAttachment {
        incarnation: Some(1),
        status: AgentStatus::Ready,
        operation: None,
    };
    assert!(tool_initial_attachment(initial, || true));
    assert!(!tool_initial_attachment(initial, || false));
    assert!(!tool_initial_attachment(
        InitialOpenAttachment {
            operation: Some(MajorOpKind::RestartAgent),
            ..initial
        },
        || panic!("restart must not check initial runtime options"),
    ));
    assert!(!tool_initial_attachment(
        InitialOpenAttachment {
            incarnation: Some(2),
            ..initial
        },
        || panic!("later incarnation must not check initial runtime options"),
    ));
}

#[test]
fn live_attachment_reads_and_matches_only_a_positive_initial_fence() {
    let initial = InitialOpenAttachment {
        incarnation: Some(1),
        status: AgentStatus::Starting,
        operation: Some(MajorOpKind::StartAgent),
    };
    assert!(tool_live_attachment(initial, 13, || Some(13)));
    assert!(!tool_live_attachment(initial, 13, || Some(11)));
    assert!(!tool_live_attachment(initial, 13, || None));
    assert!(!tool_live_attachment(initial, 0, || {
        panic!("zero request fence must not sample the clock")
    }));
    assert!(!tool_live_attachment(
        InitialOpenAttachment {
            status: AgentStatus::Restarting,
            ..initial
        },
        13,
        || panic!("restarting Agent must not sample the initial lease clock"),
    ));
}

#[test]
fn retained_attachment_reads_completed_fence_only_after_live_refusal() {
    let live = |requested| requested == 13;
    assert!(tool_retained_attachment(13, live, || {
        panic!("accepted live fence must skip the completed lease")
    }));
    assert!(tool_retained_attachment(11, live, || (
        AgentStatus::Ready,
        false,
        11
    )));
    assert!(!tool_retained_attachment(17, live, || (
        AgentStatus::Ready,
        false,
        11
    )));
    assert!(!tool_retained_attachment(11, live, || (
        AgentStatus::Ready,
        true,
        11
    )));
    assert!(!tool_retained_attachment(0, live, || (
        AgentStatus::Ready,
        false,
        0
    )));
}
