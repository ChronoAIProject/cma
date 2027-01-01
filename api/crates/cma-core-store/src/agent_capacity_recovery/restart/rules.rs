//! Decide what one recorded recovery of a disconnected Agent means for its restart.
use crate::{
    agent_access_requests::owner_authority::begins_with,
    agent_capacity_recovery::result_rules::ResultPhase,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The next step after one candidate was read again.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetainedStep<T> {
    /// The candidate has no publication of its own, so nothing is proved.
    Wait,
    /// Unsettled work never opens the restart. A later candidate may.
    Next,
    /// Completed work still has to be the current result.
    Prove(T),
}

// Rule — Only completed work that was found again goes to the last proof, and a missing one ends the search.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures recovery_retained_step_rule(stored, phase, step)))]
pub fn retained_step<T>(stored: Option<T>, phase: Option<ResultPhase>) -> RetainedStep<T> {
    match (stored, phase) {
        (Some(stored), Some(ResultPhase::Completed)) => RetainedStep::Prove(stored),
        (Some(_), Some(_)) => RetainedStep::Next,
        _ => RetainedStep::Wait,
    }
}

// Rule — Only a publication for this Agent, incarnation and prefix can supply recovery evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures recovery_publication_predicate(agent, incarnation, stored_agent, stored_incarnation, key, prefix, accepted)))]
pub fn recovery_publication_matches(
    agent: &str,
    incarnation: &str,
    stored_agent: Option<&str>,
    stored_incarnation: Option<&str>,
    key: Option<&[u8]>,
    prefix: &[u8],
) -> bool {
    let (Some(stored_agent), Some(stored_incarnation), Some(key)) =
        (stored_agent, stored_incarnation, key)
    else {
        return false;
    };
    stored_agent == agent && stored_incarnation == incarnation && begins_with(key, prefix)
}
