use cma_sandbox_contract::owner_control_rules::owner_route_allowed;
use vstd::prelude::*;

verus! {

pub fn check_owner_route(target: Option<&str>, owner_present: bool) {
    let result = owner_route_allowed(target, owner_present);
    assert(result == (target is Some && !owner_present)); // checks owner_route_rule with owner_control_client::check_owner_route in owner_control::tests::owner_router_uses_exact_scope_and_original_weak_custody
    let remote = owner_route_allowed(Some("agent"), false);
    let local = owner_route_allowed(Some("agent"), true);
    let non_agent = owner_route_allowed(None, false);
    assert(remote && !local && !non_agent);
}

}
