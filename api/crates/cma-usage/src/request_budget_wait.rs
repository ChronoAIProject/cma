//! Convert the authoritative MongoDB wait to the public retry interval.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("request_budget_wait_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_budget_wait_rule(wait_ms, result)))]
pub fn request_budget_wait(wait_ms: i64) -> Option<u64> {
    if wait_ms <= 0 {
        None
    } else {
        Some(1 + (wait_ms as u64 - 1) / 1000)
    }
}
