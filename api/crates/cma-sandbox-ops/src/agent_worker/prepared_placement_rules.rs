#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_placement_rules_spec.rs");

/// Rule — The acquired placement must name the original Agent and Sandbox in one observation.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures prepared_placement_rule(observed, agent, sandbox, allowed)))]
pub fn prepared_placement_matches(
    observed: Option<(&str, &str)>,
    agent: &str,
    sandbox: &str,
) -> bool {
    matches!(observed, Some((actual_agent, actual_sandbox)) if actual_agent == agent && actual_sandbox == sandbox)
}
