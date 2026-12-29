#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("status_bound_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_RUNTIME_STARTUP_POLICY_STATUS_BYTES: usize = 32_768;

// Rule — The final admitted response length is 32 KiB.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == runtime_startup_status_size_rule(bytes)))]
pub fn runtime_startup_status_size_valid(bytes: usize) -> bool {
    bytes <= MAX_RUNTIME_STARTUP_POLICY_STATUS_BYTES
}
