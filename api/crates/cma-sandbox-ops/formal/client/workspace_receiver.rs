use std::cmp::Ordering;
use cma_sandbox_ops::workspace_worker::receiver_rules::*;

verus! {

pub fn check_workspace_receiver_parent_rule(status: &str) {
    let allowed = workspace_receiver_parent_allowed(status);
    assert(allowed ==> status@ == "active"@ || status@ == "provisioning"@); // checks workspace_receiver_parent_rule with check_workspace_receiver_parent_rule in workspace_receiver::receiver_confirmation_only_applies_to_bootstrapped_parents
    let live = workspace_receiver_parent_allowed("active");
    assert(live);
    let creating = workspace_receiver_parent_allowed("provisioning");
    assert(creating);
    let paused = workspace_receiver_parent_allowed("paused");
    assert(!paused);
}

pub fn check_workspace_receiver_handle_rule(expected: &str, confirmed: &str) {
    let matches = workspace_receiver_handle_matches(expected, confirmed);
    assert(matches ==> expected@ == confirmed@); // checks workspace_receiver_handle_rule with check_workspace_receiver_handle_rule in workspace_receiver::receiver_is_bound_to_the_exact_handle
    let same = workspace_receiver_handle_matches("runtime", "runtime");
    assert(same);
    let wrong = workspace_receiver_handle_matches("runtime", "replacement");
    assert(!wrong);
}

pub fn check_workspace_receiver_lease_rule(relation: Ordering) {
    let live = workspace_receiver_lease_live(relation);
    assert(live ==> relation == Ordering::Less); // checks workspace_receiver_lease_rule with check_workspace_receiver_lease_rule in workspace_receiver::receiver_expiration_is_exclusive
    let before = workspace_receiver_lease_live(Ordering::Less);
    assert(before);
    let equal = workspace_receiver_lease_live(Ordering::Equal);
    assert(!equal);
    let later = workspace_receiver_lease_live(Ordering::Greater);
    assert(!later);
}

}
