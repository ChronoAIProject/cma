use cma_sandbox_domain::provenance_records::AgentOrigin;
use cma_sandbox_domain::agent_transition::{
    admit_agent_failure, next_agent_revision, no_agent_runtime_effects, AgentRuntimeEffects,
};
use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_domain::SandboxModelError;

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
    let lifecycle = AgentOrigin::Lifecycle {
        operation_id: "launch".into(),
    };
    assert!(no_agent_runtime_effects(&lifecycle, NONE));
    assert!(!no_agent_runtime_effects(&AgentOrigin::Manual, NONE));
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
        assert!(!no_agent_runtime_effects(&lifecycle, effects));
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
