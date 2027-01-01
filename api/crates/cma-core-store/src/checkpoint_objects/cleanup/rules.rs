//! How a cleanup counts its steps, ends its transaction and reads a hold.

use cma_kit_mongo::transactions::CommitResolution;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What the steps of one cleanup have done so far.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct CleanupTally<E> {
    pub completed: usize,
    pub first_failure: Option<E>,
}

impl<E> CleanupTally<E> {
    // formal: no decision — Start without a completed step and without a failure.
    pub fn new() -> Self {
        Self {
            completed: 0,
            first_failure: None,
        }
    }
}

impl<E> Default for CleanupTally<E> {
    // formal: no decision — Start as new does.
    fn default() -> Self {
        Self::new()
    }
}

// Rule — A step adds what it has completed. A failure adds nothing and never replaces an earlier one.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures cleanup_tally_rule(tally, step, next)))]
pub fn cleanup_tally<E>(tally: CleanupTally<E>, step: Result<usize, E>) -> CleanupTally<E> {
    match (step, tally.first_failure) {
        (Ok(more), first_failure) => CleanupTally {
            completed: tally.completed.saturating_add(more),
            first_failure,
        },
        (Err(_), Some(first)) => CleanupTally {
            completed: tally.completed,
            first_failure: Some(first),
        },
        (Err(failure), None) => CleanupTally {
            completed: tally.completed,
            first_failure: Some(failure),
        },
    }
}

// Rule — A cleanup reports its first failure, and its count only without one.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures cleanup_answer_rule(tally, answer)))]
pub fn cleanup_answer<E>(tally: CleanupTally<E>) -> Result<usize, E> {
    match tally.first_failure {
        Some(failure) => Err(failure),
        None => Ok(tally.completed),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FenceCommit {
    Kept,
    /// The answer of the commit was lost. Read the fence before its object counts as owned.
    Uncertain,
    Refused,
}

// Rule — Only a confirmed commit keeps a fence. An unknown one is read again and never taken as refused.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures fence_commit_rule(outcome, end)))]
pub fn fence_commit<E>(outcome: &CommitResolution<E>) -> FenceCommit {
    match outcome {
        CommitResolution::Committed => FenceCommit::Kept,
        CommitResolution::Unknown(_) => FenceCommit::Uncertain,
        CommitResolution::Retry(_) | CommitResolution::Failed(_) => FenceCommit::Refused,
    }
}

/// How many Sandboxes with a retirement archive one answer may read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const HOLD_ROWS: usize = 1_000;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldRow {
    Held,
    Next,
    TooMany,
}

// Rule — Only an unfinished archive of the Sandbox that the key names holds the object. A row after the last allowed one gives no answer.
#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures hold_row_rule(before, pending, named, row)))]
pub fn hold_row(before: usize, pending: bool, named: bool) -> HoldRow {
    if before >= HOLD_ROWS {
        HoldRow::TooMany
    } else if pending && named {
        HoldRow::Held
    } else {
        HoldRow::Next
    }
}
