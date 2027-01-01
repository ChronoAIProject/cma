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
    // formal: blocked — Carry the driver's original error and map the two control refusals. | cross-crate call | Core Store proves control_failure. This function names each error of the log transaction for it and renders the answer as an apply error. | store::agent_control_transaction::restart_publication::error::tests::control_refusals_and_storage_failures_keep_their_meaning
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

    // formal: blocked — Preserve the log error exactly and map the two legacy refusals. | cross-crate call | Core Store proves log_failure. This function names each refusal for it and renders the answer as a log error. | store::agent_control_transaction::restart_publication::error::tests::control_refusals_and_storage_failures_keep_their_meaning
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

#[cfg(test)]
mod tests {
    use super::*;

    fn refusal(error: PublicationError) -> AgentControlStoreError {
        match error.into_control() {
            ApplyError::Domain(error) => error,
            ApplyError::Driver(error) => panic!("unexpected driver error: {error}"),
        }
    }

    #[test]
    fn control_refusals_and_storage_failures_keep_their_meaning() {
        assert_eq!(
            refusal(PublicationError::LegacyTurnUnsettled),
            AgentControlStoreError::RestartTurnUnsettled
        );
        assert_eq!(
            refusal(PublicationError::LegacyConflict),
            AgentControlStoreError::Conflict
        );
        assert_eq!(
            refusal(SandboxStoreError::AgentLogCapacityExceeded.into()),
            AgentControlStoreError::RestartTurnUnsettled
        );
        assert_eq!(
            refusal(SandboxStoreError::NotFound.into()),
            AgentControlStoreError::NotFound
        );
        let driver = TransactionLogError::Driver(mongodb::error::Error::custom("connection lost"));
        assert!(matches!(
            PublicationError::from(driver).into_control(),
            ApplyError::Driver(error) if error.get_custom::<&str>() == Some(&"connection lost")
        ));

        // The log keeps its own names for both refusals and its storage failures unchanged.
        assert!(matches!(
            PublicationError::LegacyTurnUnsettled.into_log(),
            TransactionLogError::Domain(SandboxStoreError::SequenceConflict)
        ));
        assert!(matches!(
            PublicationError::LegacyConflict.into_log(),
            TransactionLogError::Domain(SandboxStoreError::Conflict)
        ));
        assert!(matches!(
            PublicationError::from(SandboxStoreError::AgentLogCapacityExceeded).into_log(),
            TransactionLogError::Domain(SandboxStoreError::AgentLogCapacityExceeded)
        ));
        assert!(matches!(
            PublicationError::from(SandboxStoreError::Corrupt("log row".into())).into_log(),
            TransactionLogError::Domain(SandboxStoreError::Corrupt(detail)) if detail == "log row"
        ));
        let driver = TransactionLogError::Driver(mongodb::error::Error::custom("connection lost"));
        assert!(matches!(
            PublicationError::from(driver).into_log(),
            TransactionLogError::Driver(error)
                if error.get_custom::<&str>() == Some(&"connection lost")
        ));
    }
}
