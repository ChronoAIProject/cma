//! Convert whole seconds and the presence of a fractional second to a retry hint.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rounding_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_delay_seconds(seconds, fractional, result)))]
pub fn rounded_seconds(seconds: u64, fractional: bool) -> u64 {
    if seconds == 0 {
        1
    } else if fractional {
        seconds.saturating_add(1)
    } else {
        seconds
    }
}
