#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("cold_allocation_clock_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures logged_micros_rule(micros, result)))]
pub fn logged_micros(micros: u128) -> u64 {
    (micros % 18_446_744_073_709_551_616_u128) as u64
}
