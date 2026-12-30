#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Retirement needs a named operation and a cutoff strictly beyond an active turn's old head.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == retirement_target_rule(op_id, since, cutoff, active_turn)))]
pub fn retirement_target(op_id: &str, since: u64, cutoff: u64, active_turn: bool) -> bool {
    !op_id.is_empty() && cutoff >= since && (!active_turn || cutoff > since)
}

// Rule — Both admission and any dispatch must fall at or before the retirement cutoff.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == retirement_cutoff_rule(admitted, dispatch, cutoff)))]
pub fn retirement_cutoff(admitted: u64, dispatch: Option<u64>, cutoff: u64) -> bool {
    admitted <= cutoff && !matches!(dispatch, Some(sequence) if sequence > cutoff)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LanePlan {
    Keep,
    Release,
    Corrupt,
}

// Rule — Refuse an out-of-range command order before changing the lane lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_lane_rule(order, last, holds_lease, result)))]
pub fn retirement_lane(order: u64, last: u64, holds_lease: bool) -> LanePlan {
    if order > last {
        LanePlan::Corrupt
    } else if holds_lease {
        LanePlan::Release
    } else {
        LanePlan::Keep
    }
}

// Rule — Dispatched commands never release the unexecuted reserve, and a known missing row needs no write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == retirement_budget_release_rule(dispatched, prefetched)))]
pub fn release_unexecuted(dispatched: bool, prefetched: Option<bool>) -> bool {
    !dispatched && prefetched != Some(false)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BudgetTarget<'a> {
    pub owner: &'a str,
    pub agent: &'a str,
    pub turn: u64,
    pub generation: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredBudget<'a> {
    pub owner: &'a str,
    pub agent: &'a str,
    pub turn: Option<u64>,
    pub generation: Option<u64>,
}

// Rule — A prefetched reservation belongs to the exact retiring Agent, turn and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == retirement_budget_lineage_rule(target, stored)))]
pub fn budget_matches(target: BudgetTarget<'_>, stored: StoredBudget<'_>) -> bool {
    stored.owner == target.owner
        && stored.agent == target.agent
        && stored.turn == Some(target.turn)
        && stored.generation == target.generation
}

// Rule — Preserve the old signed revision in the filter and increment the in-memory record once.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_revision_rule(revision, result)))]
pub fn interrupt_revision(revision: u64) -> Option<(i64, u64)> {
    if revision > i64::MAX as u64 {
        return None;
    }
    Some((revision as i64, revision + 1))
}
