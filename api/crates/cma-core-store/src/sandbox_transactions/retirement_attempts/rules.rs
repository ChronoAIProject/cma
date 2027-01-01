//! Pure decisions of the retirement attempts.

use cma_kit_mongo::transactions::CommitResolution;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Who opens the transaction of each attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RetirementTransactionStart {
    Runner,
    CallerScope,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetirementAttempt {
    Run { pause: bool, begin: bool },
    Stop,
}

/// Concurrent same-owner retirements contend on `allocation_buckets`. Sixteen
/// attempts match the admission retry headroom, so that bursts of 7-10
/// concurrent DELETEs resolve without 503s.
/// Rule — A retirement has sixteen attempts. Every attempt after the first waits, and the runner opens the transaction unless the caller's scope does.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures retirement_attempt_rule(attempt, start, plan)))]
pub fn retirement_attempt(attempt: usize, start: RetirementTransactionStart) -> RetirementAttempt {
    if attempt >= 16 {
        return RetirementAttempt::Stop;
    }
    RetirementAttempt::Run {
        pause: attempt > 0,
        begin: matches!(start, RetirementTransactionStart::Runner),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetirementPause {
    Micros(u64),
    Contention(usize),
}

/// Rule — The first five pauses are short: a base of 500 to 5,000 microseconds plus a jitter below its window. Later attempts use the shared contention pause, counted from attempt three.
#[cfg_attr(verus_keep_ghost, verus_spec(pause => ensures retirement_pause_rule(attempt, seed, pause)))]
pub fn retirement_pause(attempt: usize, seed: u64) -> RetirementPause {
    let (base, window): (u64, u64) = match attempt {
        0 => return RetirementPause::Contention(0),
        1 => (500, 1_000),
        2 => (1_000, 2_000),
        3 => (2_000, 3_000),
        4 => (3_000, 4_000),
        5 => (5_000, 5_000),
        _ => return RetirementPause::Contention(attempt - 3),
    };
    RetirementPause::Micros(base + seed % window)
}

/// Rule — A failed body runs again only after an error that the driver labels as transient or a lost race for an outbox or claim identity.
#[cfg_attr(verus_keep_ghost, verus_spec(retries => ensures retirement_body_retries_rule(transient, outbox, claim, retries)))]
pub fn retirement_body_retries(transient: bool, outbox: bool, claim: bool) -> bool {
    transient || outbox || claim
}

/// How one attempt failed before its commit. `aborted` is what the driver's abort call returned. That call hides an error of the server.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementFailure<R> {
    Start(R),
    Driver {
        error: R,
        retryable: bool,
        aborted: Result<(), R>,
    },
    Domain(R),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetirementFailureStep<R> {
    Again,
    Refused(R),
}

/// Rule — A body that failed before its commit is repeated only when it is retryable and the driver's abort call returned no error, and never after the last attempt. An error of that call is reported in its place. Its success does not confirm that the server aborted. Every other failure is returned as it is.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures retirement_failure_step_rule(failure, attempt, step)))]
pub fn retirement_failure_step<R>(
    failure: RetirementFailure<R>,
    attempt: usize,
) -> RetirementFailureStep<R> {
    match failure {
        RetirementFailure::Start(error) => RetirementFailureStep::Refused(error),
        RetirementFailure::Domain(error) => RetirementFailureStep::Refused(error),
        RetirementFailure::Driver {
            error,
            retryable,
            aborted,
        } => {
            if !retryable || attempt >= 15 {
                return RetirementFailureStep::Refused(error);
            }
            match aborted {
                Ok(()) => RetirementFailureStep::Again,
                Err(abort) => RetirementFailureStep::Refused(abort),
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetirementCommit<T, E> {
    Sealed(T),
    Again,
    Confirm(T, E),
    Unavailable(E),
}

/// Rule — Only a confirmed commit seals. A commit that the kit resolves to a retry runs again, an unknown commit needs its durable confirmation, and a failed one is unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures retirement_commit_step_rule(resolution, sealed, step)))]
pub fn retirement_commit_step<T, E>(
    resolution: CommitResolution<E>,
    sealed: T,
) -> RetirementCommit<T, E> {
    match resolution {
        CommitResolution::Committed => RetirementCommit::Sealed(sealed),
        CommitResolution::Retry(_) => RetirementCommit::Again,
        CommitResolution::Unknown(error) => RetirementCommit::Confirm(sealed, error),
        CommitResolution::Failed(error) => RetirementCommit::Unavailable(error),
    }
}

/// Rule — An unknown commit succeeds only with the outcome that its durable record confirms. A failed read keeps its own error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_confirmation_rule(observed, unconfirmed, result)))]
pub fn retirement_confirmation<T, R>(
    observed: Result<Option<T>, R>,
    unconfirmed: R,
) -> Result<T, R> {
    match observed {
        Ok(Some(sealed)) => Ok(sealed),
        Ok(None) => Err(unconfirmed),
        Err(error) => Err(error),
    }
}
