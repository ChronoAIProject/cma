use cma_am_mongo_primitives::guarded::GuardedWriteError;
use layer2_core::sandbox::agent_io::CommandLedgerError;
use layer2_core::sandbox::store::SandboxStoreError;

use super::invalid;
use crate::store::agent_log_integrity::TransactionLogError;
use crate::store::AgentCommandApplyError;

#[derive(Debug)]
pub(in crate::store::agent_log_segments::startup_failure) enum ApplyError {
    Driver(mongodb::error::Error),
    Domain(SandboxStoreError),
    Command(CommandLedgerError),
}

impl ApplyError {
    pub(in crate::store::agent_log_segments::startup_failure) fn log(
        error: TransactionLogError,
    ) -> Self {
        match error {
            TransactionLogError::Driver(error) => Self::Driver(error),
            TransactionLogError::Domain(error) => Self::Domain(error),
        }
    }
    pub(in crate::store::agent_log_segments::startup_failure) fn command(
        error: AgentCommandApplyError,
    ) -> Self {
        match error {
            AgentCommandApplyError::Driver(error) => Self::Driver(error),
            AgentCommandApplyError::Domain(error) => Self::Command(error),
        }
    }
}

impl From<mongodb::error::Error> for ApplyError {
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

impl From<SandboxStoreError> for ApplyError {
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(error)
    }
}

impl From<GuardedWriteError> for ApplyError {
    fn from(error: GuardedWriteError) -> Self {
        match error {
            GuardedWriteError::Mongo(error) => Self::Driver(error),
            GuardedWriteError::Invalid(error) => invalid(error),
        }
    }
}

impl ApplyError {
    pub(in crate::store::agent_log_segments::startup_failure) fn into_store(
        self,
    ) -> SandboxStoreError {
        match self {
            Self::Driver(error) => unavailable(error),
            Self::Domain(error) => error,
            Self::Command(CommandLedgerError::StaleClaim | CommandLedgerError::Conflict) => {
                SandboxStoreError::Conflict
            }
            Self::Command(error) => SandboxStoreError::Corrupt(format!(
                "Original startup settlement refused: {}",
                error.code()
            )),
        }
    }
}

pub(in crate::store::agent_log_segments::startup_failure) fn unavailable(
    error: mongodb::error::Error,
) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

pub(in crate::store::agent_log_segments::startup_failure) fn startup_failure(
    cause: crate::sandbox::worker::fenced_timeout::RollbackCause,
    reservation: &mongodb::bson::Document,
) -> Result<layer2_core::sandbox::TypedFailure, ApplyError> {
    use crate::sandbox::worker::fenced_timeout::RollbackCause;
    use crate::store::startup_open::{StartupSkillFailure, SKILL_FAILURE};
    use layer2_core::sandbox::TypedFailure;
    use mongodb::bson::deserialize_from_bson;
    let skill_failure = reservation
        .get(SKILL_FAILURE)
        .cloned()
        .map(deserialize_from_bson::<StartupSkillFailure>)
        .transpose()
        .map_err(invalid)?;
    Ok(match (cause, skill_failure) {
        (RollbackCause::Deadline, None) => TypedFailure {
            class: "agent_startup_deadline".into(),
            detail: "The admitted Agent startup deadline elapsed".into(),
        },
        (RollbackCause::EffectRefused, None) => TypedFailure {
            class: "agent_startup_refused".into(),
            detail: "The receiver refused the admitted Agent startup".into(),
        },
        (RollbackCause::EffectRefused, Some(skill_failure)) => skill_failure.public_failure(),
        (RollbackCause::Deadline, Some(_)) => {
            return Err(invalid("Deadline rollback has an Agent skill refusal"))
        }
        (RollbackCause::CreateCredentialExpiry, _) => {
            return Err(invalid(
                "Sandbox credential expiry cannot roll back Agent startup",
            ))
        }
    })
}
