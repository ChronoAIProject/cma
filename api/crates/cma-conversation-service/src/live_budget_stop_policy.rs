//! Preserve the exact observed budget stop through the live attachment write guard.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("live_budget_stop_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BudgetStopStamp<'a> {
    pub agent: &'a str,
    pub generation: u64,
    pub turn: u64,
    pub reason: isize,
}

// Rule — The stop belongs to the requested Agent and Runtime generation.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures budget_stop_scope_rule(agent, generation, stop, current)))]
pub fn budget_stop_scope(agent: &str, generation: u64, stop: BudgetStopStamp<'_>) -> bool {
    stop.agent == agent && stop.generation == generation
}

// Rule — The reread must retain all four fields of the original budget stop.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures budget_stop_retained_rule(expected, observed, current)))]
pub fn budget_stop_retained(
    expected: BudgetStopStamp<'_>, observed: Option<BudgetStopStamp<'_>>,
) -> bool {
    let Some(observed) = observed else {
        return false;
    };
    budget_stop_scope(expected.agent, expected.generation, observed)
        && expected.turn == observed.turn
        && expected.reason == observed.reason
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BudgetStopObservation<T> {
    Observed(T),
    Retry,
    Unavailable,
}

// Rule — Keep the exact found stop, poll again on absence and record observation failure separately.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures budget_stop_observation_rule(&result, &next)))]
pub fn budget_stop_observation<T, Error>(result: Result<Option<T>, Error>) -> BudgetStopObservation<T> {
    match result {
        Ok(Some(stop)) => BudgetStopObservation::Observed(stop),
        Ok(None) => BudgetStopObservation::Retry,
        Err(_) => BudgetStopObservation::Unavailable,
    }
}

// Rule — Read and retain the live input only for a stop from the current Agent and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(input =>
    requires budget_stop_scope_matches(agent, generation, stop) ==> read.requires(()),
    ensures budget_stop_current_input_rule(agent, generation, stop, read, input)
))]
pub fn budget_stop_current_input<Input>(
    agent: &str,
    generation: u64,
    stop: BudgetStopStamp<'_>,
    read: impl FnOnce() -> Option<Input>,
) -> Option<Input> {
    if budget_stop_scope(agent, generation, stop) {
        read()
    } else {
        None
    }
}
