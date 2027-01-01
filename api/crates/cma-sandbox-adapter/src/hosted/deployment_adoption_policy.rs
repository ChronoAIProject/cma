//! The persisted image remains authoritative over the rendered request.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("deployment_adoption_policy_spec.rs");

// Rule — An expected image must match the rendered URI exactly; an absent expectation permits either image.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adopted_image_matches_rule(expected, rendered, result)))]
pub fn adopted_image_matches(expected: Option<&str>, rendered: &str) -> bool {
    match expected {
        Some(uri) => uri == rendered,
        None => true,
    }
}
