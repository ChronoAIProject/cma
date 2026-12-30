#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("order_spec.rs");

/// Rule — Keep the first value exactly when its sampled remaining delay is at least the second.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures retains_first(first_ns, second_ns, selected)))]
pub fn keep_first(first_ns: u128, second_ns: u128) -> bool {
    first_ns >= second_ns
}
