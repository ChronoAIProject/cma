//! MongoDB transaction labels and bounded resolution of uncertain commits.
use std::future::Future;

use mongodb::bson::{Bson, Document};
use mongodb::error::{
    Error, ErrorKind, WriteFailure, TRANSIENT_TRANSACTION_ERROR, UNKNOWN_TRANSACTION_COMMIT_RESULT,
};

pub(crate) mod rules;

#[cfg(verus_keep_ghost)]
include!("transactions_spec.rs");

/// Extract the code from a command, write, or write concern error.
// formal: core — Return the code from command, write, and write concern errors and none for every other driver error. | driver boundary | MongoDB supplies the outer error kind and its code. | transactions::rules::reported_driver_code
pub fn driver_code(error: &Error) -> Option<i32> {
    rules::reported_driver_code(driver_code_source(error))
}

// formal: blocked — Map the driver error's outer variant and preserve its original code. | MongoDB error kind | abort_and_conflict_classification also tells a write concern from a command and a write. | transaction_classification::driver_code_keeps_top_level_payloads
fn driver_code_source(error: &Error) -> rules::DriverCodeSource {
    use rules::DriverCodeSource;

    match error.kind.as_ref() {
        ErrorKind::Command(error) => DriverCodeSource::Command(error.code),
        ErrorKind::Write(WriteFailure::WriteError(error)) => DriverCodeSource::Write(error.code),
        ErrorKind::Write(WriteFailure::WriteConcernError(error)) => {
            DriverCodeSource::WriteConcern(error.code)
        }
        _ => DriverCodeSource::Other,
    }
}

/// Only a confirmed-aborted command or write conflict permits this retry.
// formal: core — Require command or write code 112 and a confirmed retry label. | transactions::rules::confirmed_write_conflict
pub fn is_transaction_write_conflict(error: &Error) -> bool {
    let source = driver_code_source(error);
    rules::confirmed_write_conflict(source, is_confirmed_body_retry(error))
}

/// An abort is acknowledged only with an unqualified success reply.
// formal: core — Refuse even empty error metadata and require a numeric BSON one. | transactions::rules::abort_acknowledged
pub fn acknowledged_abort_reply(reply: &Document) -> bool {
    use rules::AbortReplyValue;

    let value = match reply.get("ok") {
        Some(Bson::Int32(value)) => AbortReplyValue::Int32(*value),
        Some(Bson::Int64(value)) => AbortReplyValue::Int64(*value),
        Some(Bson::Double(value)) => AbortReplyValue::DoubleBits(value.to_bits()),
        _ => AbortReplyValue::Other,
    };
    rules::abort_acknowledged(
        reply.contains_key("writeConcernError"),
        reply.contains_key("errorLabels"),
        value,
    )
}

/// MongoDB may already have discarded the exact precommit transaction.
// formal: core — Accept command code 251 only when the commit result is not unknown. | transactions::rules::transaction_already_aborted
pub fn is_confirmed_abort_error(error: &Error) -> bool {
    rules::transaction_already_aborted(
        driver_code_source(error),
        error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT),
    )
}

/// Whether server selection ended before a command could reach a server.
// formal: blocked — Recognize the driver's server selection failure variant. | snapshot_session_binds_one_application_database
pub fn server_selection_failed(error: &Error) -> bool {
    matches!(error.kind.as_ref(), ErrorKind::ServerSelection { .. })
}

// formal: core — Classify command, single write and duplicate-only batch errors from the driver. | driver boundary | MongoDB supplies the original codes and write concern and source error presence. | transactions::rules::duplicate_key
pub fn is_duplicate_key(error: &Error) -> bool {
    use rules::DuplicateKeySource;

    let source = match error.kind.as_ref() {
        ErrorKind::Write(WriteFailure::WriteError(write)) => DuplicateKeySource::Write(write.code),
        ErrorKind::Command(command) => DuplicateKeySource::Command(command.code),
        ErrorKind::Write(WriteFailure::WriteConcernError(_)) => DuplicateKeySource::WriteConcern,
        ErrorKind::InsertMany(batch) => DuplicateKeySource::Batch {
            codes: batch
                .write_errors
                .iter()
                .flatten()
                .map(|write| write.code)
                .collect(),
            write_concern_failed: batch.write_concern_error.is_some(),
            has_source_error: std::error::Error::source(error).is_some(),
        },
        ErrorKind::BulkWrite(batch) => DuplicateKeySource::Batch {
            codes: batch
                .write_errors
                .values()
                .map(|write| write.code)
                .collect(),
            write_concern_failed: !batch.write_concern_errors.is_empty(),
            has_source_error: std::error::Error::source(error).is_some(),
        },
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

pub use rules::{CommitFailure, CommitResolution};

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
