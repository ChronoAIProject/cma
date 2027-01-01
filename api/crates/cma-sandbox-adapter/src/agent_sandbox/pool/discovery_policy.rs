//! Intake rules for a persisted native warm-pool definition.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("discovery_policy_spec.rs");

/// A parse or verification failure omits only the pool that produced it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures discovery_inventory_optional_rule(observed, result)))]
pub fn discovery_inventory_optional<T, E>(observed: Result<T, E>) -> Option<T> {
    match observed {
        Ok(value) => Some(value),
        Err(_) => None,
    }
}
