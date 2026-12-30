use cma_sandbox_domain::agent_connection_rules::{reconnect_custody, reconnect_incarnation};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_domain::store::AgentStopReason;

#[test]
fn reconnect_uses_original_identity_and_custody() {
    assert_eq!(
        reconnect_incarnation(Some(" c "), Some(3)),
        Some((" c ", 3))
    );
    assert_eq!(reconnect_incarnation(Some("\u{2003}"), Some(3)), None);
    assert_eq!(reconnect_incarnation(Some("c"), Some(0)), None);
    assert_eq!(reconnect_incarnation(None, Some(3)), None);
    assert_eq!(reconnect_incarnation(Some("c"), None), None);
    let last = "é".repeat(256);
    let over = "é".repeat(257);
    assert_eq!(
        reconnect_incarnation(Some(&last), Some(3)),
        Some((last.as_str(), 3))
    );
    assert_eq!(reconnect_incarnation(Some(&over), Some(3)), None);

    let mut lease =
        ActiveOpLease::successor(None, "turn".into(), MajorOpKind::Turn, "owner".into(), 1)
            .unwrap();
    assert!(reconnect_custody(AgentStatus::Ready, None, None, 0));
    assert!(reconnect_custody(
        AgentStatus::Working,
        None,
        Some(&lease),
        lease.op_fence
    ));
    assert!(!reconnect_custody(AgentStatus::Paused, None, None, 0));
    assert!(!reconnect_custody(
        AgentStatus::Ready,
        Some(&AgentStopReason::Owner),
        None,
        0
    ));
    assert!(!reconnect_custody(
        AgentStatus::Working,
        None,
        Some(&lease),
        lease.op_fence + 1
    ));
    lease.phase = OpExecPhase::FencingRollback;
    assert!(!reconnect_custody(
        AgentStatus::Working,
        None,
        Some(&lease),
        lease.op_fence
    ));
    lease.phase = OpExecPhase::Executing;
    lease.op_kind = MajorOpKind::StartAgent;
    assert!(!reconnect_custody(
        AgentStatus::Working,
        None,
        Some(&lease),
        lease.op_fence
    ));
}

#[test]
fn retained_conversation_keeps_original_status_and_turn_requirements() {
    use cma_sandbox_domain::agent_connection_rules::retained_conversation_is_valid as valid;

    assert!(valid(AgentStatus::Failed, true, None, None, None));
    assert!(valid(AgentStatus::Stopped, false, None, None, None));
    assert!(!valid(AgentStatus::Stopped, true, None, None, None));
    assert!(!valid(AgentStatus::Deleted, true, None, None, None));
    assert!(!valid(AgentStatus::Ready, false, None, None, None));
    assert!(valid(AgentStatus::Ready, false, Some("c"), Some(1), None));
    assert!(!valid(
        AgentStatus::Ready,
        false,
        Some("c"),
        Some(1),
        Some(1)
    ));
    assert!(valid(
        AgentStatus::Working,
        true,
        Some("c"),
        Some(1),
        Some(1)
    ));
    assert!(!valid(
        AgentStatus::Working,
        true,
        Some("c"),
        Some(1),
        Some(0)
    ));
    assert!(!valid(AgentStatus::Failed, true, Some("c"), None, None));
    assert!(!valid(AgentStatus::Failed, true, None, Some(1), None));
    assert!(!valid(AgentStatus::Paused, true, Some("c"), Some(0), None));
    assert!(!valid(
        AgentStatus::Paused,
        true,
        Some("\u{2003}"),
        Some(1),
        None
    ));
}
