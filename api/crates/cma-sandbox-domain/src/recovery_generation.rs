//! Priority of independently observed and retained recovery generations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("recovery_generation_spec.rs");

/// An observed allocation takes precedence over a reserved allocation or the source runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_generation_rule(observed, reserved, current, result)))]
pub fn provider_source_generation(
    observed: Option<u64>,
    reserved: Option<u64>,
    current: u64,
) -> u64 {
    match (observed, reserved) {
        (Some(generation), _) => generation,
        (None, Some(generation)) => generation,
        (None, None) => current,
    }
}
