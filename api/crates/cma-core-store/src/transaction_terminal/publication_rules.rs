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

/// Rule — The observer is called only for an unknown result of this commit attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(notify => ensures commit_notifies_observer_rule(result, notify)))]
pub fn commit_notifies_observer<E>(result: &Result<(), CommitFailure<E>>) -> bool {
    matches!(result, Err(CommitFailure::Unknown(_)))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AbortRoute {
    Local,
    Acknowledge,
}

/// Rule — A transaction that may have reached MongoDB needs an acknowledged
/// abort. A transaction known to be unused can end in the driver.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures abort_route_result(barrier_sent, fence_ran, stage_entered, route)))]
pub fn abort_route(barrier_sent: bool, fence_ran: bool, stage_entered: bool) -> AbortRoute {
    if barrier_sent || fence_ran || stage_entered {
        AbortRoute::Acknowledge
    } else {
        AbortRoute::Local
    }
}
