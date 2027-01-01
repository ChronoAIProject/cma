//! Decide what follows each step of a confirmation transaction.
use cma_kit_mongo::transactions::CommitResolution;
use cma_sandbox_domain::ownership::OwnershipError;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What the write of a confirmation returned.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
    Written,
    Unchanged,
    /// The server ended the transaction, and nothing of it was stored.
    Transient,
    Refused,
}

/// What follows the write. Every step but the commit comes after an abort.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppliedStep {
    Commit,
    Repeat,
    Stale,
    Fail,
}

/// What follows the commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CommitStep<E> {
    Confirmed,
    Repeat,
    ReadBack,
    Fail(E),
}

// Rule — Only a transient failure to start is repeated.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures confirmation_start_rule(transient, result)))]
pub fn start_repeats(transient: bool) -> bool {
    transient
}

// Rule — Only a written confirmation is committed; a transient failure is repeated and an unchanged row is stale.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures confirmation_applied_rule(applied, result)))]
pub fn applied_step(applied: Applied) -> AppliedStep {
    match applied {
        Applied::Written => AppliedStep::Commit,
        Applied::Unchanged => AppliedStep::Stale,
        Applied::Transient => AppliedStep::Repeat,
        Applied::Refused => AppliedStep::Fail,
    }
}

// Rule — Only a known abort is repeated; an unknown commit is read back and a failed one keeps its error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures confirmation_commit_rule(resolution, result)))]
pub fn commit_step<E>(resolution: CommitResolution<E>) -> CommitStep<E> {
    match resolution {
        CommitResolution::Committed => CommitStep::Confirmed,
        CommitResolution::Retry(_) => CommitStep::Repeat,
        CommitResolution::Unknown(_) => CommitStep::ReadBack,
        CommitResolution::Failed(error) => CommitStep::Fail(error),
    }
}

// Rule — After an unknown commit only the stored confirmation counts.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures confirmation_readback_rule(stored, result)))]
pub fn read_back(stored: bool) -> Result<(), OwnershipError> {
    if stored {
        Ok(())
    } else {
        Err(OwnershipError::Stale)
    }
}
