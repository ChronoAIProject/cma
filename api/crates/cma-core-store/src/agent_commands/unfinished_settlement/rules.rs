//! Which commands, Agent and budget a settlement of interrupted work may end.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A settlement needs a readable time and a cutoff that is not before the stored history. The cutoff of a running turn is later than that history.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures settlement_cutoff_rule(readable_time, cutoff, last_seq, in_turn, valid)))]
pub fn cutoff_is_valid(readable_time: bool, cutoff: u64, last_seq: u64, in_turn: bool) -> bool {
    readable_time && cutoff >= last_seq && !(in_turn && cutoff == last_seq)
}

/// The identity that an Agent keeps for its whole life.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AgentIdentity<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub created_at: &'a str,
}

// Rule — The stored Agent must be the interrupted one, its history must end at the cutoff and no turn may run.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures settled_agent_rule(stored, interrupted, last_seq, cutoff, in_turn, settled)))]
pub fn agent_is_settled(
    stored: AgentIdentity<'_>,
    interrupted: AgentIdentity<'_>,
    last_seq: u64,
    cutoff: u64,
    in_turn: bool,
) -> bool {
    stored.owner == interrupted.owner
        && stored.sandbox == interrupted.sandbox
        && stored.created_at == interrupted.created_at
        && last_seq == cutoff
        && !in_turn
}

// Rule — A command belongs to the settlement only when it was admitted and dispatched no later than the cutoff.
#[cfg_attr(verus_keep_ghost, verus_spec(inside => ensures command_cutoff_rule(admitted, dispatched, cutoff, inside)))]
pub fn command_is_inside_cutoff(admitted: u64, dispatched: Option<u64>, cutoff: u64) -> bool {
    admitted <= cutoff
        && match dispatched {
            Some(sequence) => sequence <= cutoff,
            None => true,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnfinishedKind {
    Admitted,
    PendingStartup,
    Queued,
    Running,
}

// Rule — Every unfinished status counts under one heading. A waiting action and the older name of a running command count as running, and any other status is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(kind => ensures unfinished_kind_rule(status, kind)))]
pub fn unfinished_kind(status: &str) -> Option<UnfinishedKind> {
    if status == "admitted" {
        Some(UnfinishedKind::Admitted)
    } else if status == "pending_startup" {
        Some(UnfinishedKind::PendingStartup)
    } else if status == "queued" {
        Some(UnfinishedKind::Queued)
    } else if status == "in_progress" || status == "running" || status == "waiting_action" {
        Some(UnfinishedKind::Running)
    } else {
        None
    }
}

// Rule — The receipt of the first message is checked only when the interrupted turn was its own and the stored Agent calls it failed.
#[cfg_attr(verus_keep_ghost, verus_spec(interrupted => ensures first_message_interruption_rule(turn, first_turn, failed, interrupted)))]
pub fn first_message_was_interrupted(
    turn: Option<u64>,
    first_turn: Option<u64>,
    failed: bool,
) -> bool {
    match (turn, first_turn) {
        (Some(turn), Some(first)) => turn == first && failed,
        _ => false,
    }
}

// Rule — The lane loses its lease only when the lease was held for the interrupted command.
#[cfg_attr(verus_keep_ghost, verus_spec(ends => ensures lane_lease_end_rule(held_for, command, ends)))]
pub fn lane_lease_ends(held_for: Option<&str>, command: &str) -> bool {
    match held_for {
        Some(held_for) => held_for == command,
        None => false,
    }
}

/// The turn that a model budget was reserved for.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BudgetedTurn<'a> {
    pub owner: &'a str,
    pub agent: &'a str,
    pub turn: Option<u64>,
    pub generation: Option<u64>,
}

// Rule — A turn budget may be settled only when it names the same owner, Agent, turn and runtime generation.
#[cfg_attr(verus_keep_ghost, verus_spec(names => ensures budgeted_turn_rule(stored, interrupted, names)))]
pub fn budget_names_turn(stored: BudgetedTurn<'_>, interrupted: BudgetedTurn<'_>) -> bool {
    stored.owner == interrupted.owner
        && stored.agent == interrupted.agent
        && same_number(stored.turn, interrupted.turn)
        && same_number(stored.generation, interrupted.generation)
}

// Rule — Two optional numbers are the same when both are absent or both hold the same value.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_number_rule(left, right, same)))]
pub fn same_number(left: Option<u64>, right: Option<u64>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left == right,
        (None, None) => true,
        _ => false,
    }
}
