//! Decide how a refused or failed transaction ends before its commit.

use cma_kit_mongo::transactions::CommitFailure;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("publication_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FirstRead {
    Barrier,
    Caller,
}

/// Rule — A scoped transaction reads its snapshot before the fence can write.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures first_read_rule(scoped, read)))]
pub fn first_read(scoped: bool) -> FirstRead {
    if scoped {
        FirstRead::Barrier
    } else {
        FirstRead::Caller
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BarrierCleanup {
    NothingSent,
    Abort,
}

/// Rule — Only a first command that never reached a server needs no abort.
#[cfg_attr(verus_keep_ghost, verus_spec(cleanup => ensures barrier_cleanup_rule(selection_failed, cleanup)))]
pub fn barrier_cleanup(selection_failed: bool) -> BarrierCleanup {
    if selection_failed {
        BarrierCleanup::NothingSent
    } else {
        BarrierCleanup::Abort
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FenceCleanup {
    ConfirmAbort,
    Abort,
}

/// Rule — A confirmation needs the caller's request and a confirmed write conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(cleanup => ensures fence_cleanup_rule(requested, write_conflict, cleanup)))]
pub fn fence_cleanup(requested: bool, write_conflict: bool) -> FenceCleanup {
    if requested && write_conflict {
        FenceCleanup::ConfirmAbort
    } else {
        FenceCleanup::Abort
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CommitAdmission<E> {
    Send,
    AbortUnsent(E),
}

/// Rule — A commit is sent only without a refusal, which is kept unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(admission => ensures commit_admission_rule(refusal, admission)))]
pub fn commit_admission<E>(refusal: Option<E>) -> CommitAdmission<E> {
    match refusal {
        None => CommitAdmission::Send,
        Some(refusal) => CommitAdmission::AbortUnsent(refusal),
    }
}

/// Rule — The refusal stands only after an acknowledged abort, else its error wins.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures precommit_refusal_rule(refusal, abort, outcome)))]
pub fn precommit_refusal<R, E>(refusal: R, abort: Result<(), E>) -> Result<R, E> {
    match abort {
        Ok(()) => Ok(refusal),
        Err(error) => Err(error),
    }
}

/// Rule — An abort is confirmed by its reply or by the discarded transaction.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures abort_confirmed_rule(acknowledged, already_aborted, confirmed)))]
pub fn abort_confirmed(acknowledged: bool, already_aborted: bool) -> bool {
    acknowledged || already_aborted
}

/// Rule — A commit is counted as unknown only when its end is not known, not after a refusal or a retry.
#[cfg_attr(verus_keep_ghost, verus_spec(unknown => ensures commit_unknown_rule(reply, unknown)))]
pub fn commit_is_unknown<T, E>(reply: &Result<T, CommitFailure<E>>) -> bool {
    matches!(reply, Err(CommitFailure::Unknown(_)))
}
