//! Preserve read-view time and pagination inputs for Sandbox usage routes.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_usage_rules_spec.rs");

/// Usage totals cannot precede the Sandbox's latest observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_usage_observation_rule(requested, observed, result)))]
pub fn sandbox_usage_observation_time(requested: u64, observed: u64) -> u64 {
    if requested < observed {
        observed
    } else {
        requested
    }
}

/// Forward the exact continuation and use the usage default only for an omitted limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_usage_page_rule(limit, cursor, result)))]
pub fn sandbox_usage_page<T>(limit: Option<u16>, cursor: &Option<T>) -> (u16, &Option<T>) {
    (crate::page_limit(limit, 50), cursor)
}
