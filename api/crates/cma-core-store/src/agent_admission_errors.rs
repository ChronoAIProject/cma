//! Typed error conversion at the admission transaction boundary.
use crate::agent_log_segments::TransactionLogError;
use layer2_core::sandbox::store::SandboxStoreError;

pub mod helper_error;

pub enum ApplyError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
    AgentDuplicate,
}

impl From<TransactionLogError> for ApplyError {
    // formal: no decision — Preserve the exact original domain or driver category and payload.
    fn from(error: TransactionLogError) -> Self {
        match error {
            TransactionLogError::Domain(error) => Self::Domain(error),
            TransactionLogError::Driver(error) => Self::Driver(error),
        }
    }
}

impl From<SandboxStoreError> for ApplyError {
    // formal: no decision — Preserve the exact original domain or driver category and payload.
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(error)
    }
}
