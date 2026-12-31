//! Decide whether the pinned Agents follow their Sandbox, and what a refused Agent ends.
use crate::agent_admission_errors::rules::AdmissionError;
use cma_operation_runner::fenced_timeout::Confirmed;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — The pinned Agents are admitted only by the transaction that publishes their Sandbox. A replayed publication has them already.
#[cfg_attr(verus_keep_ghost, verus_spec(admits => ensures agent_roster_parent_rule(*parent, admits)))]
pub fn admits_roster(parent: &Confirmed<()>) -> bool {
    matches!(parent, Confirmed::Applied(()))
}

// Rule — A refused Agent is reported as the refusal of the roster, also when it exists already. A driver error ends the whole publication.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures agent_roster_refusal_rule(error, duplicate, refusal)))]
pub fn roster_refusal<D, E>(error: AdmissionError<D, E>, duplicate: D) -> Result<D, E> {
    match error {
        AdmissionError::Domain(error) => Ok(error),
        AdmissionError::AgentDuplicate => Ok(duplicate),
        AdmissionError::Driver(error) => Err(error),
    }
}
