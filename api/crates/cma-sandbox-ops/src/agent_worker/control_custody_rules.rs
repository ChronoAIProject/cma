use cma_sandbox_domain::lease::ActiveOpLease;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("control_custody_rules_spec.rs");

/// The original source of custody, including an explicitly withdrawn watch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AgentControlWatch<'a> {
    Untracked,
    Tracked(Option<&'a ActiveOpLease>),
}

/// Rule — Keep an untracked original. A tracked lease must carry the same stored
/// custody with unchanged or extended expiry, and an empty watch refuses.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_control_lease_rule(original, watch, result)))]
pub fn live_control_lease(
    original: &ActiveOpLease,
    watch: AgentControlWatch<'_>,
) -> Option<ActiveOpLease> {
    match watch {
        AgentControlWatch::Untracked => Some(original.copy_exact()),
        AgentControlWatch::Tracked(Some(current)) if current.renews(original) => {
            Some(current.copy_exact())
        }
        AgentControlWatch::Tracked(_) => None,
    }
}
