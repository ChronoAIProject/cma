#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Preserve the legacy signed BSON representation of all epoch bits.
#[cfg_attr(verus_keep_ghost, verus_spec(stored => ensures exclusive_epoch_bson_rule(epoch, stored)))]
pub fn exclusive_epoch_bson(epoch: u64) -> i64 {
    if epoch <= i64::MAX as u64 {
        epoch as i64
    } else {
        i64::MIN + (epoch - (i64::MAX as u64 + 1)) as i64
    }
}

/// Keep the existing epoch floor before formatting the lease clock.
#[cfg_attr(verus_keep_ghost, verus_spec(clamped => ensures exclusive_stamp_millis_rule(millis, clamped)))]
pub fn exclusive_stamp_millis(millis: i64) -> u64 {
    if millis <= 0 {
        0
    } else {
        millis as u64
    }
}
