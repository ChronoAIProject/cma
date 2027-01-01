use crate::provenance_records::AgentOrigin;
use crate::status::AgentStatus;
use crate::store::AgentStopReason;
use cma_types::nonblank;
use crate::SandboxModelError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_transition_spec.rs");

/// Fields read before applying the existing Agent lifecycle transition.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AgentTransitionState<'a> {
    pub status: AgentStatus,
    pub requested_stop_reason: Option<&'a AgentStopReason>,
    pub conversation_id: Option<&'a str>,
    pub runtime_generation: Option<u64>,
    pub ready_at: Option<&'a str>,
    pub revision: u64,
}

/// Select the optional stamp written alongside the status and revision.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentTransitionStamp {
    Keep,
    FirstReady,
    Stopped,
    Deleted,
}

/// Validate stop intent, status edge, Ready context and revision in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_transition_plan_rule(state, next, reason, result)))]
pub fn plan_agent_transition(
    state: AgentTransitionState<'_>,
    next: AgentStatus,
    reason: Option<&AgentStopReason>,
) -> Result<(AgentStatus, u64, AgentTransitionStamp), SandboxModelError> {
    let stopping = matches!(next, AgentStatus::Stopped);
    if stopping != reason.is_some()
        || (stopping
            && matches!((state.requested_stop_reason, reason), (Some(requested), Some(actual))
                if requested.as_str() != actual.as_str()))
    {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.stop_reason",
        });
    }
    let status = state.status.transition(next)?;
    if matches!(next, AgentStatus::Ready)
        && (state.conversation_id.is_none() || state.runtime_generation.is_none())
    {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.conversation_id",
        });
    }
    let Some(revision) = state.revision.checked_add(1) else {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.revision",
        });
    };
    let stamp = match next {
        AgentStatus::Ready if state.ready_at.is_none() => AgentTransitionStamp::FirstReady,
        AgentStatus::Stopped => AgentTransitionStamp::Stopped,
        AgentStatus::Deleted => AgentTransitionStamp::Deleted,
        _ => AgentTransitionStamp::Keep,
    };
    Ok((status, revision, stamp))
}

/// Presence of the retained Agent fields consulted before startup rollback.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct AgentRuntimeEffects {
    pub work_receipts: bool,
    pub cleanup_debt: bool,
    pub resolved_skills: bool,
    pub warm_conversation_id: bool,
    pub live_skills: bool,
    pub conversation_id: bool,
    pub runtime_generation: bool,
    pub active_turn: bool,
    pub operation: bool,
    pub queued_messages: bool,
    pub ready_at: bool,
}

/// Permit the effect-free lifecycle path only when all retained evidence fields are empty.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_runtime_effects_rule(origin, effects, result)))]
pub fn no_agent_runtime_effects(origin: &AgentOrigin, effects: AgentRuntimeEffects) -> bool {
    matches!(origin, AgentOrigin::Lifecycle { .. })
        && !effects.work_receipts
        && !effects.cleanup_debt
        && !effects.resolved_skills
        && !effects.warm_conversation_id
        && !effects.live_skills
        && !effects.conversation_id
        && !effects.runtime_generation
        && !effects.active_turn
        && !effects.operation
        && !effects.queued_messages
        && !effects.ready_at
}

/// Rule — Only a starting Agent with a stated class and detail can fail.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_failure_rule(status, class, detail, result)))]
pub fn admit_agent_failure(
    status: AgentStatus,
    class: &str,
    detail: &str,
) -> Result<AgentStatus, SandboxModelError> {
    if !matches!(status, AgentStatus::Starting) || !nonblank(class) || !nonblank(detail) {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.failure",
        });
    }
    status.transition(AgentStatus::Failed)
}

/// Rule — A changed Agent gets the next revision. The last possible revision is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_revision_rule(revision, result)))]
pub fn next_agent_revision(revision: u64) -> Result<u64, SandboxModelError> {
    match revision.checked_add(1) {
        Some(next) => Ok(next),
        None => Err(SandboxModelError::InvalidValue {
            field: "agent.revision",
        }),
    }
}
