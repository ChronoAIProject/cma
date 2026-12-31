//! Which failure a startup rollback publishes, and what a refused settlement reports.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use cma_operation_runner::fenced_timeout::RollbackCause;

/// The public failure of a startup: a class with its text, or the stored skill refusal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StartupFailure<S> {
    Named(&'static str, &'static str),
    Skill(S),
}

/// A skill refusal explains only a refused start. Credential expiry never rolls back a startup.
#[cfg_attr(verus_keep_ghost, verus_spec(failure =>
    ensures startup_failure_rule(cause, skill, failure),
))]
pub fn failure_of<S>(
    cause: RollbackCause,
    skill: Option<S>,
) -> Result<StartupFailure<S>, &'static str> {
    match (cause, skill) {
        (RollbackCause::Deadline, None) => Ok(StartupFailure::Named(
            "agent_startup_deadline",
            "The admitted Agent startup deadline elapsed",
        )),
        (RollbackCause::EffectRefused, None) => Ok(StartupFailure::Named(
            "agent_startup_refused",
            "The receiver refused the admitted Agent startup",
        )),
        (RollbackCause::EffectRefused, Some(skill)) => Ok(StartupFailure::Skill(skill)),
        (RollbackCause::Deadline, Some(_)) => Err("Deadline rollback has an Agent skill refusal"),
        (RollbackCause::CreateCredentialExpiry, _) => {
            Err("Sandbox credential expiry cannot roll back Agent startup")
        }
    }
}

/// The refusals of a command settlement that the store tells apart.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommandRefusal {
    StaleClaim,
    Conflict,
    Other,
}

/// A settlement that another writer has overtaken may be tried again. Any other refusal is corrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(overtaken =>
    ensures startup_settlement_rule(refusal, overtaken),
))]
pub fn settlement_overtaken(refusal: CommandRefusal) -> bool {
    match refusal {
        CommandRefusal::StaleClaim | CommandRefusal::Conflict => true,
        CommandRefusal::Other => false,
    }
}
