//! Preserve the control error of a legacy semantic refusal separately from log storage failures.

use super::super::{store_error, ApplyError};
use crate::store::agent_log_integrity::TransactionLogError;
use layer2_core::sandbox::store::{AgentControlStoreError, SandboxStoreError};

pub(in crate::store) enum PublicationError {
    Log(TransactionLogError),
    LegacyTurnUnsettled,
    LegacyConflict,
}

impl From<TransactionLogError> for PublicationError {
    fn from(error: TransactionLogError) -> Self {
        Self::Log(error)
    }
}

impl From<SandboxStoreError> for PublicationError {
    fn from(error: SandboxStoreError) -> Self {
        Self::Log(error.into())
    }
}

impl PublicationError {
    pub(in crate::store) fn into_control(self) -> ApplyError {
        match self {
            Self::LegacyTurnUnsettled
            | Self::Log(TransactionLogError::Domain(SandboxStoreError::AgentLogCapacityExceeded)) => {
                ApplyError::Domain(AgentControlStoreError::RestartTurnUnsettled)
            }
            Self::LegacyConflict => ApplyError::Domain(AgentControlStoreError::Conflict),
            Self::Log(TransactionLogError::Domain(error)) => ApplyError::Domain(store_error(error)),
            Self::Log(TransactionLogError::Driver(error)) => ApplyError::Driver(error),
        }
    }

    pub(in crate::store) fn into_log(self) -> TransactionLogError {
        match self {
            Self::LegacyTurnUnsettled => SandboxStoreError::SequenceConflict.into(),
            Self::LegacyConflict => SandboxStoreError::Conflict.into(),
            Self::Log(error) => error,
        }
    }
}
