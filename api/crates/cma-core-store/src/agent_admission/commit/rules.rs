//! Decide what follows each step of an admission transaction.
use cma_kit_mongo::transactions::CommitResolution;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What the body of the transaction returned.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Applied<R, D, E> {
    Receipt(R),
    Refused(D),
    /// Another admission holds the key of this Agent.
    AgentDuplicate,
    Driver {
        error: E,
        /// The error leaves open whether a transaction was stored.
        unknown_commit: bool,
        transient: bool,
    },
}

/// What follows the body. Every step but the commit comes with an abort.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AppliedStep<R, D, E> {
    Commit(R),
    Refuse(D),
    Replay,
    Unanswered,
    Repeat(E),
    Fail(E),
}

/// What follows the commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CommitStep<E> {
    Answer,
    Repeat(E),
    ReadBack(E),
    Fail(E),
}

/// Which workers learn of an admission.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wakes {
    pub agent: bool,
    pub command: bool,
}

// Rule — Only a receipt is committed. A lost key is replayed, an unknown outcome is never repeated, and of the other driver errors only a transient one is.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_applied_rule(applied, result)))]
pub fn applied_step<R, D, E>(applied: Applied<R, D, E>) -> AppliedStep<R, D, E> {
    match applied {
        Applied::Receipt(receipt) => AppliedStep::Commit(receipt),
        Applied::Refused(error) => AppliedStep::Refuse(error),
        Applied::AgentDuplicate => AppliedStep::Replay,
        Applied::Driver {
            error,
            unknown_commit,
            transient,
        } => {
            if unknown_commit {
                AppliedStep::Unanswered
            } else if transient {
                AppliedStep::Repeat(error)
            } else {
                AppliedStep::Fail(error)
            }
        }
    }
}

// Rule — Only a known abort is repeated. A commit that may have been stored is read back, and a failed one keeps its error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_commit_rule(resolution, result)))]
pub fn commit_step<E>(resolution: CommitResolution<E>) -> CommitStep<E> {
    match resolution {
        CommitResolution::Committed => CommitStep::Answer,
        CommitResolution::Retry(error) => CommitStep::Repeat(error),
        CommitResolution::Unknown(error) => CommitStep::ReadBack(error),
        CommitResolution::Failed(error) => CommitStep::Fail(error),
    }
}

// Rule — A missing value is refused with its own reason, and a present one is handed on unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_required_rule(value, missing, result)))]
pub fn required<T, E>(value: Option<T>, missing: E) -> Result<T, E> {
    match value {
        Some(value) => Ok(value),
        None => Err(missing),
    }
}

// Rule — After an unknown commit only an admission that is stored is answered.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_stored_rule(admission, stored, unknown, result)))]
pub fn stored_admission<T, E>(admission: T, stored: bool, unknown: E) -> Result<T, E> {
    if stored {
        Ok(admission)
    } else {
        Err(unknown)
    }
}

// Rule — Only an admission that stands wakes a worker, and only one from a Trigger wakes the command worker too.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_wakes_rule(admitted, triggered, result)))]
pub fn admission_wakes(admitted: bool, triggered: bool) -> Wakes {
    Wakes {
        agent: admitted,
        command: admitted && triggered,
    }
}
