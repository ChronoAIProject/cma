use cma_sandbox_ops::lifecycle_public_repository_rules::{
    lifecycle_public_image_allocation, lifecycle_public_pin_matches, LifecyclePublicPin,
    LifecyclePublicResolution::*,
};
use vstd::prelude::*;

verus! {

pub fn check_lifecycle_public_image_allocation_rule() {
    proof {
        reveal_strlit("first");
        reveal_strlit("admitted");
    }
    let images = ["first", "admitted"];
    let foreign = ["first"];
    proof {
        assert(images@[1] == "admitted");
        assert("first"@[0] != "admitted"@[0]);
        assert(foreign@.len() == 1 && foreign@[0] == "first");
    }
    let later = lifecycle_public_image_allocation(Some(true), Some(true), Some("admitted"), Some(&images));
    let missing = lifecycle_public_image_allocation(Some(true), Some(true), Some("admitted"), Some(&foreign));
    let managed_disabled = lifecycle_public_image_allocation(Some(true), Some(false), Some("admitted"), Some(&images));
    let no_image = lifecycle_public_image_allocation(Some(true), Some(true), None, Some(&images));
    assert(later && !missing && !managed_disabled && !no_image); // checks lifecycle_public_image_allocation_rule with lifecycle_public_repository_client::check_lifecycle_public_image_allocation_rule in lifecycle_validation::public_preflight_uses_the_exact_runtime_image_roster
}

pub fn check_lifecycle_public_pin_matches_rule() {
    proof {
        reveal_strlit("original");
        reveal_strlit("other");
        reveal_strlit("recorded");
        reveal_strlit("different");
    }
    let pin = LifecyclePublicPin { url: "original", commit: "recorded" };
    let exact = lifecycle_public_pin_matches(pin, Resolved(pin));
    let changed_url = lifecycle_public_pin_matches(pin, Resolved(LifecyclePublicPin { url: "other", ..pin }));
    let changed_commit = lifecycle_public_pin_matches(pin, Resolved(LifecyclePublicPin { commit: "different", ..pin }));
    let timed_out = lifecycle_public_pin_matches(pin, TimedOut);
    let unavailable = lifecycle_public_pin_matches(pin, Unavailable);
    assert(exact && !changed_url && !changed_commit && !timed_out && !unavailable); // checks lifecycle_public_pin_matches_rule with lifecycle_public_repository_client::check_lifecycle_public_pin_matches_rule in lifecycle_validation::public_preflight_requires_both_original_pin_fields
}


pub fn check_lifecycle_public_owned_allocation_rule(operation: &str, another: &str)
    requires operation@ != another@,
{
    use cma_sandbox_ops::lifecycle_public_repository_rules::{
        lifecycle_public_owned_allocation, LifecyclePublicOwnedSandbox,
        LifecyclePublicOwnedAllocation::*,
    };
    let unrelated = [
        LifecyclePublicOwnedSandbox { id: "foreign", lifecycle_operation: Some(another) },
        LifecyclePublicOwnedSandbox { id: "manual", lifecycle_operation: None },
    ];
    let exact = LifecyclePublicOwnedSandbox { id: "retained", lifecycle_operation: Some(operation) };
    let none = lifecycle_public_owned_allocation(operation, None, &unrelated);
    let single = lifecycle_public_owned_allocation(operation, None, &[unrelated[0], exact]);
    let keep = lifecycle_public_owned_allocation(operation, Some("previous"), &unrelated);
    let across_pages = lifecycle_public_owned_allocation(operation, Some("previous"), &[exact]);
    let twice = lifecycle_public_owned_allocation(operation, None, &[exact, exact]);
    assert(none is Absent && single == Found("retained") && keep == Found("previous") && across_pages is Duplicate && twice is Duplicate); // checks lifecycle_public_owned_allocation_rule with lifecycle_public_repository_client::check_lifecycle_public_owned_allocation_rule in lifecycle_validation::public_preflight_retains_exactly_one_owned_allocation_across_pages
}


pub fn check_lifecycle_public_retry_route_rule() {
    use cma_sandbox_ops::lifecycle_public_repository_rules::{
        lifecycle_public_retry_route, LifecyclePublicRetryRoute::*,
    };
    let missing = lifecycle_public_retry_route(None, Some("sandbox"));
    let existing = lifecycle_public_retry_route(Some(""), Some("sandbox"));
    let recovering = lifecycle_public_retry_route(Some("request"), None);
    assert(missing == MissingTask && existing == UseExisting && recovering == RecoverOwned); // checks lifecycle_public_retry_route_rule with lifecycle_public_repository_client::check_lifecycle_public_retry_route_rule in lifecycle_validation::public_retry_waits_or_marks_before_applying_the_original_pin
}

pub fn check_lifecycle_public_pin_application_rule() {
    use cma_sandbox_ops::lifecycle_public_repository_rules::lifecycle_public_pin_application;
    let pin = LifecyclePublicPin { url: "original repository", commit: "recorded commit" };
    let applied = lifecycle_public_pin_application(pin, true, true);
    let invalid_archive = lifecycle_public_pin_application(pin, false, true);
    let missing_repository = lifecycle_public_pin_application(pin, true, false);
    assert(applied == Some(pin) && invalid_archive.is_none() && missing_repository.is_none()); // checks lifecycle_public_pin_application_rule with lifecycle_public_repository_client::check_lifecycle_public_pin_application_rule in lifecycle_validation::public_pin_application_uses_the_original_snapshot
}

}
