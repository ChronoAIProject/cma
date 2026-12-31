//! Typed error conversion at the admission transaction boundary.
use crate::agent_log_segments::TransactionLogError;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::error::Error;

pub mod helper_error;
pub mod rules;
use rules::{AdmissionError, StepError};

pub type ApplyError = AdmissionError<SandboxStoreError, Error>;

// The impls name the type itself, because the proof inventory cannot assign an impl on an alias.
impl From<TransactionLogError> for AdmissionError<SandboxStoreError, Error> {
    // formal: core — Preserve the exact original domain or driver category and payload. | Agent log error type | Take the category and payload of the log error. | agent_admission_errors::rules::admission_error
    fn from(error: TransactionLogError) -> Self {
        rules::admission_error(match error {
            TransactionLogError::Domain(error) => StepError::Domain(error),
            TransactionLogError::Driver(error) => StepError::Driver(error),
        })
    }
}

impl From<SandboxStoreError> for AdmissionError<SandboxStoreError, Error> {
    // formal: no decision — Retain the original typed domain error.
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(error)
    }
}
