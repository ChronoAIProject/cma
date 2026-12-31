//! Preserve the control error of a legacy semantic refusal separately from log storage failures.

use cma_core_store::control_publication_error::rules::{
    control_failure, log_failure, ControlFailure, LogFailure, Publication, StorageFailure,
};

use super::super::{store_error, ApplyError};
use crate::store::agent_log_integrity::TransactionLogError;
use layer2_core::sandbox::store::{AgentControlStoreError, SandboxStoreError};

pub(in crate::store) enum PublicationError {
    Log(TransactionLogError),
    LegacyTurnUnsettled,
    LegacyConflict,
}

impl From<TransactionLogError> for PublicationError {
    // formal: no decision — Wrap the original transaction log error.
    fn from(error: TransactionLogError) -> Self {
        Self::Log(error)
    }
}

impl From<SandboxStoreError> for PublicationError {
    // formal: no decision — Wrap the original domain error using the log error type.
    fn from(error: SandboxStoreError) -> Self {
        Self::Log(error.into())
    }
}

impl PublicationError {
    // formal: core — Carry the driver's original error and map the two control refusals. | control_publication_error::rules::control_failure
    pub(in crate::store) fn into_control(self) -> ApplyError {
        let publication = match self {
            Self::LegacyTurnUnsettled => Publication::LegacyTurnUnsettled,
            Self::LegacyConflict => Publication::LegacyConflict,
            Self::Log(error) => Publication::Log(match error {
                TransactionLogError::Domain(SandboxStoreError::AgentLogCapacityExceeded) => {
                    StorageFailure::Capacity
                }
                TransactionLogError::Domain(error) => StorageFailure::Domain(error),
                TransactionLogError::Driver(error) => StorageFailure::Driver(error),
            }),
        };
        match control_failure(publication) {
            ControlFailure::TurnUnsettled => {
                ApplyError::Domain(AgentControlStoreError::RestartTurnUnsettled)
            }
            ControlFailure::Conflict => ApplyError::Domain(AgentControlStoreError::Conflict),
            ControlFailure::Domain(error) => ApplyError::Domain(store_error(error)),
            ControlFailure::Driver(error) => ApplyError::Driver(error),
        }
    }

    // formal: core — Preserve the log error exactly and map the two legacy refusals. | control_publication_error::rules::log_failure
    pub(in crate::store) fn into_log(self) -> TransactionLogError {
        let publication = match self {
            Self::LegacyTurnUnsettled => Publication::LegacyTurnUnsettled,
            Self::LegacyConflict => Publication::LegacyConflict,
            Self::Log(error) => Publication::Log(error),
        };
        match log_failure(publication) {
            LogFailure::SequenceConflict => SandboxStoreError::SequenceConflict.into(),
            LogFailure::Conflict => SandboxStoreError::Conflict.into(),
            LogFailure::Unchanged(error) => error,
        }
    }
}
