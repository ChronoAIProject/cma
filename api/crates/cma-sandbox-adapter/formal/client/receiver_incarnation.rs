use cma_sandbox_adapter::receiver_incarnation_policy::*;
use vstd::prelude::*;

verus! {

pub fn receiver_requires_expected_id_and_restarts() {
    proof { reveal_strlit("cid"); reveal_strlit(""); }
    let valid = receiver_expected_container(Some("cid"), Some(0));
    let missing = receiver_expected_container(None, Some(0));
    let empty = receiver_expected_container(Some(""), Some(0));
    let no_count = receiver_expected_container(Some("cid"), None);
    let negative = receiver_expected_container(Some("cid"), Some(-1));
    assert(valid == Some("cid") && missing.is_none() && empty.is_none() && no_count.is_none() && negative.is_none()); // checks receiver_expected_container_rule with receiver_incarnation::receiver_requires_expected_id_and_restarts in receiver_incarnation::only_the_exact_owned_runtime_can_supply_a_receiver
}

pub fn receiver_requires_isolated_pod_layout() {
    proof { reveal_strlit("runtime"); reveal_strlit("other"); }
    let valid = receiver_pod_layout(None, Some("runtime"), false, false, false);
    let host = receiver_pod_layout(Some(true), Some("runtime"), false, false, false);
    let multiple = receiver_pod_layout(Some(false), None, false, false, false);
    let foreign = receiver_pod_layout(None, Some("other"), false, false, false);
    let ephemeral = receiver_pod_layout(None, Some("runtime"), true, false, false);
    let observed_ephemeral = receiver_pod_layout(None, Some("runtime"), false, true, false);
    let restartable_init = receiver_pod_layout(None, Some("runtime"), false, false, true);
    assert(valid && !host && !multiple && !foreign && !ephemeral && !observed_ephemeral && !restartable_init); // checks receiver_pod_layout_rule with receiver_incarnation::receiver_requires_isolated_pod_layout in receiver_incarnation::only_the_exact_owned_runtime_can_supply_a_receiver
}

pub fn receiver_requires_exact_running_status() {
    proof { reveal_strlit("runtime"); reveal_strlit("other"); reveal_strlit("cid"); reveal_strlit("image"); reveal_strlit(""); }
    let valid = receiver_status_container("runtime", true, Some("cid"), "cid", "image");
    let wrong_name = receiver_status_container("other", true, Some("cid"), "cid", "image");
    let unready = receiver_status_container("runtime", false, Some("cid"), "cid", "image");
    let replaced = receiver_status_container("runtime", true, Some("other"), "cid", "image");
    let missing_id = receiver_status_container("runtime", true, None, "cid", "image");
    let empty_image = receiver_status_container("runtime", true, Some("cid"), "cid", "");
    assert(valid && !wrong_name && !unready && !replaced && !missing_id && !empty_image); // checks receiver_status_container_rule with receiver_incarnation::receiver_requires_exact_running_status in receiver_incarnation::only_the_exact_owned_runtime_can_supply_a_receiver
}

pub fn receiver_requires_positive_generation_when_present() {
    let first = receiver_positive_generation(Some(1));
    let max = receiver_positive_generation(Some(u64::MAX));
    let zero = receiver_positive_generation(Some(0));
    let invalid = receiver_positive_generation(None);
    assert(first == Some(1) && max == Some(u64::MAX) && zero.is_none() && invalid.is_none()); // checks receiver_positive_generation_rule with receiver_incarnation::receiver_requires_positive_generation_when_present in receiver_incarnation::retained_startup_policy_checks_generation_and_image
}

pub fn receiver_requires_retained_generation_before_image() {
    let exact = receiver_generation_matches(Some(3), 3);
    let older = receiver_generation_matches(Some(2), 3);
    let newer = receiver_generation_matches(Some(4), 3);
    let missing = receiver_generation_matches(None, 3);
    assert(exact && !older && !newer && !missing); // checks receiver_generation_matches_rule with receiver_incarnation::receiver_requires_retained_generation_before_image in receiver_incarnation::retained_startup_policy_checks_generation_and_image
}

}
