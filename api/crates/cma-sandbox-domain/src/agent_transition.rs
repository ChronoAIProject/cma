//! Decide whether a starting Agent has runtime effects and how it fails.

use crate::SandboxModelError;
use crate::status::AgentStatus;
use cma_types::nonblank;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_transition_spec.rs");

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

/// Rule — Only an Agent of a lifecycle reservation without any retained evidence has no runtime effects.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_runtime_effects_rule(lifecycle_origin, effects, result)))]
pub fn no_agent_runtime_effects(lifecycle_origin: bool, effects: AgentRuntimeEffects) -> bool {
    lifecycle_origin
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

/// Rule — An invalid failure changes nothing. An admitted failure is written
/// even when its revision cannot advance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_failure_write_result(status, class, detail, revision, result)))]
pub fn agent_failure_write(
    status: AgentStatus,
    class: &str,
    detail: &str,
    revision: u64,
) -> Result<(AgentStatus, Result<u64, SandboxModelError>), SandboxModelError> {
    let failed = admit_agent_failure(status, class, detail)?;
    Ok((failed, next_agent_revision(revision)))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AgentWorkSettlement<L> {
    pub ready_at: String,
    pub attempts: u32,
    pub lease: Option<L>,
    pub cleanup_not_before: Option<String>,
    pub op_lease: Option<crate::lease::ActiveOpLease>,
}

/// Rule — Settle the work clock and release only the ordinary and numbered work custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_work_settlement_result(ready_at, result)))]
pub fn agent_work_settlement<L>(ready_at: String) -> AgentWorkSettlement<L> {
    AgentWorkSettlement {
        ready_at,
        attempts: 0,
        lease: None,
        cleanup_not_before: None,
        op_lease: None,
    }
}
