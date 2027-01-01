#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("owner_control_rules_spec.rs");

// Rule — An Agent target may reach the remote router exactly when there is no scoped local owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == owner_route_rule(target, owner_present)))]
pub fn owner_route_allowed(target: Option<&str>, owner_present: bool) -> bool {
    target.is_some() && !owner_present
}
