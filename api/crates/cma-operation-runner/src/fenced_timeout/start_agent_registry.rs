//! Process-local owner selection at the Agent runtime registry.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("start_agent_registry_spec.rs");

/// Rule — Use the task's owner for its own Agent when registry ownership is configured.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures registry_owner_for_target_result(configured, target, observed, selected),
))]
pub fn registry_owner_for_target<'a, Owner>(
    configured: bool,
    target: &str,
    observed: Option<(&str, &'a Owner)>,
) -> Option<&'a Owner> {
    match observed {
        Some((agent, owner)) if configured && agent == target => Some(owner),
        _ => None,
    }
}
