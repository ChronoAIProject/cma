//! Rules for retained pool model identity and encoding.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("model_records_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_generation_zero_rule(generation, result)))]
pub fn pool_generation_is_zero(generation: &u64) -> bool {
    *generation == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_logical_shape_rule(original, observed, image_matches, home_matches, result)))]
pub fn pool_logical_shape_matches(
    original: (bool, u32, u32),
    observed: (bool, u32, u32),
    image_matches: bool,
    home_matches: bool,
) -> bool {
    original.0 == observed.0
        && original.1 == observed.1
        && original.2 == observed.2
        && image_matches
        && home_matches
}
