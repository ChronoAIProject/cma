use cma_sandbox_adapter::native_assignment_policy::*;
use vstd::prelude::*;

verus! {

pub fn native_assignment_proves_only_the_non_pool_image_route() {
    let pool = native_assignment_fresh_proof(true);
    let other = native_assignment_fresh_proof(false);
    assert(!pool && other); // checks native_assignment_fresh_proof_rule with native_assignment::native_assignment_proves_only_the_non_pool_image_route in native_assignment::native_assignment_preserves_the_preflight_and_post_delivery_evidence
}

pub fn native_assignment_keeps_the_prioritized_refusal() {
    let policy = native_assignment_precedence(Some((1u8, false)), 2u8);
    let validation = native_assignment_precedence::<u8, u8>(None, 2u8);
    let hold = native_assignment_precedence(Some((1u8, true)), 2u8);
    assert(policy == Ok(1u8) && validation == Err(2u8) && hold == Err(2u8)); // checks native_assignment_precedence_rule with native_assignment::native_assignment_keeps_the_prioritized_refusal in native_assignment::native_assignment_refusal_precedes_delivery
}

pub fn native_assignment_requires_every_post_delivery_observation() {
    let same = native_assignment_post_observation(true, true, true);
    let pod = native_assignment_post_observation(false, true, true);
    let annotations = native_assignment_post_observation(true, false, true);
    let spec = native_assignment_post_observation(true, true, false);
    assert(same && !pod && !annotations && !spec); // checks native_assignment_post_observation_rule with native_assignment::native_assignment_requires_every_post_delivery_observation in native_assignment::native_assignment_preserves_the_preflight_and_post_delivery_evidence
}

pub fn native_assignment_rejects_only_the_observed_changed_pod() {
    let fresh = native_assignment_can_deliver(Some(true));
    let changed = native_assignment_can_deliver(Some(false));
    let pool_image = native_assignment_can_deliver(None);
    assert(fresh && !changed && pool_image); // checks native_assignment_can_deliver_rule with native_assignment::native_assignment_rejects_only_the_observed_changed_pod in native_assignment::native_assignment_preserves_the_preflight_and_post_delivery_evidence
}

}
