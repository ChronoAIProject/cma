//! Initialization order for the full and focused OpenAPI documents.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("openapi_cache_rules_spec.rs");

/// Return the original slots in the order startup warms them.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures openapi_warm_slots_rule(full, focused, result)))]
pub fn openapi_warm_slots<'a, T>(full: &'a T, focused: &'a T) -> (&'a T, &'a T) {
    let first = full;
    let second = focused;
    (first, second)
}
