use cma_sandbox_domain::SandboxModelError;
use cma_sandbox_domain::agent_transition::{
    AgentRuntimeEffects, admit_agent_failure, next_agent_revision, no_agent_runtime_effects,
};
use cma_sandbox_domain::status::AgentStatus;

const NONE: AgentRuntimeEffects = AgentRuntimeEffects {
    work_receipts: false,
    cleanup_debt: false,
    resolved_skills: false,
    warm_conversation_id: false,
    live_skills: false,
    conversation_id: false,
    runtime_generation: false,
    active_turn: false,
    operation: false,
    queued_messages: false,
    ready_at: false,
};

#[test]
fn one_retained_effect_is_enough() {
    assert!(no_agent_runtime_effects(true, NONE));
    assert!(!no_agent_runtime_effects(false, NONE));
    type Change = fn(&mut AgentRuntimeEffects);
    let changes: [Change; 11] = [
        |effects| effects.work_receipts = true,
        |effects| effects.cleanup_debt = true,
        |effects| effects.resolved_skills = true,
        |effects| effects.warm_conversation_id = true,
        |effects| effects.live_skills = true,
        |effects| effects.conversation_id = true,
        |effects| effects.runtime_generation = true,
        |effects| effects.active_turn = true,
        |effects| effects.operation = true,
        |effects| effects.queued_messages = true,
        |effects| effects.ready_at = true,
    ];
    for change in changes {
        let mut effects = NONE;
        change(&mut effects);
        assert!(!no_agent_runtime_effects(true, effects));
    }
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

#[test]
fn admitted_failure_keeps_its_partial_write_on_revision_overflow() {
    use cma_sandbox_domain::agent_transition::agent_failure_write;

    let with_invalid_status = agent_failure_write(AgentStatus::Ready, "class", "detail", u64::MAX);
    let with_blank_reason = agent_failure_write(AgentStatus::Starting, "class", " ", u64::MAX);
    let overflow = agent_failure_write(AgentStatus::Starting, "class", "detail", u64::MAX);
    let advanced = agent_failure_write(AgentStatus::Starting, "class", "detail", 7);
    assert_eq!(
        with_invalid_status,
        Err(SandboxModelError::invalid_value("agent.failure"))
    );
    assert_eq!(
        with_blank_reason,
        Err(SandboxModelError::invalid_value("agent.failure"))
    );
    assert_eq!(
        overflow,
        Ok((
            AgentStatus::Failed,
            Err(SandboxModelError::invalid_value("agent.revision"))
        ))
    );
    assert_eq!(advanced, Ok((AgentStatus::Failed, Ok(8))));
}

#[test]
fn settle_clears_custody_and_preserves_the_supplied_time() {
    use cma_sandbox_domain::agent_transition::agent_work_settlement;

    let settled = agent_work_settlement::<String>("exact time".into());
    assert_eq!(settled.ready_at, "exact time");
    assert_eq!(settled.attempts, 0);
    assert!(settled.lease.is_none());
    assert!(settled.cleanup_not_before.is_none());
    assert!(settled.op_lease.is_none());
}
