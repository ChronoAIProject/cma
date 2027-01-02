//! Readiness of a persisted Agent before its Credit Pause cohort settles.

use super::credit_pause_agent_ready;
pub use crate::first_message_shape::FirstMessageDelivery;
use crate::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("drain_agent_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CreditPauseSkillState {
    Pending,
    Installed,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CreditPauseOperationState {
    DispatchFenced,
    WriteConfirmed,
    ExecutionObserved,
    PreWriteFailed,
    RecoveryRequired,
    RuntimeLost,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CreditPauseAgentFacts<'a> {
    pub status: AgentStatus,
    pub turn: Option<u64>,
    pub timeout: bool,
    pub operation_lease: bool,
    pub cleanup_count: usize,
    pub cleanup_not_before: Option<&'a str>,
    pub latest_skill: Option<CreditPauseSkillState>,
    pub requested_stop: bool,
    pub operation: Option<CreditPauseOperationState>,
    pub first_message: Option<FirstMessageDelivery>,
}

// Rule — Qualify the exact work, turn, write and first-message state of an Agent before Credit Pause.
#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures credit_pause_drain_agent_result(facts, ready)))]
pub fn credit_pause_drain_agent(facts: &CreditPauseAgentFacts<'_>) -> bool {
    let settled = !facts.operation_lease
        && facts.cleanup_count == 0
        && facts.cleanup_not_before.is_none()
        && !matches!(facts.latest_skill, Some(CreditPauseSkillState::Pending));
    let unresolved = matches!(
        facts.operation,
        Some(
            CreditPauseOperationState::DispatchFenced | CreditPauseOperationState::RecoveryRequired
        )
    );
    let first_message = matches!(
        facts.first_message,
        Some(
            FirstMessageDelivery::DispatchFenced
                | FirstMessageDelivery::WriteConfirmed
                | FirstMessageDelivery::ExecutionObserved
                | FirstMessageDelivery::RecoveryRequired
        )
    );
    credit_pause_agent_ready(
        facts.status,
        facts.turn,
        facts.timeout,
        settled,
        facts.requested_stop,
        unresolved,
        first_message,
    )
}
