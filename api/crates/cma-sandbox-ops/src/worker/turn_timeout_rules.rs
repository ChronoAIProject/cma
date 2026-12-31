//! Admission of the current turn timeout for a retained sweep candidate.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("turn_timeout_rules_spec.rs");

// Rule — Read the recorded command only from an armed policy with the discovered deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures turn_timeout_candidate_rule(observed, deadline, result)))]
pub fn turn_timeout_candidate<T>(
    observed: Option<(&T, bool, i64)>,
    deadline: i64,
) -> Option<&T> {
    match observed {
        Some((policy, true, armed_deadline)) if armed_deadline == deadline => Some(policy),
        _ => None,
    }
}
