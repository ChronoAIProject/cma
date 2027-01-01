//! One error for every step of a failed startup, and the failure that its Agent shows.

use cma_operation_runner::fenced_timeout::RollbackCause;
use layer2_core::sandbox::{agent_io::CommandLedgerError, store::SandboxStoreError, TypedFailure};
use mongodb::bson::{deserialize_from_bson, Document};

use crate::{
    agent_commands::ApplyError as AgentCommandApplyError,
    agent_log_segments::TransactionLogError,
    guarded::GuardedWriteError,
    sandbox_storage::event_append::EventAppendError,
    startup_open::{StartupSkillFailure, SKILL_FAILURE},
};

#[doc(hidden)]
pub mod rules;
use rules::{failure_of, settlement_overtaken, CommandRefusal, StartupFailure};

#[derive(Debug)]
pub enum ApplyError {
    Driver(mongodb::error::Error),
    Domain(SandboxStoreError),
    Command(CommandLedgerError),
}

impl ApplyError {
    // formal: blocked — Keep the kind of a refused log step. | MongoDB driver error | Both kinds keep their own error. | agent_startup_failure_class::every_refusal_keeps_its_kind_and_error
    pub fn log(error: TransactionLogError) -> Self {
        match error {
            TransactionLogError::Driver(error) => Self::Driver(error),
            TransactionLogError::Domain(error) => Self::Domain(error),
        }
    }
    // formal: blocked — Keep the kind of a refused event. | MongoDB driver error | Both kinds keep their own error. | agent_startup_failure_class::every_refusal_keeps_its_kind_and_error
    pub fn event(error: EventAppendError) -> Self {
        match error {
            EventAppendError::Driver(error) => Self::Driver(error),
            EventAppendError::Domain(error) => Self::Domain(error),
        }
    }
    // formal: blocked — Keep the kind of a refused command step. | MongoDB driver error | Both kinds keep their own error. | agent_startup_failure_class::every_refusal_keeps_its_kind_and_error
    pub fn command(error: AgentCommandApplyError) -> Self {
        match error {
            AgentCommandApplyError::Driver(error) => Self::Driver(error),
            AgentCommandApplyError::Domain(error) => Self::Command(error),
        }
    }
}

impl From<mongodb::error::Error> for ApplyError {
    // formal: no decision — Carry the driver error.
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

impl From<SandboxStoreError> for ApplyError {
    // formal: no decision — Carry the store error.
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(error)
    }
}

impl From<GuardedWriteError> for ApplyError {
    // formal: blocked — Keep the kind of a refused lifecycle write. | MongoDB driver error | A driver error is carried and an invalid row is corrupt with its own text. | agent_startup_failure_class::every_refusal_keeps_its_kind_and_error
    fn from(error: GuardedWriteError) -> Self {
        match error {
            GuardedWriteError::Mongo(error) => Self::Driver(error),
            GuardedWriteError::Invalid(error) => invalid(error),
        }
    }
}

impl ApplyError {
    // formal: core — Report an overtaken settlement as a conflict and any other refusal as corrupt. | MongoDB driver and store errors | A driver error is unavailable and a store error stays as it is. | agent_log_segments::startup_failure::projection::classification::rules::settlement_overtaken
    pub fn into_store(self) -> SandboxStoreError {
        match self {
            Self::Driver(error) => unavailable(error),
            Self::Domain(error) => error,
            Self::Command(error) => {
                if settlement_overtaken(command_refusal(&error)) {
                    return SandboxStoreError::Conflict;
                }
                SandboxStoreError::Corrupt(format!(
                    "Original startup settlement refused: {}",
                    error.code()
                ))
            }
        }
    }
}

impl ApplyError {
    // formal: blocked — Report a step of the startup to a writer of the lifecycle. | MongoDB driver error | A driver error is carried and any other keeps its own text. | agent_startup_failure_class::every_refusal_keeps_its_kind_and_error
    pub fn into_guarded(self) -> GuardedWriteError {
        match self {
            Self::Driver(error) => GuardedWriteError::Mongo(error),
            error => GuardedWriteError::Invalid(error.into_store().to_string()),
        }
    }
}

#[doc(hidden)]
// formal: blocked — Name the two refusals of an overtaken settlement. | Layer 2 command error | Decided by settlement_overtaken from this view. | agent_startup_failure_class::only_an_overtaken_settlement_is_a_conflict
pub fn command_refusal(error: &CommandLedgerError) -> CommandRefusal {
    match error {
        CommandLedgerError::StaleClaim => CommandRefusal::StaleClaim,
        CommandLedgerError::Conflict => CommandRefusal::Conflict,
        _ => CommandRefusal::Other,
    }
}

// formal: no decision — Report a driver error as unavailable with its original text.
pub fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

// formal: no decision — Report an invalid stored value as corrupt with its original text.
pub fn invalid(error: impl std::fmt::Display) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
}

// formal: core — Publish the failure that the cause and the stored skill refusal explain. | BSON decoder | Decode the skill refusal before the cause is read. A skill refusal names its own rule. | agent_log_segments::startup_failure::projection::classification::rules::failure_of
pub fn startup_failure(
    cause: RollbackCause,
    reservation: &Document,
) -> Result<TypedFailure, ApplyError> {
    let skill = reservation
        .get(SKILL_FAILURE)
        .cloned()
        .map(deserialize_from_bson::<StartupSkillFailure>)
        .transpose()
        .map_err(invalid)?;
    match failure_of(cause, skill).map_err(invalid)? {
        StartupFailure::Named(class, detail) => Ok(TypedFailure {
            class: class.into(),
            detail: detail.into(),
        }),
        StartupFailure::Skill(skill) => Ok(skill.public_failure()),
    }
}
