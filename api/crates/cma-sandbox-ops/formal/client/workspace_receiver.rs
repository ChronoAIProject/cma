use std::cmp::Ordering;
use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_ops::workspace_worker::receiver_rules::*;

verus! {

pub fn check_workspace_receiver_parent_rule(status: SandboxStatus) {
    let allowed = workspace_receiver_parent_allowed(status);
    assert(allowed <==> status is Active || status is Provisioning); // checks workspace_receiver_parent_rule with check_workspace_receiver_parent_rule in workspace_receiver::receiver_confirmation_only_applies_to_bootstrapped_parents
    let live = workspace_receiver_parent_allowed(SandboxStatus::Active);
    assert(live);
    let creating = workspace_receiver_parent_allowed(SandboxStatus::Provisioning);
    assert(creating);
    let paused = workspace_receiver_parent_allowed(SandboxStatus::Paused);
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

pub fn check_workspace_owner_entry_rule(custody: Option<u64>, status: SandboxStatus) {
    let result = workspace_owner_entry(custody, status);
    let ghost expected = match custody {
        None => WorkspaceOwnerEntry::Unowned,
        Some(value) if status is Active || status is Provisioning => WorkspaceOwnerEntry::Confirm(value),
        Some(_) => WorkspaceOwnerEntry::Refused,
    };
    assert(result == expected); // checks workspace_owner_entry_rule with check_workspace_owner_entry_rule in workspace_receiver::confirmation_keeps_the_original_owner
    let absent = workspace_owner_entry::<u64>(None, SandboxStatus::Paused);
    assert(absent is Unowned);
    let refused = workspace_owner_entry(Some(47u64), SandboxStatus::Paused);
    assert(refused is Refused);
    let granted = workspace_owner_entry(Some(47u64), SandboxStatus::Active);
    assert(granted == WorkspaceOwnerEntry::Confirm(47u64));
}

pub fn check_workspace_owner_check_rule(expected: &str, confirmed: &str, remaining: Option<Ordering>) {
    let route = workspace_owner_check(expected, confirmed, remaining);
    assert((route is ReadClock <==> expected@ == confirmed@ && remaining.is_none()) && (route is Confirmed <==> expected@ == confirmed@ && remaining == Some(Ordering::Less))); // checks workspace_owner_check_rule with check_workspace_owner_check_rule in workspace_receiver::confirmation_keeps_the_original_owner
    let wrong = workspace_owner_check("original", "other", None);
    assert(wrong is Refused);
    let expired = workspace_owner_check("original", "original", Some(Ordering::Equal));
    assert(expired is Refused);
    let granted = workspace_owner_check("original", "original", Some(Ordering::Less));
    assert(granted is Confirmed);
}

}
