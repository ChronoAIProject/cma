#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Lineage<'a> {
    pub agent: &'a str,
    pub created_at: &'a str,
    pub owner: &'a str,
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub worktree: &'a str,
    pub creation_worktree: &'a str,
}

// Rule — A bound command can use only the requested Agent's exact captured incarnation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == bound_response_lineage_rule(bound_agent, requested, snapshot)))]
pub fn binding_matches(bound_agent: &str, requested: Lineage<'_>, snapshot: Lineage<'_>) -> bool {
    bound_agent == requested.agent
        && snapshot.agent == requested.agent
        && snapshot.created_at == requested.created_at
        && snapshot.owner == requested.owner
        && snapshot.workspace == requested.workspace
        && snapshot.sandbox == requested.sandbox
        && snapshot.worktree == requested.worktree
        && snapshot.creation_worktree == requested.creation_worktree
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WindowPlan {
    Untrusted,
    HeaderOnly,
    Conflict,
    Read { turn: u64, after: u64, limit: u64 },
}

// Rule — Trusted reads use a valid turn and stay in the captured head and row window budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures response_window_plan_rule(verified_prefix, turn, head, distance, result)))]
pub fn response_window_plan(
    verified_prefix: bool,
    turn: Option<u64>,
    head: u64,
    distance: u64,
) -> WindowPlan {
    if !verified_prefix {
        return WindowPlan::Untrusted;
    }
    let Some(turn) = turn else {
        return WindowPlan::HeaderOnly;
    };
    if turn == 0 || turn > head {
        return WindowPlan::Conflict;
    }
    let budget = turn.saturating_add(distance);
    let limit = if head < budget { head } else { budget };
    WindowPlan::Read {
        turn,
        after: turn - 1,
        limit,
    }
}

// Rule — A missing next turn ends the response only after scanning through the whole head.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures response_window_end_rule(next_turn, limit, head, result)))]
pub fn response_window_end(next_turn: Option<u64>, limit: u64, head: u64) -> Option<u64> {
    match next_turn {
        Some(found) => Some(found),
        None if limit == head => Some(limit),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WindowWitness {
    MissingModel,
    Conflict,
    Verified,
}

// Rule — Verify the retained model on the requested turn before checking its next-turn witness.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures response_window_witness_rule(turn, modelled_first, next_turn, last_turn, result)))]
pub fn response_window_witness(
    turn: u64,
    modelled_first: Option<u64>,
    next_turn: Option<u64>,
    last_turn: Option<u64>,
) -> WindowWitness {
    if modelled_first != Some(turn) {
        WindowWitness::MissingModel
    } else if next_turn.is_some() && next_turn != last_turn {
        WindowWitness::Conflict
    } else {
        WindowWitness::Verified
    }
}

// Rule — A window is read only by the bounded reader and only for a selected Agent. The selection is asked only when the reader is on.
#[cfg_attr(verus_keep_ghost, verus_spec(open =>
    requires bounded ==> selected.requires(()),
        window_selection_answers_once(bounded, selected),
    ensures response_window_gate_rule(bounded, selected, open),
))]
pub fn response_window_open(bounded: bool, selected: impl FnOnce() -> bool) -> bool {
    bounded && selected()
}
