//! Transition frames for the Agent and its durable work state.

use super::next_agent_revision;
use crate::{status::AgentStatus, SandboxModelError};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("settlement_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct AgentTransitionEvidence<'a> {
    pub status: AgentStatus,
    pub next: AgentStatus,
    pub revision: u64,
    pub requested_stop: Option<&'a str>,
    pub reason: Option<&'a str>,
    pub has_conversation: bool,
    pub has_generation: bool,
    pub has_ready_at: bool,
    pub at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentTransitionFields<'a> {
    Keep,
    Ready,
    Stopped { reason: &'a str },
    Deleted,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AgentTransitionFrame<'a> {
    pub status: AgentStatus,
    pub revision: u64,
    pub updated_at: &'a str,
    pub fields: AgentTransitionFields<'a>,
}

// Rule — Check stop reason, status edge, Ready evidence and revision in order, then return the exact Agent changes.
#[cfg_attr(verus_keep_ghost, verus_spec(frame => ensures agent_transition_frame_result(evidence, frame)))]
pub fn agent_transition_frame(
    evidence: AgentTransitionEvidence<'_>,
) -> Result<AgentTransitionFrame<'_>, SandboxModelError> {
    let stopped = matches!(evidence.next, AgentStatus::Stopped);
    if stopped != evidence.reason.is_some()
        || (stopped
            && matches!(evidence.requested_stop, Some(requested)
                if !matches!(evidence.reason, Some(reason) if reason == requested)))
    {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.stop_reason",
        });
    }
    let status = evidence.status.transition(evidence.next)?;
    if matches!(status, AgentStatus::Ready)
        && (!evidence.has_conversation || !evidence.has_generation)
    {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.conversation_id",
        });
    }
    let revision = next_agent_revision(evidence.revision)?;
    let fields = match (status, evidence.reason) {
        (AgentStatus::Ready, _) if !evidence.has_ready_at => AgentTransitionFields::Ready,
        (AgentStatus::Stopped, Some(reason)) => AgentTransitionFields::Stopped { reason },
        (AgentStatus::Deleted, _) => AgentTransitionFields::Deleted,
        _ => AgentTransitionFields::Keep,
    };
    Ok(AgentTransitionFrame {
        status,
        revision,
        updated_at: evidence.at,
        fields,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentWorkSettlement<T, L, N, O> {
    pub ready_at: T,
    pub attempts: u32,
    pub lease: Option<L>,
    pub cleanup_not_before: Option<N>,
    pub op_lease: Option<O>,
}

// Rule — Set the exact ready time and clear attempts, custody and the cleanup floor when work settles.
#[cfg_attr(verus_keep_ghost, verus_spec(settlement => ensures
    agent_work_settlement_result(ready_at, settlement),
))]
pub fn agent_work_settlement<T, L, N, O>(ready_at: T) -> AgentWorkSettlement<T, L, N, O> {
    AgentWorkSettlement {
        ready_at,
        attempts: 0,
        lease: None,
        cleanup_not_before: None,
        op_lease: None,
    }
}
