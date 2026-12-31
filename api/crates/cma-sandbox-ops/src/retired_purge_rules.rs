//! Result handling for the retired Sandbox purge sweep.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retired_purge_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetiredPurgeOutcome {
    Purged,
    Deferred,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PurgeFailure {
    Conflict,
    NotFound,
    Other,
}

// Rule — A completed purge contributes one Sandbox. A deferred purge contributes zero.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retired_purge_count_rule(outcome, result)))]
pub fn retired_purge_count(outcome: RetiredPurgeOutcome) -> usize {
    match outcome {
        RetiredPurgeOutcome::Purged => 1,
        RetiredPurgeOutcome::Deferred => 0,
    }
}

// Rule — Keep the first unexpected failure. A lost claim or absent Sandbox never becomes the sweep error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures remember_purge_failure_rule(failure, saw_error, result)))]
pub fn remember_purge_failure(failure: PurgeFailure, saw_error: bool) -> bool {
    matches!(failure, PurgeFailure::Other) && !saw_error
}
