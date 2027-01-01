//! Decisions that finish an execution erasure transaction.

use cma_kit_mongo::transactions::CommitResolution;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("removal_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(abort =>
    ensures erasure_abort_removal_rule(result, abort),
))]
pub fn abort_removal<T, E>(result: &Result<T, E>) -> bool {
    result.is_err()
}

#[cfg_attr(verus_keep_ghost, verus_spec(confirmed =>
    ensures erasure_companion_commit_rule(outcome, removed, confirmed),
))]
pub fn confirmed_removal<E, T>(outcome: CommitResolution<E>, removed: T) -> Option<T> {
    match outcome {
        CommitResolution::Committed => Some(removed),
        _ => None,
    }
}
