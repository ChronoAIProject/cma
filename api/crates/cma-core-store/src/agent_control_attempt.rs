//! The types and decisions of one Agent control transaction. The runner that holds the session stays with its caller.
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{bson::Timestamp, error::Error};

use crate::{
    agent_control_errors::history_error, agent_control_lineage::snapshot::LineageError,
    agent_control_transaction::ApplyError, agent_log_segments::TransactionLogError,
    guarded::GuardedWriteError, sandbox_storage::event_append::EventAppendError,
};

pub mod rules;
pub use rules::{Body, Stage};

pub type Completion<T, W> = rules::Completion<T, W, Error, Timestamp>;
pub type Attempt<T, W> = rules::Attempt<T, W, SandboxStoreError, Error, Timestamp>;
pub type BodyError = rules::BodyError<SandboxStoreError, Error>;

// The impls name the type itself, because the proof inventory cannot assign an impl on an alias.
impl From<SandboxStoreError> for rules::BodyError<SandboxStoreError, Error> {
    // formal: no decision — Keep the original domain error.
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(error)
    }
}

impl From<Error> for rules::BodyError<SandboxStoreError, Error> {
    // formal: no decision — Keep the original driver error.
    fn from(error: Error) -> Self {
        Self::Driver(error)
    }
}

impl From<GuardedWriteError> for rules::BodyError<SandboxStoreError, Error> {
    // formal: blocked — Report a refused guard as damaged and keep the driver error. | Guarded write error with a MongoDB driver payload | Each of the two categories keeps its payload. | control_attempt::each_step_error_keeps_its_category
    fn from(error: GuardedWriteError) -> Self {
        match error {
            GuardedWriteError::Mongo(error) => Self::Driver(error),
            GuardedWriteError::Invalid(detail) => Self::Domain(SandboxStoreError::Corrupt(detail)),
        }
    }
}

impl From<TransactionLogError> for rules::BodyError<SandboxStoreError, Error> {
    // formal: blocked — Keep the category and the payload of the log error. | Agent log error with a MongoDB driver payload | Each of the two categories keeps its name and its payload. | control_attempt::each_step_error_keeps_its_category
    fn from(error: TransactionLogError) -> Self {
        match error {
            TransactionLogError::Domain(error) => Self::Domain(error),
            TransactionLogError::Driver(error) => Self::Driver(error),
        }
    }
}

impl From<EventAppendError> for rules::BodyError<SandboxStoreError, Error> {
    // formal: blocked — Keep the category and the payload of the event error. | Sandbox event error with a MongoDB driver payload | Each of the two categories keeps its name and its payload. | control_attempt::each_step_error_keeps_its_category
    fn from(error: EventAppendError) -> Self {
        match error {
            EventAppendError::Domain(error) => Self::Domain(error),
            EventAppendError::Driver(error) => Self::Driver(error),
        }
    }
}

impl From<ApplyError> for rules::BodyError<SandboxStoreError, Error> {
    // formal: blocked — Give a refused control its store error and keep the driver error. | Control error with a MongoDB driver payload | Each of the two categories keeps its name. The domain error is mapped by agent_control_errors::history_error. | control_attempt::a_refused_control_keeps_its_category
    fn from(error: ApplyError) -> Self {
        match error {
            ApplyError::Domain(error) => Self::Domain(history_error(error)),
            ApplyError::Driver(error) => Self::Driver(error),
        }
    }
}

/// Report parents that no longer fit a settlement as a conflict of its transaction.
// formal: blocked — Report damaged receipts as damaged, other parents as a conflict, and keep the driver error. | Lineage error with a MongoDB driver payload | Each of the three categories has its own answer. | control_attempt::each_step_error_keeps_its_category
pub fn lineage_failure(error: LineageError) -> BodyError {
    match error {
        LineageError::Driver(error) => error.into(),
        LineageError::ReceiptCorrupt(detail) => SandboxStoreError::Corrupt(detail).into(),
        LineageError::Domain(_) => SandboxStoreError::Conflict.into(),
    }
}

/// Report a control whose Agent, receipts or parents cannot be read, with the category of the read.
// formal: blocked — Report damaged receipts as damaged, give a refused read its store error, and keep the driver error. | Lineage error with a MongoDB driver payload | Each of the three categories has its own answer. The domain error is mapped by agent_control_errors::history_error. | control_attempt::a_refused_read_keeps_its_category
pub fn lineage_history(error: LineageError) -> BodyError {
    match error {
        LineageError::Driver(error) => error.into(),
        LineageError::ReceiptCorrupt(detail) => SandboxStoreError::Corrupt(detail).into(),
        LineageError::Domain(error) => history_error(error).into(),
    }
}
