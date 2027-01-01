//! Which open commands a scheduler page offers to this worker. Every answer is a hint; the claim decides again.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("discovery_rules_spec.rs");

use super::waiting_rules::{claimable, queue_ended, Waiting, WorkKind};
#[cfg(verus_keep_ghost)]
use super::waiting_rules::{claimable_rule, queue_ended_rule};

// Rule — One discovery page asks for no more Agents than one read of their heads allows.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures discovery_limit_rule(limit, most, allowed)))]
pub fn discovery_limit(limit: u16, most: usize) -> bool {
    limit as usize <= most
}

// Rule — A Stop is open until it is dispatched.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures open_stop_rule(work, open)))]
pub fn open_stop(work: Waiting) -> bool {
    !work.dispatched && matches!(work.kind, WorkKind::Interrupt)
}

// Rule — A follow-up is open while it can be claimed and its queue has not ended.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures open_followup_rule(work, now, open)))]
pub fn open_followup(work: Waiting, now: Option<u64>) -> bool {
    matches!(work.kind, WorkKind::Followup)
        && claimable(work, now)
        && !queue_ended(work.deadline, now)
}

// Rule — The worker of another owner may leave a command to that owner when it was dispatched, when it is an open follow-up, or when it is a Stop for a known turn that can be claimed.
#[cfg_attr(verus_keep_ghost, verus_spec(leaves => ensures deferable_rule(work, target_turn, now, leaves)))]
pub fn deferable(work: Waiting, target_turn: Option<u64>, now: Option<u64>) -> bool {
    if work.dispatched {
        return true;
    }
    match work.kind {
        WorkKind::Followup => open_followup(work, now),
        WorkKind::Interrupt => target_turn.is_some() && claimable(work, now),
        WorkKind::Other => false,
    }
}

// Rule — A command waits for a turn of its Agent when it is not dispatched and is a follow-up, a first message or a Stop.
#[cfg_attr(verus_keep_ghost, verus_spec(waits => ensures waits_for_turn_rule(work, first_message, waits)))]
pub fn waits_for_turn(work: Waiting, first_message: bool) -> bool {
    !work.dispatched && (first_message || !matches!(work.kind, WorkKind::Other))
}

// Rule — The head of an Agent is read for an open follow-up, and for a dispatched command when its rechecks are spaced.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures needs_head_rule(work, recheck, now, read)))]
pub fn needs_head(work: Waiting, recheck: u128, now: Option<u64>) -> bool {
    (recheck != 0 && work.dispatched) || open_followup(work, now)
}

// Rule — The heads of a page are read only when an Agent needs one and rechecks are spaced or ownership is in use.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures reads_heads_rule(agents, recheck, owned, read)))]
pub fn reads_heads(agents: usize, recheck: u128, owned: bool) -> bool {
    agents != 0 && (recheck != 0 || owned)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HeadState {
    Working,
    Live,
    Ended,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct TurnHead<'a> {
    pub agent: &'a str,
    pub state: HeadState,
    pub generation: Option<u64>,
    pub last_sequence: u64,
    pub active_turn: Option<u64>,
}

// Rule — A follow-up is left out while its own Agent works on a turn in a known runtime, and the log of that Agent covers both this turn and the admission of the follow-up.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures running_turn_holds_rule(head, agent, admitted_at, holds)))]
pub fn running_turn_holds(head: TurnHead<'_>, agent: &str, admitted_at: u64) -> bool {
    let running = match (head.generation, head.active_turn) {
        (Some(generation), Some(turn)) => generation > 0 && turn > 0 && turn <= head.last_sequence,
        _ => false,
    };
    running
        && head.agent == agent
        && matches!(head.state, HeadState::Working)
        && head.last_sequence >= admitted_at
}

// Rule — The follow-ups of a live Agent without a turn and without an owner are left to the member that is preferred for its Sandbox, when that is known to be another one.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures idle_head_holds_rule(head, unowned, other_member, holds)))]
pub fn idle_head_holds(head: TurnHead<'_>, unowned: bool, other_member: Option<bool>) -> bool {
    !matches!(head.state, HeadState::Ended)
        && head.active_turn.is_none()
        && unowned
        && matches!(other_member, Some(true))
}
