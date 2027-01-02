#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stop_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StopPlan<'a> {
    Hold,
    Pending,
    Dispatch(&'a str),
}

#[allow(clippy::too_many_arguments)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stop_plan_rule(stored_turn, stored_key, fenced, prior_receipt, turn, key, receipt, result)))]
pub fn plan_stop<'a>(
    stored_turn: &str,
    stored_key: &str,
    fenced: bool,
    prior_receipt: Option<&str>,
    turn: &str,
    key: &str,
    receipt: &'a str,
) -> StopPlan<'a> {
    if fenced || turn != stored_turn || key != stored_key {
        return StopPlan::Hold;
    }
    match prior_receipt {
        Some(saved) if saved == receipt => StopPlan::Pending,
        Some(_) => StopPlan::Hold,
        None => StopPlan::Dispatch(receipt),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ExactPromptStop {
    Hold,
    Seal,
    Cancel,
}

// Rule — Stop only the live prompt with the exact request key and claim ordinary cancellation once if it has no sealing binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_prompt_stop_rule(stored_key, requested_key, pending, bound, cancelled, result)))]
pub fn plan_exact_prompt_stop(
    stored_key: Option<&str>,
    requested_key: &str,
    pending: bool,
    bound: bool,
    cancelled: bool,
) -> ExactPromptStop {
    if !pending || !matches!(stored_key, Some(stored) if stored == requested_key) {
        return ExactPromptStop::Hold;
    }
    if bound {
        ExactPromptStop::Seal
    } else if cancelled {
        ExactPromptStop::Hold
    } else {
        ExactPromptStop::Cancel
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FenceTarget<'a> {
    pub turn: &'a str,
    pub incarnation: &'a str,
    pub sequence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fence_matches_rule(&stored, &observed, fenced, receipt, result)))]
pub fn matching_fence<'a>(
    stored: FenceTarget<'_>,
    observed: FenceTarget<'_>,
    fenced: bool,
    receipt: Option<&'a str>,
) -> Option<&'a str> {
    if fenced
        || stored.turn != observed.turn
        || stored.incarnation != observed.incarnation
        || stored.sequence != observed.sequence
    {
        None
    } else {
        receipt
    }
}
