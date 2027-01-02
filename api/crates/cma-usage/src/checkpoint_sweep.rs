//! Account for isolated checkpoint conflicts without concealing a failed scan.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("checkpoint_sweep_spec.rs");

// Rule — Skip an Active Sandbox only while its stored owner's paced checkpoint coverage is current.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skip_periodic_checkpoint_rule(status, owner_expiry, now_ms, result)))]
pub fn skip_periodic_checkpoint(
    status: Option<&str>,
    owner_expiry: Option<u64>,
    now_ms: u64,
) -> bool {
    match (status, owner_expiry) {
        (Some(status), Some(expiry)) => status == "active" && now_ms < expiry,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckpointConflict {
    AttemptsExhausted,
    IdentityMismatch,
    StateWriteMiss,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CheckpointFailure<E> {
    Conflict(CheckpointConflict),
    Stop(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CheckpointAttempt<T, D, E> {
    ReadOnly(T),
    Recorded(T),
    TransientDriver,
    Driver(D),
    Domain(E),
    Conflict(CheckpointConflict),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CheckpointAbort<T, D, E> {
    Return(T),
    Retry,
    Driver(D),
    Domain(E),
    Conflict(CheckpointConflict),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CheckpointAttemptPlan<T, D, E> {
    Abort(CheckpointAbort<T, D, E>),
    Commit(T),
}

/// Commit only an attempt that recorded usage. Abort every read-only or failed attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    checkpoint_attempt_rule(attempt, result)
))]
pub fn checkpoint_attempt_plan<T, D, E>(
    attempt: CheckpointAttempt<T, D, E>,
) -> CheckpointAttemptPlan<T, D, E> {
    let aborted = match attempt {
        CheckpointAttempt::ReadOnly(outcome) => CheckpointAbort::Return(outcome),
        CheckpointAttempt::Recorded(outcome) => return CheckpointAttemptPlan::Commit(outcome),
        CheckpointAttempt::TransientDriver => CheckpointAbort::Retry,
        CheckpointAttempt::Driver(error) => CheckpointAbort::Driver(error),
        CheckpointAttempt::Domain(error) => CheckpointAbort::Domain(error),
        CheckpointAttempt::Conflict(cause) => CheckpointAbort::Conflict(cause),
    };
    CheckpointAttemptPlan::Abort(aborted)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CheckpointCommit<D> {
    Committed,
    Retry,
    Unknown(D),
    Failed(D),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CheckpointCommitPlan<D> {
    Return,
    Retry,
    Stop(D),
}

/// An unknown or failed commit stops this sweep with its original error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    checkpoint_commit_rule(outcome, result)
))]
pub fn checkpoint_commit_plan<D>(outcome: CheckpointCommit<D>) -> CheckpointCommitPlan<D> {
    match outcome {
        CheckpointCommit::Committed => CheckpointCommitPlan::Return,
        CheckpointCommit::Retry => CheckpointCommitPlan::Retry,
        CheckpointCommit::Unknown(error) | CheckpointCommit::Failed(error) => {
            CheckpointCommitPlan::Stop(error)
        }
    }
}

/// Exhaustion is counted separately from a conflict observed during an attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_exhausted_rule(result)))]
pub fn checkpoint_exhausted<E>() -> CheckpointFailure<E> {
    CheckpointFailure::Conflict(CheckpointConflict::AttemptsExhausted)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Default, Debug, PartialEq, Eq)]
pub struct CheckpointConflicts {
    pub attempts_exhausted: u64,
    pub identity_mismatch: u64,
    pub state_write_miss: u64,
}

/// Count a conflict once, then advance to the next Sandbox. Preserve any
/// other failure verbatim so the caller stops before advancing the cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    checkpoint_step_rule(old(counts), final(counts), outcome, result)
))]
pub fn checkpoint_step<E>(
    counts: &mut CheckpointConflicts,
    outcome: Result<(), CheckpointFailure<E>>,
) -> Result<(), E> {
    match outcome {
        Ok(()) => Ok(()),
        Err(CheckpointFailure::Stop(error)) => Err(error),
        Err(CheckpointFailure::Conflict(cause)) => {
            match cause {
                CheckpointConflict::AttemptsExhausted => {
                    counts.attempts_exhausted = counts.attempts_exhausted.saturating_add(1);
                }
                CheckpointConflict::IdentityMismatch => {
                    counts.identity_mismatch = counts.identity_mismatch.saturating_add(1);
                }
                CheckpointConflict::StateWriteMiss => {
                    counts.state_write_miss = counts.state_write_miss.saturating_add(1);
                }
            }
            Ok(())
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CheckpointOutcome<T> {
    Recorded(T),
    Unchanged,
    Superseded,
}

/// Preserve the public stop error or map a counted conflict to the caller's existing error.
#[cfg_attr(verus_keep_ghost, verus_spec(error => ensures checkpoint_public_error_rule(failure, conflict, error)))]
pub fn checkpoint_public_error<E>(failure: CheckpointFailure<E>, conflict: E) -> E {
    match failure {
        CheckpointFailure::Conflict(_) => conflict,
        CheckpointFailure::Stop(error) => error,
    }
}

/// A superseded observation is a conflict for callers that do not consume the outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_observed_result_rule(outcome, conflict, result)))]
pub fn checkpoint_observed_result<T, E>(outcome: &CheckpointOutcome<T>, conflict: E) -> Result<(), E> {
    match outcome {
        CheckpointOutcome::Recorded(_) | CheckpointOutcome::Unchanged => Ok(()),
        CheckpointOutcome::Superseded => Err(conflict),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(attempt => ensures checkpoint_success_rule(outcome, attempt)))]
pub fn checkpoint_success<T, D, E>(outcome: CheckpointOutcome<T>) -> CheckpointAttempt<CheckpointOutcome<T>, D, E> {
    match outcome {
        CheckpointOutcome::Recorded(_) => CheckpointAttempt::Recorded(outcome),
        CheckpointOutcome::Unchanged | CheckpointOutcome::Superseded => CheckpointAttempt::ReadOnly(outcome),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(report => ensures checkpoint_report_rule(counts, report)))]
pub fn checkpoint_report(counts: &CheckpointConflicts) -> bool {
    counts.attempts_exhausted != 0 || counts.identity_mismatch != 0 || counts.state_write_miss != 0
}
