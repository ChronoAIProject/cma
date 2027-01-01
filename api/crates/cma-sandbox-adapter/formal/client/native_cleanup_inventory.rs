use cma_sandbox_adapter::cleanup_inventory_policy::*;
use vstd::prelude::*;

verus! {

pub fn captured_original_pod_counts_without_an_owner() {
    let captured = cleanup_pod_present(Some("captured"), Some("captured"), false);
    let owned = cleanup_pod_present(Some("new"), Some("captured"), true);
    let unrelated = cleanup_pod_present(Some("new"), Some("captured"), false);
    let no_evidence = cleanup_pod_present(None, None, false);
    assert(captured && owned && !unrelated && !no_evidence); // checks cleanup_pod_presence_rule with native_cleanup_inventory::captured_original_pod_counts_without_an_owner in native_cleanup_inventory::cleanup_checks_captured_pod_before_absence
}

pub fn absence_carries_only_the_usable_resource_version() {
    proof {
        reveal_strlit("42");
        reveal_strlit("");
    }
    let observed = cleanup_absence_version(Some("42"));
    let zero = cleanup_absence_version(Some("0"));
    let absent = cleanup_absence_version(None);
    let blank = cleanup_absence_version(Some(""));
    assert(observed@ == "42"@ && zero@ == "absent-get"@ && absent@ == "absent-get"@ && blank@ == "absent-get"@); // checks cleanup_absence_version_rule with native_cleanup_inventory::absence_carries_only_the_usable_resource_version in native_cleanup_inventory::cleanup_checks_captured_pod_before_absence
}

pub fn member_absence_requires_a_returned_version() {
    let named = member_pod_absence_proved(Some("42"));
    let absent = member_pod_absence_proved(Some("absent-get"));
    let pending = member_pod_absence_proved(None);
    assert(named && absent && !pending); // checks member_pod_absence_proved_rule with native_cleanup_inventory::member_absence_requires_a_returned_version in native_cleanup_inventory::cleanup_checks_captured_pod_before_absence
}

pub fn successor_refuses_the_original_even_when_owned() {
    let original = cleanup_successor(Some("before"), "before", true);
    let foreign = cleanup_successor(Some("after"), "before", false);
    let successor = cleanup_successor(Some("after"), "before", true);
    assert((original is Original) && (foreign is Unowned) && (successor is Successor)); // checks cleanup_successor_rule with native_cleanup_inventory::successor_refuses_the_original_even_when_owned in native_cleanup_inventory::cleanup_successor_requires_new_owned_pod
}

pub fn home_replacement_refuses_before_ownership() {
    let replaced = cleanup_retirement_volume(Some("home"), Some("new"), "home", "old", true, true);
    let native = cleanup_retirement_volume(Some("home"), Some("old"), "home", "old", true, false);
    let legacy = cleanup_retirement_volume(Some("home"), Some("old"), "home", "old", false, false);
    let owned = cleanup_retirement_volume(Some("other"), Some("new"), "home", "old", false, true);
    assert((replaced is Replaced) && (native is Present) && (legacy is Absent) && (owned is Present)); // checks cleanup_retirement_volume_rule with native_cleanup_inventory::home_replacement_refuses_before_ownership in native_cleanup_inventory::cleanup_preserves_the_exact_retired_home
}

pub fn claim_owner_requires_the_same_named_controller() {
    let exact = cleanup_owner_matches("v1", "v1", "SandboxClaim", "claim", "claim", "uid", "uid", Some(true));
    let wrong_name = cleanup_owner_matches("v1", "v1", "SandboxClaim", "other", "claim", "uid", "uid", Some(true));
    let follower = cleanup_owner_matches("v1", "v1", "SandboxClaim", "claim", "claim", "uid", "uid", None);
    assert(exact && !wrong_name && !follower); // checks cleanup_owner_rule with native_cleanup_inventory::claim_owner_requires_the_same_named_controller in native_cleanup_inventory::cleanup_refuses_another_claim_owner
}


pub fn cleanup_requires_exact_identity_and_resource_version() {
    proof {
        reveal_strlit("17");
        reveal_strlit("");
    }
    let exact = cleanup_member_identity(Some("fixture"), "fixture", Some("agents.x-k8s.io/v1beta1"), Some("Sandbox"), true, Some("17"), true, 1, true);
    let no_version = cleanup_member_identity(Some("fixture"), "fixture", Some("agents.x-k8s.io/v1beta1"), Some("Sandbox"), true, None, true, 1, true);
    let blank_version = cleanup_member_identity(Some("fixture"), "fixture", Some("agents.x-k8s.io/v1beta1"), Some("Sandbox"), true, Some(""), true, 1, true);
    let other_api = cleanup_member_identity(Some("fixture"), "fixture", Some("v1"), Some("Sandbox"), true, Some("17"), true, 1, true);
    let duplicate = cleanup_member_identity(Some("fixture"), "fixture", Some("agents.x-k8s.io/v1beta1"), Some("Sandbox"), true, Some("17"), true, 2, true);
    assert(exact && !no_version && !blank_version && !other_api && !duplicate); // checks cleanup_member_identity_rule with native_cleanup_inventory::cleanup_requires_exact_identity_and_resource_version in native_cleanup_inventory::cleanup_refuses_another_claim_owner
}

pub fn namespace_uses_the_observed_name_and_rejects_missing() {
    proof { reveal_strlit("fixture"); reveal_strlit("foreign"); }
    let exact = cleanup_namespace_matches(Some("fixture"), "fixture");
    let foreign = cleanup_namespace_matches(Some("foreign"), "fixture");
    let missing = cleanup_namespace_matches(None, "fixture");
    assert(exact && !foreign && !missing); // checks cleanup_namespace_rule with native_cleanup_inventory::namespace_uses_the_observed_name_and_rejects_missing in native_cleanup_inventory::cleanup_rejects_missing_namespace_before_identity
}

}
