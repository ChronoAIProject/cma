use crate::first_message_shape::valid_first_message_text;
use crate::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::status::AgentStatus;
use crate::store::AgentStopReason;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_connection_rules_spec.rs");

/// Recover the exact conversation and positive runtime generation from the stored pair.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconnect_incarnation_rule(conversation, generation, result)))]
pub fn reconnect_incarnation(
    conversation: Option<&str>,
    generation: Option<u64>,
) -> Option<(&str, u64)> {
    let (Some(id), Some(generation)) = (conversation, generation) else {
        return None;
    };
    if valid_first_message_text(id, 512) && generation > 0 {
        Some((id, generation))
    } else {
        None
    }
}

/// Qualify ordinary attachment recovery against the original work authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconnect_custody_rule(status, stop, lease, fence, result)))]
pub fn reconnect_custody(
    status: AgentStatus,
    stop: Option<&AgentStopReason>,
    lease: Option<&ActiveOpLease>,
    fence: u64,
) -> bool {
    if !matches!(
        status,
        AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval
    ) || stop.is_some()
    {
        return false;
    }
    match lease {
        None => true,
        Some(lease) => {
            let held = lease.observe();
            matches!(held.kind, MajorOpKind::Turn)
                && matches!(held.phase, OpExecPhase::Executing)
                && held.fence == fence
        }
    }
}

/// Validate the retained conversation pair and the status-specific active turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_conversation_rule(status, previously_ready, conversation, generation, active_turn, result)))]
pub fn retained_conversation_is_valid(
    status: AgentStatus,
    previously_ready: bool,
    conversation: Option<&str>,
    generation: Option<u64>,
    active_turn: Option<u64>,
) -> bool {
    let requires_identity = matches!(
        status,
        AgentStatus::Ready
            | AgentStatus::Working
            | AgentStatus::WaitingApproval
            | AgentStatus::Paused
    ) || (matches!(status, AgentStatus::Stopped | AgentStatus::Deleted)
        && previously_ready);
    let valid_identity = match (conversation, generation) {
        (None, None) => !requires_identity,
        _ => reconnect_incarnation(conversation, generation).is_some(),
    };
    valid_identity
        && match active_turn {
            None => true,
            Some(turn) => turn != 0 && !matches!(status, AgentStatus::Ready),
        }
}
