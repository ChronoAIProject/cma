#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// A captured position belongs to the requested Agent and must match the next requested row.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures captured_sequence_rule(agent, stored, requested, index, sequence, result),
))]
pub fn captured_sequence(
    agent: &str,
    stored: &str,
    requested: &[u64],
    index: usize,
    sequence: u64,
) -> bool {
    agent == stored && index < requested.len() && requested[index] == sequence
}

/// Completion means every requested point was visited exactly once, in order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures captured_sequence_count_rule(requested, observed, result),
))]
pub fn complete_points(requested: usize, observed: usize) -> bool {
    requested == observed
}
