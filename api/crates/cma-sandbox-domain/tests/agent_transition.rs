use cma_sandbox_domain::agent_transition::{
    admit_agent_failure, next_agent_revision, plan_agent_transition, AgentTransitionStamp,
    AgentTransitionState,
};
use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_domain::store::AgentStopReason;
use cma_sandbox_domain::SandboxModelError;

#[test]
fn ready_checks_context_after_edge_and_before_revision() {
    let state = || AgentTransitionState {
        status: AgentStatus::Restarting,
        requested_stop_reason: None,
        conversation_id: Some("retained"),
        runtime_generation: Some(4),
        ready_at: Some("earlier"),
        revision: 6,
    };
    assert_eq!(
        plan_agent_transition(state(), AgentStatus::Ready, None),
        Ok((AgentStatus::Ready, 7, AgentTransitionStamp::Keep))
    );
    let mut no_ready = state();
    no_ready.ready_at = None;
    assert_eq!(
        plan_agent_transition(no_ready, AgentStatus::Ready, None),
        Ok((AgentStatus::Ready, 7, AgentTransitionStamp::FirstReady))
    );
    let mut invalid = state();
    invalid.runtime_generation = None;
    invalid.revision = u64::MAX;
    assert_eq!(
        plan_agent_transition(invalid, AgentStatus::Ready, None),
        Err(SandboxModelError::invalid_value("agent.conversation_id"))
    );
    let mut overflow = state();
    overflow.revision = u64::MAX;
    assert_eq!(
        plan_agent_transition(overflow, AgentStatus::Ready, None),
        Err(SandboxModelError::invalid_value("agent.revision"))
    );
    let mut wrong_status = state();
    wrong_status.status = AgentStatus::Deleted;
    wrong_status.conversation_id = None;
    assert_eq!(
        plan_agent_transition(wrong_status, AgentStatus::Ready, None),
        Err(SandboxModelError::InvalidTransition {
            resource: "agent",
            from: "deleted",
            to: "ready",
        })
    );
    let owner = AgentStopReason::Owner;
    let operator = AgentStopReason::Operator;
    let mut wrong_reason = state();
    wrong_reason.status = AgentStatus::Deleted;
    wrong_reason.requested_stop_reason = Some(&owner);
    assert_eq!(
        plan_agent_transition(wrong_reason, AgentStatus::Stopped, Some(&operator)),
        Err(SandboxModelError::invalid_value("agent.stop_reason"))
    );
    let mut stopped = state();
    stopped.requested_stop_reason = Some(&owner);
    assert_eq!(
        plan_agent_transition(stopped, AgentStatus::Stopped, Some(&owner)),
        Ok((AgentStatus::Stopped, 7, AgentTransitionStamp::Stopped))
    );
    let mut deleted = state();
    deleted.status = AgentStatus::Deleting;
    assert_eq!(
        plan_agent_transition(deleted, AgentStatus::Deleted, None),
        Ok((AgentStatus::Deleted, 7, AgentTransitionStamp::Deleted))
    );
}

#[test]
fn only_a_starting_agent_with_a_stated_reason_fails() {
    let refusal = Err(SandboxModelError::invalid_value("agent.failure"));
    assert_eq!(
        admit_agent_failure(AgentStatus::Starting, "class", "detail"),
        Ok(AgentStatus::Failed)
    );
    for (class, detail) in [("", "detail"), (" \t", "detail"), ("class", "\u{2003}")] {
        assert_eq!(
            admit_agent_failure(AgentStatus::Starting, class, detail),
            refusal
        );
    }
    for status in [
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::Stopping,
        AgentStatus::Failed,
        AgentStatus::Deleted,
    ] {
        assert_eq!(admit_agent_failure(status, "class", "detail"), refusal);
    }
}

#[test]
fn the_last_revision_cannot_advance() {
    assert_eq!(next_agent_revision(0), Ok(1));
    assert_eq!(next_agent_revision(u64::MAX - 1), Ok(u64::MAX));
    assert_eq!(
        next_agent_revision(u64::MAX),
        Err(SandboxModelError::invalid_value("agent.revision"))
    );
}
