//! MongoDB transaction labels and bounded resolution of uncertain commits.
use std::future::Future;

use mongodb::error::{
    Error, ErrorKind, WriteFailure, TRANSIENT_TRANSACTION_ERROR, UNKNOWN_TRANSACTION_COMMIT_RESULT,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

mod rules;

#[cfg(verus_keep_ghost)]
include!("transactions_spec.rs");

/// Extract the code from a command, write, or write concern error.
// formal: core — Return the code from command, write, and write concern errors and none for every other driver error. | driver boundary | MongoDB supplies the outer error kind and its code. | transactions::rules::reported_driver_code
pub fn driver_code(error: &Error) -> Option<i32> {
    use rules::DriverCodeSource;

    let source = match error.kind.as_ref() {
        ErrorKind::Command(error) => DriverCodeSource::Command(error.code),
        ErrorKind::Write(WriteFailure::WriteError(error)) => DriverCodeSource::Write(error.code),
        ErrorKind::Write(WriteFailure::WriteConcernError(error)) => {
            DriverCodeSource::WriteConcern(error.code)
        }
        _ => DriverCodeSource::Other,
    };
    rules::reported_driver_code(source)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const COMMIT_ATTEMPTS: usize = 5;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const DUPLICATE_KEY: i32 = 11_000;

// formal: core — Accept duplicate key code 11000 from command and write errors only. | driver boundary | MongoDB supplies the error kind and code. | transactions::rules::duplicate_key
pub fn is_duplicate_key(error: &Error) -> bool {
    use rules::DuplicateKeySource;

    let source = match error.kind.as_ref() {
        ErrorKind::Write(WriteFailure::WriteError(write)) => DuplicateKeySource::Write(write.code),
        ErrorKind::Command(command) => DuplicateKeySource::Command(command.code),
        ErrorKind::Write(WriteFailure::WriteConcernError(_)) => DuplicateKeySource::WriteConcern,
        _ => DuplicateKeySource::Other,
    };
    rules::duplicate_key(source)
}

// formal: core — Accept the transient transaction label only when the unknown commit label is absent. | driver boundary | MongoDB supplies the labels through short-circuit reads. | transactions::rules::failure_label
pub fn is_transient(error: &Error) -> bool {
    // Only a known abort permits a fresh mutation. Multiple labels do not
    // erase uncertainty about an earlier transaction result.
    let unknown = error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT);
    let transient = !unknown && error.contains_label(TRANSIENT_TRANSACTION_ERROR);
    matches!(
        rules::failure_label(unknown, transient),
        rules::FailureLabel::Transient
    )
}

/// A body error with uncertain outcome never permits a new transaction.
// formal: core — Allow body retry for an acknowledged duplicate key or transient error without the unknown commit label. | driver boundary | Keep label and code reads in their original short-circuit order. | transactions::rules::body_retry
pub fn is_confirmed_body_retry(error: &Error) -> bool {
    let unknown = error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT);
    let transient = !unknown && is_transient(error);
    let duplicate = !unknown && !transient && is_duplicate_key(error);
    rules::body_retry(unknown, transient, duplicate)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CommitResolution<E> {
    Committed,
    Retry(E),
    Unknown(E),
    Failed(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CommitFailure<E> {
    Unknown(E),
    Transient(E),
    Failed(E),
}

pub trait CommitOperation: Send {
    type Error: Send;
    fn commit(&mut self) -> impl Future<Output = Result<(), CommitFailure<Self::Error>>> + Send;
}

impl From<Error> for CommitFailure<Error> {
    // formal: core — Preserve the original error and prefer the unknown commit label to the transient label. | driver boundary | Read unknown first and supply the original driver error without reconstruction. | transactions::rules::commit_failure
    fn from(error: Error) -> Self {
        let unknown = error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT);
        let transient = !unknown && is_transient(&error);
        rules::commit_failure(unknown, transient, error)
    }
}

/// Resolve a bounded sequence of commits on the same transaction.
/// The supplied operation owns the session and any cancellation guard.
// formal: core — Reuse the supplied transaction for at most five commit attempts and retain uncertainty after an unknown result. | await boundary | The pure step selects the initial action, each retry and the terminal result. Port dispatch, yielding and cancellation lifetimes depend on the effect runner. | transactions::rules::commit_step
pub fn commit_with<C: CommitOperation>(
    commit: &mut C,
) -> impl Future<Output = CommitResolution<C::Error>> + Send + use<'_, C> {
    use rules::{CommitEvent, CommitStep};

    let mut step = rules::commit_step(CommitEvent::Start);
    async move {
        loop {
            let attempt = match step {
                CommitStep::Attempt(attempt) => attempt,
                CommitStep::Repeat {
                    next_attempt,
                    error,
                } => {
                    tokio::task::yield_now().await;
                    // Release the unknown reply before the next driver call.
                    drop(error);
                    next_attempt
                }
                CommitStep::Done(resolution) => return resolution,
            };
            let outcome = commit.commit().await;
            step = rules::commit_step(CommitEvent::Reply { attempt, outcome });
        }
    }
}

#[cfg(test)]
#[path = "transactions_tests.rs"]
mod tests;
