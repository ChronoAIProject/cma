//! Require a retained Launch when any Trigger input evidence remains.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_admission_protocol_rules_spec.rs");

// Rule — Retain the observed Launch for receipt validation. A missing Launch conflicts only when at least one associated receipt exists.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures selected_trigger_launch_result(launch, input, binding, conflict, result)))]
pub fn selected_trigger_launch<T, E>(
    launch: Option<T>,
    input: bool,
    binding: bool,
    conflict: E,
) -> Result<Option<T>, E> {
    if launch.is_none() && (input || binding) {
        Err(conflict)
    } else {
        Ok(launch)
    }
}
