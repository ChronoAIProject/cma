use cma_sandbox_domain::agent_transition::{
    plan_agent_transition, AgentTransitionStamp, AgentTransitionState,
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
