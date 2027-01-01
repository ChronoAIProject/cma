//! Inclusive scalar bounds of the stored capacity recovery carrier.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("carrier_scalars_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures recovery_carrier_text_rule(length, min, max, allowed)))]
pub fn recovery_carrier_text_fits(length: usize, min: usize, max: usize) -> bool {
    min <= length && length <= max
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures recovery_carrier_long_rule(value, min, max, allowed)))]
pub fn recovery_carrier_long_fits(value: Option<i64>, min: i64, max: i64) -> bool {
    matches!(value, Some(number) if min <= number && number <= max)
}
