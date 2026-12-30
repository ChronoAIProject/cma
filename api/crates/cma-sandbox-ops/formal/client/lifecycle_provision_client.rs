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
    let accepted = lifecycle_canary_profiles(true, true, true, true);
    assert(accepted);
    let revision = lifecycle_canary_profiles(true, false, true, true);
    assert(!revision); // checks lifecycle_canary_profiles_rule with lifecycle_provision_client::check_lifecycle_canary_profiles_rule in lifecycle_provision::lifecycle_canary_profiles_rule
}
pub fn check_lifecycle_early_bootstrap_rule() {
    let accepted = lifecycle_early_bootstrap(true, false);
    assert(accepted);
    let consumed = lifecycle_early_bootstrap(true, true);
    assert(!consumed); // checks lifecycle_early_bootstrap_rule with lifecycle_provision_client::check_lifecycle_early_bootstrap_rule in lifecycle_provision::lifecycle_early_bootstrap_rule
}
pub fn check_lifecycle_inherited_scope_rule(grants: &[bool]) {
    let granted = lifecycle_inherited_scope(grants);
    assert(granted ==> forall|j: int| 0 <= j < grants@.len() ==> grants@[j]);
    let allowed = &[true, true];
    let accepted = lifecycle_inherited_scope(allowed);
    assert(accepted);
    let refused = &[true, false];
    let missing = lifecycle_inherited_scope(refused);
    assert(!missing); // checks lifecycle_inherited_scope_rule with lifecycle_provision_client::check_lifecycle_inherited_scope_rule in lifecycle_provision::lifecycle_inherited_scope_rule
}
}
