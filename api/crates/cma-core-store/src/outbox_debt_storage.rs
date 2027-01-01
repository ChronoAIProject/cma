//! Errors reported by the outbox writer.

use crate::guarded::GuardedWriteError;

/// A durable outbox write refusal or the original MongoDB error.
#[derive(Debug, thiserror::Error)]
pub enum WriterError {
    #[error("outbox identity or payload is invalid: {0}")]
    Invalid(&'static str),
    #[error("outbox origin fence changed")]
    StaleFence,
    #[error("outbox origin or phase was superseded")]
    Superseded,
    #[error("exact outbox row is missing")]
    Missing,
    #[error("outbox immutable identity conflicts with the existing row")]
    DuplicateConflict,
    #[error(transparent)]
    Mongo(#[from] mongodb::error::Error),
}

impl From<GuardedWriteError> for WriterError {
    // formal: blocked — Keep the original Mongo driver error and the lifecycle fence refusal. | MongoDB driver error and guarded write classification | Both variants retain the existing writer answer. | operator_retirement::a_retirement_guard_preserves_the_exact_read_answer
    fn from(error: GuardedWriteError) -> Self {
        match error {
            GuardedWriteError::Mongo(error) => Self::Mongo(error),
            GuardedWriteError::Invalid(_) => Self::Invalid("lifecycle fence"),
        }
    }
}
