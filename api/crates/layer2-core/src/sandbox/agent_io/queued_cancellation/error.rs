use super::super::{CommandAdmissionError, CommandLedgerError};

#[derive(Debug, thiserror::Error)]
pub enum QueuedCancellationError {
    #[error(transparent)]
    Admission(#[from] CommandAdmissionError),
    #[error("the original queued cancellation was not admitted and its source revision is permanently stale")]
    NotAdmitted,
    #[error("the queued Trigger cancellation requires the current Agent owner")]
    OwnerRequired,
}

impl From<CommandLedgerError> for QueuedCancellationError {
    // formal: no decision — Preserve the original admission error variant.
    fn from(error: CommandLedgerError) -> Self {
        Self::Admission(error.into())
    }
}
