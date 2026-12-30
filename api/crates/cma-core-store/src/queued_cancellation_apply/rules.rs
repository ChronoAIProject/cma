#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WithdrawalObservation {
    Current,
    CheckPrior(u64),
    Stale,
}

// Rule — A retained receipt may recheck only the exact immediately preceding active-turn revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures withdrawal_observation_rule(current, retained, active_turn, observed_revision, live_revision, result)))]
pub fn withdrawal_observation(
    current: bool,
    retained: bool,
    active_turn: bool,
    observed_revision: u64,
    live_revision: u64,
) -> WithdrawalObservation {
    if current {
        WithdrawalObservation::Current
    } else if retained && active_turn && observed_revision.checked_add(1) == Some(live_revision) {
        WithdrawalObservation::CheckPrior(observed_revision)
    } else {
        WithdrawalObservation::Stale
    }
}

// Rule — The completed receipt follows the source order and records its exact pre-cancellation revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_receipt_bounds_rule(source_order, source_revision, result)))]
pub fn revive_receipt_bounds(source_order: u64, source_revision: u64) -> Option<(i64, i64)> {
    if source_order > i64::MAX as u64 || source_revision == 0 {
        return None;
    }
    let prior = source_revision - 1;
    if prior > i64::MAX as u64 {
        return None;
    }
    Some((source_order as i64, prior as i64))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StaleSourceWrite {
    Source,
    Resources,
}

// Rule — The source fence establishes irrevocable progress before the resource fences.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stale_source_writes_rule(result)))]
pub fn stale_source_writes() -> (StaleSourceWrite, StaleSourceWrite) {
    (StaleSourceWrite::Source, StaleSourceWrite::Resources)
}
