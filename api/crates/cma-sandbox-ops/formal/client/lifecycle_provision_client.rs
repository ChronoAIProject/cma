use cma_sandbox_ops::lifecycle_provision_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_lifecycle_ready_agent_rule(live: bool, starting: bool) {
    let ready = lifecycle_ready_agent(live, starting);
    assert(ready ==> live && !starting);
    let accepted = lifecycle_ready_agent(true, false);
    assert(accepted);
    let pending = lifecycle_ready_agent(true, true);
    assert(!pending); // checks lifecycle_ready_agent_rule with lifecycle_provision_client::check_lifecycle_ready_agent_rule in lifecycle_provision::lifecycle_ready_agent_rule
}
pub fn check_lifecycle_pool_rule(parent: bool, machine: bool) {
    let pool = lifecycle_pool(parent, machine);
    assert(pool is Existing ==> parent);
    let fresh = lifecycle_pool(false, true);
    assert(fresh is Machine);
    let retained = lifecycle_pool(true, true);
    assert(retained is Existing); // checks lifecycle_pool_rule with lifecycle_provision_client::check_lifecycle_pool_rule in lifecycle_provision::lifecycle_pool_rule
}
pub fn check_lifecycle_desktop_image_rule(available: bool, temporary: bool, parent: bool) {
    let decision = lifecycle_desktop_image(available, temporary, parent);
    assert(decision is CapabilityImage ==> available && !parent);
    let refused = lifecycle_desktop_image(false, true, false);
    assert(refused is Unavailable);
    let retained = lifecycle_desktop_image(true, false, true);
    assert(retained is RetainedImage); // checks lifecycle_desktop_image_rule with lifecycle_provision_client::check_lifecycle_desktop_image_rule in lifecycle_provision::lifecycle_desktop_image_rule
}
pub fn check_lifecycle_canary_profiles_rule() {
    let exact = CanaryProfiles { agent: ("a", 7), workspace: ("w", 8), sandbox: ("s", 9) };
    let accepted = lifecycle_canary_profiles(exact, exact);
    assert(accepted);
    let stale = CanaryProfiles { agent: ("a", 6), ..exact };
    let refused = lifecycle_canary_profiles(stale, exact);
    assert(!refused); // checks lifecycle_canary_profiles_rule with lifecycle_provision_client::check_lifecycle_canary_profiles_rule in lifecycle_provision::lifecycle_canary_profiles_rule
}
pub fn check_lifecycle_early_bootstrap_rule() {
    let accepted = lifecycle_early_bootstrap(true, false);
    assert(accepted);
    let consumed = lifecycle_early_bootstrap(true, true);
    assert(!consumed); // checks lifecycle_early_bootstrap_rule with lifecycle_provision_client::check_lifecycle_early_bootstrap_rule in lifecycle_provision::lifecycle_early_bootstrap_rule
}
pub fn check_lifecycle_inherited_scope_rule(requested: &[&str], inherited: &[&str]) {
    let granted = lifecycle_inherited_scope(requested, inherited);
    assert forall|i: int| granted && 0 <= i < requested@.len() implies
        (exists|j: int| 0 <= j < inherited@.len() && (#[trigger] requested@[i])@ == inherited@[j]@) by {
        assert(cma_sandbox_ops::operation_rules::binding_alias_contains(inherited@, requested@[i]));
    }
    let have = &["base", "extra"];
    let allowed = &["extra", "base"];
    assert(allowed@.len() == 2 && have@.len() == 2);
    assert(allowed@[0]@ == have@[1]@ && allowed@[1]@ == have@[0]@);
    let accepted = lifecycle_inherited_scope(allowed, have);
    assert(accepted); // checks lifecycle_inherited_scope_rule with lifecycle_provision_client::check_lifecycle_inherited_scope_rule in lifecycle_provision::lifecycle_inherited_scope_rule
    let rejected = &["unknown"];
    let missing = lifecycle_inherited_scope(rejected, have);
    assert(!missing);
}
}
