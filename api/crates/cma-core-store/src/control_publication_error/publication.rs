//! Preserve the control error of a legacy semantic refusal separately from log storage failures.

use super::rules::{
    control_failure, log_failure, ControlFailure, LogFailure, Publication, StorageFailure,
};

use crate::agent_log_segments::TransactionLogError;
use layer2_core::sandbox::store::SandboxStoreError;

pub enum PublicationError {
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
    // formal: core — Carry the original driver and domain error or the exact control refusal. | MongoDB driver and domain error types | Project the concrete error once and return the proved routing result. | control_publication_error::rules::control_failure
    pub fn into_control(self) -> ControlFailure<SandboxStoreError, mongodb::error::Error> {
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
        control_failure(publication)
    }

    // formal: core — Preserve the log error exactly and map the two legacy refusals. | Domain and MongoDB driver errors | Return the exact log refusal and carry any original error unchanged. | control_publication_error::rules::log_failure
    pub fn into_log(self) -> TransactionLogError {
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
    use crate::agent_control_transaction::ApplyError;
    use layer2_core::sandbox::store::AgentControlStoreError;

    fn refusal(error: PublicationError) -> AgentControlStoreError {
        match ApplyError::from(error) {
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
            ApplyError::from(PublicationError::from(driver)),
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
