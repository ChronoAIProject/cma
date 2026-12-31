//! Why the publication of one Agent work step ends without a commit.

use super::pending_adoption;
use crate::store::agent_log_integrity::TransactionLogError;
use crate::store::sandbox_events::TransactionEventError;
use layer2_core::sandbox::store::SandboxStoreError;

pub(super) enum ApplyError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
    PreparedIneligible,
    StaleProposal,
    StagePending(Box<pending_adoption::Source>),
    PendingReplayed,
}

impl From<TransactionEventError> for ApplyError {
    fn from(error: TransactionEventError) -> Self {
        match error {
            TransactionEventError::Domain(error) => Self::Domain(error),
            TransactionEventError::Driver(error) => Self::Driver(error),
        }
    }
}

impl From<TransactionLogError> for ApplyError {
    fn from(error: TransactionLogError) -> Self {
        match error {
            TransactionLogError::Domain(error) => Self::Domain(error),
            TransactionLogError::Driver(error) => Self::Driver(error),
        }
    }
}

impl From<cma_core_store::agent_admission_errors::ApplyError> for ApplyError {
    fn from(error: cma_core_store::agent_admission_errors::ApplyError) -> Self {
        use cma_core_store::agent_admission_errors::ApplyError as Core;
        match error {
            Core::Domain(error) => Self::Domain(error),
            Core::Driver(error) => Self::Driver(error),
            Core::AgentDuplicate => Self::Domain(SandboxStoreError::Conflict),
        }
    }
}
