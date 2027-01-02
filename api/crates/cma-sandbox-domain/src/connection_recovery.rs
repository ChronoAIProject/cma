//! Decide whether a live Agent may reattach to its retained conversation.

use crate::{lease::MajorOpKind, status::AgentStatus, OpExecPhase};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("connection_recovery_spec.rs");

/// The byte length of one stored conversation ID, whole and without surrounding white space.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ConversationText {
    pub bytes: usize,
    pub trimmed_bytes: usize,
}

/// The operation that an Agent has admitted.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReattachLease {
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
    pub fence: u64,
}

/// The stored fields that allow an Agent to reattach.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReattachAgent {
    pub status: AgentStatus,
    pub conversation: Option<ConversationText>,
    pub runtime_generation: Option<u64>,
    pub stop_requested: bool,
    /// The last operation fence that the Agent allocated.
    pub operation_fence: u64,
    pub lease: Option<ReattachLease>,
}

// Rule — A running Agent without a stop request reattaches to a conversation with a name of at most 512 bytes and a positive generation, while it has no operation or executes the turn of its last fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_reattach_rule(agent, result)))]
pub fn agent_reattaches(agent: &ReattachAgent) -> bool {
    let named = match agent.conversation {
        Some(text) => text.trimmed_bytes > 0 && text.bytes <= 512,
        None => false,
    };
    let generation = match agent.runtime_generation {
        Some(generation) => generation > 0,
        None => false,
    };
    let free = match agent.lease {
        Some(lease) => {
            matches!(lease.kind, MajorOpKind::Turn)
                && matches!(lease.phase, OpExecPhase::Executing)
                && lease.fence == agent.operation_fence
        }
        None => true,
    };
    let running = matches!(
        agent.status,
        AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval
    );
    named && generation && running && !agent.stop_requested && free
}
