//! Replica counts admitted by the native pool controller.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("management_status_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_pool_target_rule(value, result)))]
pub fn native_pool_target_value(value: Option<u64>) -> Option<u32> {
    match value {
        Some(value) if value <= 1_000 => Some(value as u32),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_pool_ready_rule(generation, observed_generation, value, result)))]
pub fn native_pool_ready_value(
    generation: Option<i64>,
    observed_generation: Option<i64>,
    value: Option<Option<u64>>,
) -> (bool, Option<u32>) {
    let observed = matches!(
        (generation, observed_generation),
        (Some(generation), Some(observed)) if generation > 0 && generation == observed
    );
    let ready = if observed {
        match value {
            None => Some(0),
            Some(Some(count)) if count <= 10_000 => Some(count as u32),
            _ => None,
        }
    } else {
        Some(0)
    };
    (observed, ready)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_pool_canary_target_rule(cold_canary, replicas, result)))]
pub fn native_pool_canary_target_allowed(cold_canary: bool, replicas: u32) -> bool {
    !cold_canary || replicas == 0
}
