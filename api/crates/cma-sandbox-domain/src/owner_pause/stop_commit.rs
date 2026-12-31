//! Credit stop effects allowed by the original transaction's commit result.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stop_commit_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CreditPauseStage<P, R> {
    NoWrite(P),
    Staged(R),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CreditPauseFailure<E> {
    Conflict,
    Driver { error: E, confirmed_retry: bool },
    Domain(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreditPauseTransaction<P, R, E> {
    AbortWithProgress(P),
    AbortAndWait,
    AbortAndPropagate(E),
    Commit(R),
}

// Rule — Commit only a staged receipt. Otherwise abort and keep the original progress, wait on conflict or retry, or propagate the failure.
#[cfg_attr(verus_keep_ghost, verus_spec(effect => ensures credit_pause_transaction_rule(staged, effect)))]
pub fn credit_pause_transaction<P, R, E>(
    staged: Result<CreditPauseStage<P, R>, CreditPauseFailure<E>>,
) -> CreditPauseTransaction<P, R, E> {
    match staged {
        Ok(CreditPauseStage::NoWrite(progress)) => {
            CreditPauseTransaction::AbortWithProgress(progress)
        }
        Ok(CreditPauseStage::Staged(receipt)) => CreditPauseTransaction::Commit(receipt),
        Err(
            CreditPauseFailure::Conflict
            | CreditPauseFailure::Driver {
                confirmed_retry: true,
                ..
            },
        ) => CreditPauseTransaction::AbortAndWait,
        Err(CreditPauseFailure::Driver { error, .. } | CreditPauseFailure::Domain(error)) => {
            CreditPauseTransaction::AbortAndPropagate(error)
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CreditStopWrite {
    Interrupt,
    Pause,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CreditStopCommit<E> {
    Committed,
    Retry,
    Unknown(E),
    Failed(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreditStopCommitEffect<E> {
    Notify,
    Pending,
    ConfirmPause(E),
    Unavailable(E),
}

// Rule — Notify only on a known commit. A possibly committed Pause must read its exact receipt before notification.
#[cfg_attr(verus_keep_ghost, verus_spec(effect => ensures credit_stop_commit_rule(write, commit, effect)))]
pub fn credit_stop_commit_effect<E>(
    write: CreditStopWrite,
    commit: CreditStopCommit<E>,
) -> CreditStopCommitEffect<E> {
    match (write, commit) {
        (_, CreditStopCommit::Committed) => CreditStopCommitEffect::Notify,
        (_, CreditStopCommit::Retry) => CreditStopCommitEffect::Pending,
        (CreditStopWrite::Interrupt, CreditStopCommit::Unknown(_)) => {
            CreditStopCommitEffect::Pending
        }
        (CreditStopWrite::Pause, CreditStopCommit::Unknown(error)) => {
            CreditStopCommitEffect::ConfirmPause(error)
        }
        (_, CreditStopCommit::Failed(error)) => CreditStopCommitEffect::Unavailable(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreditInterruptAdmissionEffect {
    Commit,
    Retain,
}

// Rule — Only a pending newly staged Interrupt can commit; replays, refusals and changed targets return after abort.
#[cfg_attr(verus_keep_ghost, verus_spec(effect => ensures credit_interrupt_admission_rule(staged, pending, effect)))]
pub fn credit_interrupt_admission_effect(
    staged: bool,
    pending: bool,
) -> CreditInterruptAdmissionEffect {
    if staged && pending {
        CreditInterruptAdmissionEffect::Commit
    } else {
        CreditInterruptAdmissionEffect::Retain
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreditInterruptBodyError {
    Changed,
    Busy,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CreditInterruptBodyFailure {
    NotFound,
    StaleClaim,
    NotAdmissible,
    Conflict,
    ControlBusy,
    QueueFull,
    Driver { confirmed_retry: bool },
    OtherDomain,
}

// Rule — Retryable driver errors or a busy control wait, while a stale target stops the current pass.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures credit_interrupt_body_error_rule(failure, route)))]
pub fn credit_interrupt_body_error(
    failure: CreditInterruptBodyFailure,
) -> CreditInterruptBodyError {
    match failure {
        CreditInterruptBodyFailure::NotFound
        | CreditInterruptBodyFailure::StaleClaim
        | CreditInterruptBodyFailure::NotAdmissible => CreditInterruptBodyError::Changed,
        CreditInterruptBodyFailure::Conflict
        | CreditInterruptBodyFailure::ControlBusy
        | CreditInterruptBodyFailure::QueueFull
        | CreditInterruptBodyFailure::Driver {
            confirmed_retry: true,
        } => CreditInterruptBodyError::Busy,
        CreditInterruptBodyFailure::Driver {
            confirmed_retry: false,
        }
        | CreditInterruptBodyFailure::OtherDomain => CreditInterruptBodyError::Unavailable,
    }
}
