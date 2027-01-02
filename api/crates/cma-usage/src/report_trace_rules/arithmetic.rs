#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("arithmetic_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recorded_micros_rule(measured, result)))]
pub fn recorded_micros(measured: u128) -> u64 {
    (measured % (u64::MAX as u128 + 1)) as u64
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checked_sample_rule(before, increment, result)))]
pub fn sample_total(before: u64, increment: u64) -> Option<u64> {
    before.checked_add(increment)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures elapsed_fields_rule(total, stage_total, result)))]
pub fn elapsed_fields_for_log(total: u64, stage_total: u64) -> (u64, u64) {
    (total / 1000, total.saturating_sub(stage_total))
}
