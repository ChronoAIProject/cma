#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("integer_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures signed_fits(value, result)))]
pub fn signed_value(value: u64) -> Option<i64> {
    if value <= i64::MAX as u64 {
        Some(value as i64)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unsigned_fits(value, result)))]
pub fn unsigned_value(value: i64) -> Option<u64> {
    if value >= 0 {
        Some(value as u64)
    } else {
        None
    }
}
