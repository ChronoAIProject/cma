//! Adapt application-owned errors for the Workspace admission retry loop.

pub(in crate::store) use cma_core_store::workspace_admission_retry::{
    exhausted, retry_delay, ApplyError,
};

impl From<super::super::agent_conversation_store::ApplyError> for ApplyError {
    fn from(error: super::super::agent_conversation_store::ApplyError) -> Self {
        use super::super::agent_conversation_store::ApplyError as Budget;
        match error {
            Budget::Domain(error) => Self::Domain(error),
            Budget::Driver(error) => Self::Driver(error),
        }
    }
}
