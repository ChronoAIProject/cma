use crate::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::status::AgentStatus;
use cma_types::seconds_from_rfc3339;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_restart_guard_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RestartState<'a> {
    pub status: AgentStatus,
    pub held_lease: Option<&'a ActiveOpLease>,
    pub fence: u64,
    pub agent_id: &'a str,
    pub conversation_id: Option<&'a str>,
    pub runtime_generation: Option<u64>,
    pub active_turn: Option<u64>,
    pub stop_requested: bool,
    pub updated_at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RestartReceipt<'a> {
    pub fence: u64,
    pub effect_key: &'a str,
    pub agent_id: &'a str,
    pub conversation_id: &'a str,
}

/// Accept the original fenced restart receipt for the same retained conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures restart_ready_guard_rule(state, lease, receipt, effect_key, at, ready)))]
pub fn owner_restart_guard(
    state: RestartState<'_>,
    lease: &ActiveOpLease,
    receipt: RestartReceipt<'_>,
    effect_key: &str,
    at: &str,
) -> bool {
    let Some(appended) = seconds_from_rfc3339(at) else {
        return false;
    };
    let Some(held) = state.held_lease else {
        return false;
    };
    let custody = lease.observe();
    matches!(state.status, AgentStatus::Restarting)
        && held.same_retained_custody(lease)
        && state.fence == custody.fence
        && matches!(custody.kind, MajorOpKind::RestartAgent)
        && matches!(custody.phase, OpExecPhase::Executing)
        && custody.fence > 0
        && receipt.fence == custody.fence
        && receipt.effect_key == effect_key
        && receipt.agent_id == state.agent_id
        && state.conversation_id == Some(receipt.conversation_id)
        && match state.runtime_generation {
            Some(generation) => generation != 0,
            None => false,
        }
        && state.active_turn.is_none()
        && !state.stop_requested
        && match seconds_from_rfc3339(state.updated_at) {
            Some(updated) => appended >= updated,
            None => false,
        }
}
