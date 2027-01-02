//! Typed error conversion at the admission transaction boundary.
use crate::{
    agent_log_segments::TransactionLogError, guarded::GuardedWriteError,
    sandbox_storage::event_append::EventAppendError,
    sandbox_transactions::ApplyError as SandboxWriteError,
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::error::Error;

pub mod helper_error;
pub mod rules;
use rules::{AdmissionError, StepError};

pub type ApplyError = AdmissionError<SandboxStoreError, Error>;

// The impls name the type itself, because the proof inventory cannot assign an impl on an alias.
impl From<TransactionLogError> for AdmissionError<SandboxStoreError, Error> {
    // formal: core — Preserve the exact original domain or driver category and payload. | Agent log error type | Take the named category and payload of the log error. | agent_admission_errors::rules::admission_error
    fn from(error: TransactionLogError) -> Self {
        rules::admission_error(log_step(error))
    }
}

// formal: blocked — Name the category of the log error and hand over its payload. | Agent log error with a MongoDB driver payload | Each of the two categories keeps its name and its payload. | agent_admission_errors::each_log_error_keeps_its_category
fn log_step(error: TransactionLogError) -> StepError<SandboxStoreError, Error> {
    match error {
        TransactionLogError::Domain(error) => StepError::Domain(error),
        TransactionLogError::Driver(error) => StepError::Driver(error),
    }
}

impl From<EventAppendError> for AdmissionError<SandboxStoreError, Error> {
    // formal: core — Preserve the exact original domain or driver category and payload. | Sandbox event error with a MongoDB driver payload | Take the named category and payload of the event error. | agent_admission_errors::rules::admission_error
    fn from(error: EventAppendError) -> Self {
        rules::admission_error(match error {
            EventAppendError::Domain(error) => StepError::Domain(error),
            EventAppendError::Driver(error) => StepError::Driver(error),
        })
    }
}

impl From<SandboxWriteError> for AdmissionError<SandboxStoreError, Error> {
    // formal: core — Preserve the exact original domain or driver category and payload. | Sandbox write error with a MongoDB driver payload | Take the named category and payload of the write error. | agent_admission_errors::rules::admission_error
    fn from(error: SandboxWriteError) -> Self {
        rules::admission_error(match error {
            SandboxWriteError::Domain(error) => StepError::Domain(error),
            SandboxWriteError::Driver(error) => StepError::Driver(error),
        })
    }
}

impl From<TransactionLogError> for StepError<SandboxStoreError, Error> {
    // formal: no decision — Keep the log error in its own category.
    fn from(error: TransactionLogError) -> Self {
        log_step(error)
    }
}

impl From<GuardedWriteError> for StepError<SandboxStoreError, Error> {
    // formal: blocked — Report refused evidence as damaged and keep the driver error. | Guarded write error with a MongoDB driver payload | Each of the two categories keeps its payload. | agent_admission_errors::each_guarded_error_keeps_its_category
    fn from(error: GuardedWriteError) -> Self {
        match error {
            GuardedWriteError::Invalid(reason) => Self::Domain(SandboxStoreError::Corrupt(reason)),
            GuardedWriteError::Mongo(error) => Self::Driver(error),
        }
    }
}

impl From<SandboxStoreError> for AdmissionError<SandboxStoreError, Error> {
    // formal: no decision — Retain the original typed domain error.
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(error)
    }
}
