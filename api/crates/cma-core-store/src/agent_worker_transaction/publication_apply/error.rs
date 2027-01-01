//! Why the publication of one Agent work step ends without a receipt.
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::error::Error;

use crate::{
    agent_admission_errors::rules::AdmissionError, agent_commands::ApplyError as CommandError,
    agent_log_segments::TransactionLogError,
    agent_worker_transaction::pending_adoption::selection::Source,
    sandbox_storage::event_append::EventAppendError, work_publication::rules::FenceFailure,
};

/// A refusal, a driver error, or a step that the caller takes outside of this transaction.
pub enum PublicationError {
    Domain(SandboxStoreError),
    Driver(Error),
    /// The observed Open has no preparation that this transaction can consume.
    PreparedIneligible,
    /// The Agent or a parent changed. The worker makes a new proposal.
    StaleProposal,
    /// The transaction ends, and this log is staged before the next attempt.
    StagePending(Box<Source>),
    /// An earlier attempt already recorded this publication.
    PendingReplayed,
}

impl From<AdmissionError<SandboxStoreError, Error>> for PublicationError {
    // formal: blocked — Keep the category and the payload of a write error, and report a duplicate Agent as a conflict. | Write error with a MongoDB driver payload | Each of the three categories has its own result. | publication_apply::each_error_keeps_its_category
    fn from(error: AdmissionError<SandboxStoreError, Error>) -> Self {
        match error {
            AdmissionError::Domain(error) => Self::Domain(error),
            AdmissionError::Driver(error) => Self::Driver(error),
            AdmissionError::AgentDuplicate => Self::Domain(SandboxStoreError::Conflict),
        }
    }
}

impl From<EventAppendError> for PublicationError {
    // formal: blocked — Keep the category and the payload of an event error. | Sandbox event error with a MongoDB driver payload | Each of the two categories keeps its name and its payload. | publication_apply::each_error_keeps_its_category
    fn from(error: EventAppendError) -> Self {
        match error {
            EventAppendError::Domain(error) => Self::Domain(error),
            EventAppendError::Driver(error) => Self::Driver(error),
        }
    }
}

impl From<TransactionLogError> for PublicationError {
    // formal: blocked — Keep the category and the payload of a log error. | Agent log error with a MongoDB driver payload | Each of the two categories keeps its name and its payload. | publication_apply::each_error_keeps_its_category
    fn from(error: TransactionLogError) -> Self {
        match error {
            TransactionLogError::Domain(error) => Self::Domain(error),
            TransactionLogError::Driver(error) => Self::Driver(error),
        }
    }
}

impl From<FenceFailure<SandboxStoreError, Error>> for PublicationError {
    // formal: blocked — Keep the category and the payload of a refused fence. | Fence error with a MongoDB driver payload | Each of the two categories keeps its name and its payload. | publication_apply::each_error_keeps_its_category
    fn from(error: FenceFailure<SandboxStoreError, Error>) -> Self {
        match error {
            FenceFailure::Domain(error) => Self::Domain(error),
            FenceFailure::Driver(error) => Self::Driver(error),
        }
    }
}

/// A command that the ledger refuses contradicts the publication, whatever the ledger says.
#[doc(hidden)]
// formal: blocked — Report a refusal of the command ledger as a conflict, and keep its driver error. | Command ledger error with a MongoDB driver payload | Each of the two categories has its own result. | publication_apply::each_error_keeps_its_category
pub fn first_message_failure(error: CommandError) -> PublicationError {
    match error {
        CommandError::Domain(_) => PublicationError::Domain(SandboxStoreError::Conflict),
        CommandError::Driver(error) => PublicationError::Driver(error),
    }
}
