use cma_sandbox_domain::{
    SandboxModelError, agent_transition::settlement::*, status::AgentStatus,
};
use vstd::prelude::*;

verus! {

fn transition_preserves_refusal_order_and_postimage() {
    proof {
        reveal_strlit("owner"); reveal_strlit("operator");
        reveal_strlit("agent.stop_reason"); reveal_strlit("agent.conversation_id");
        reveal_strlit("agent.revision");
    }
    let ready = AgentTransitionEvidence {
        status: AgentStatus::Starting, next: AgentStatus::Ready, revision: 7,
        requested_stop: None, reason: None, has_conversation: true, has_generation: true,
        has_ready_at: false, at: "settled",
    };
    let wrong_reason = agent_transition_frame(AgentTransitionEvidence {
        status: AgentStatus::Deleted, reason: Some("owner"), ..ready
    });
    let no_edge = agent_transition_frame(AgentTransitionEvidence {
        status: AgentStatus::Deleted, has_generation: false, ..ready
    });
    let missing_generation = agent_transition_frame(AgentTransitionEvidence {
        has_generation: false, revision: u64::MAX, ..ready
    });
    let revision_overflow = agent_transition_frame(AgentTransitionEvidence {
        revision: u64::MAX, ..ready
    });
    let stop = AgentTransitionEvidence {
        status: AgentStatus::Stopping, next: AgentStatus::Stopped, reason: Some("owner"),
        requested_stop: Some("owner"), ..ready
    };
    let mismatched = agent_transition_frame(AgentTransitionEvidence {
        requested_stop: Some("operator"), ..stop
    });
    let stopped = agent_transition_frame(stop);
    let already_ready = agent_transition_frame(AgentTransitionEvidence { has_ready_at: true, ..ready });
    let first_ready = agent_transition_frame(ready);
    let deleted = agent_transition_frame(AgentTransitionEvidence {
        status: AgentStatus::Deleting, next: AgentStatus::Deleted, ..ready
    });
    assert(wrong_reason matches Err(SandboxModelError::InvalidValue { field }) && field@ == "agent.stop_reason"@);
    assert(no_edge matches Err(SandboxModelError::InvalidTransition { resource, from, to })
        && resource@ == "agent"@ && from@ == "deleted"@ && to@ == "ready"@);
    assert(missing_generation matches Err(SandboxModelError::InvalidValue { field }) && field@ == "agent.conversation_id"@);
    assert(revision_overflow matches Err(SandboxModelError::InvalidValue { field }) && field@ == "agent.revision"@);
    assert(mismatched matches Err(SandboxModelError::InvalidValue { field }) && field@ == "agent.stop_reason"@);
    assert(already_ready matches Ok(frame) && frame.fields is Keep);
    assert(stopped matches Ok(frame) && frame.fields matches AgentTransitionFields::Stopped { reason } && reason@ == "owner"@);
    assert(deleted matches Ok(frame) && frame.fields is Deleted);
    assert(first_ready matches Ok(frame) && frame.status is Ready && frame.revision == 8 && frame.updated_at@ == "settled"@ && frame.fields is Ready); // checks agent_transition_frame_result with agent_settlement_client::transition_preserves_refusal_order_and_postimage in agent_settlement::checks_agent_refusal_order_and_exact_postimage
}

fn settlement_returns_the_exact_work_changes() {
    let settled = agent_work_settlement::<u64, u64, u64, u64>(45);
    assert(settled.ready_at == 45 && settled.attempts == 0 && settled.lease is None && settled.cleanup_not_before is None && settled.op_lease is None); // checks agent_work_settlement_result with agent_settlement_client::settlement_returns_the_exact_work_changes in agent_settlement::resets_attempts_and_custody_at_the_exact_time
}

}
