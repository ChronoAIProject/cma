//! Order provider assignment under the exact qualified native runtime evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("native_assignment_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_assignment_fresh_proof_rule(pool_image, result)))]
pub fn native_assignment_fresh_proof(pool_image: bool) -> bool {
    !pool_image
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_assignment_precedence_rule(policy, before, result)))]
pub fn native_assignment_precedence<P, E>(policy: Option<(P, bool)>, before: E) -> Result<P, E> {
    match policy {
        Some((error, false)) => Ok(error),
        _ => Err(before),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_assignment_post_observation_rule(same_pod, same_annotations, same_spec, result)))]
pub fn native_assignment_post_observation(
    same_pod: bool,
    same_annotations: bool,
    same_spec: bool,
) -> bool {
    same_pod && same_annotations && same_spec
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_assignment_can_deliver_rule(observed_match, result)))]
pub fn native_assignment_can_deliver(observed_match: Option<bool>) -> bool {
    !matches!(observed_match, Some(false))
}
