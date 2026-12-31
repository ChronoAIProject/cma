//! Adapt application-owned errors for the Workspace admission retry loop.

pub(in crate::store) use cma_core_store::workspace_admission_retry::{
    exhausted, retry_delay, ApplyError,
};

impl From<super::super::sandbox_events::TransactionEventError> for ApplyError {
    fn from(error: super::super::sandbox_events::TransactionEventError) -> Self {
        use super::super::sandbox_events::TransactionEventError;
        match error {
            TransactionEventError::Domain(error) => Self::Domain(error),
            TransactionEventError::Driver(error) => Self::Driver(error),
        }
    }
}

impl From<super::super::agent_conversation_store::ApplyError> for ApplyError {
    fn from(error: super::super::agent_conversation_store::ApplyError) -> Self {
        use super::super::agent_conversation_store::ApplyError as Budget;
        match error {
            Budget::Domain(error) => Self::Domain(error),
            Budget::Driver(error) => Self::Driver(error),
        }
    }
}
