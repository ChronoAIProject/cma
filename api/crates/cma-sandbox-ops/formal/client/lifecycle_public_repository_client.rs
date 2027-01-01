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

}
