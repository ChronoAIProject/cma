#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pool_limits_spec.rs");

// Rule — Keep explicit URI limits and cap a default minimum at the selected maximum.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures application_pool_limits_rule(maximum, minimum, default_maximum, target_minimum, result),
))]
pub fn application_pool_limits(
    maximum: Option<u32>,
    minimum: Option<u32>,
    default_maximum: u32,
    target_minimum: u32,
) -> (u32, u32) {
    let maximum = maximum.unwrap_or(default_maximum);
    let minimum = minimum.unwrap_or(maximum.min(target_minimum));
    (maximum, minimum)
}
