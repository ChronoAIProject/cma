//! What one bounded commit means for its caller.
use cma_kit_mongo::transactions::CommitResolution;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommitResult<E> {
    Stored,
    /// The transaction may have been committed. It is never reported as refused.
    Unknown,
    /// Another writer was first. Nothing was committed.
    Conflict,
    Failed(E),
}

/// A refused commit keeps its error. A commit without a reply stays unknown.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures writer_commit_result_rule(outcome, result)))]
pub fn commit_result<E>(outcome: CommitResolution<E>) -> CommitResult<E> {
    match outcome {
        CommitResolution::Committed => CommitResult::Stored,
        CommitResolution::Unknown(_) => CommitResult::Unknown,
        CommitResolution::Retry(_) => CommitResult::Conflict,
        CommitResolution::Failed(error) => CommitResult::Failed(error),
    }
}
