#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("direct_open_rules_spec.rs");

use crate::rules::byte_prefix;

// Rule — Only an unavailable result with the exact cache-miss prefix can
// request hydration. All other faults retain their original result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_open_hydration_rule(unavailable_message, result)))]
pub fn direct_open_hydration(unavailable_message: Option<&[u8]>) -> bool {
    match unavailable_message {
        Some(message) => byte_prefix(message, b"unknown runtime "),
        None => false,
    }
}
