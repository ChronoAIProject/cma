//! Selection and exact snapshot reuse for inactivity evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Rule — Send exactly the live Agent to the existing segmented capture.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures activity_capture_agent_rule(live, agent, selected)))]
pub fn activity_capture_agent<T>(live: bool, agent: T) -> Option<T> {
    if live {
        Some(agent)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangedAgent;

/// Rule — An absent capture is distinct from an empty captured head. A changed Agent refuses reuse.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |a: &'a A, b: &'a A| #[trigger] equal.requires((a, b)),
    ensures scoped_activity_rule(observed, agent, equal, result)
))]
pub fn scoped_activity<'a, A, E, F: Fn(&'a A, &'a A) -> bool>(
    observed: Option<&'a (A, E)>,
    agent: &'a A,
    equal: F,
) -> Result<Option<&'a E>, ChangedAgent> {
    match observed {
        None => Ok(None),
        Some((captured, entry)) if equal(captured, agent) => Ok(Some(entry)),
        Some(_) => Err(ChangedAgent),
    }
}
