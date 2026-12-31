//! Exact comparison of a timeout with the Agent turn that it was admitted for.
use super::approval_checks::{hex, identifier};
use crate::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("identity_spec.rs");

/// The three fields that name one Agent incarnation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct AgentIncarnation<'a> {
    pub agent_id: &'a str,
    pub creation_key: &'a str,
    pub creation_fingerprint: &'a str,
}

/// The turn that a timeout was admitted for.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct TimeoutTurn<'a> {
    pub turn_sequence: u64,
    pub runtime_generation: u64,
    pub conversation_id: &'a str,
}

/// What the Agent row says about its current turn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct ObservedTurn<'a> {
    pub active_turn: Option<u64>,
    pub runtime_generation: Option<u64>,
    pub conversation_id: Option<&'a str>,
    pub status: AgentStatus,
    pub stop_requested: bool,
}

/// Dispatch fields that are checked beside the incarnation and the turn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct TimeoutDispatch<'a> {
    pub command_id: &'a str,
    pub operation_sequence: u64,
    pub runtime_boot: &'a str,
    pub prompt_id: &'a str,
}

// Rule — A binding names bounded text, 64 and 32 hex digits, positive counters and the prompt of its own turn.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures timeout_binding_rule(agent, turn, dispatch, expected_prompt, valid),
))]
pub fn timeout_binding_valid(
    agent: AgentIncarnation<'_>,
    turn: TimeoutTurn<'_>,
    dispatch: TimeoutDispatch<'_>,
    expected_prompt: &str,
) -> bool {
    identifier(agent.agent_id, 256)
        && identifier(dispatch.command_id, 256)
        && identifier(agent.creation_key, 256)
        && hex(agent.creation_fingerprint, 64)
        && hex(dispatch.runtime_boot, 32)
        && identifier(turn.conversation_id, 1024)
        && turn.runtime_generation != 0
        && turn.turn_sequence != 0
        && dispatch.operation_sequence != 0
        && dispatch.prompt_id == expected_prompt
}

// Rule — Two incarnations are the same only when all three fields agree.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_incarnation_rule(left, right, same)))]
pub fn same_incarnation(left: AgentIncarnation<'_>, right: AgentIncarnation<'_>) -> bool {
    left.agent_id == right.agent_id
        && left.creation_key == right.creation_key
        && left.creation_fingerprint == right.creation_fingerprint
}

// Rule — A timeout applies only to its own incarnation, turn, runtime and conversation while the Agent works or waits and nobody asked it to stop.
#[cfg_attr(verus_keep_ghost, verus_spec(active =>
    ensures active_timeout_turn_rule(bound, turn, agent, observed, active),
))]
pub fn active_timeout_turn(
    bound: AgentIncarnation<'_>,
    turn: TimeoutTurn<'_>,
    agent: AgentIncarnation<'_>,
    observed: ObservedTurn<'_>,
) -> bool {
    let same_turn = match observed.active_turn {
        Some(active) => active == turn.turn_sequence,
        None => false,
    };
    let same_runtime = match observed.runtime_generation {
        Some(generation) => generation == turn.runtime_generation,
        None => false,
    };
    let same_conversation = match observed.conversation_id {
        Some(conversation) => conversation == turn.conversation_id,
        None => false,
    };
    same_incarnation(bound, agent)
        && same_turn
        && same_runtime
        && same_conversation
        && matches!(
            observed.status,
            AgentStatus::Working | AgentStatus::WaitingApproval
        )
        && !observed.stop_requested
}
