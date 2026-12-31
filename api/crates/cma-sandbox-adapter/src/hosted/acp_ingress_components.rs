#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_ingress_components_spec.rs");

/// The resident pools cover raw input, JSON tree and scratch, permission,
/// sign-in and observations. Each contributes the same platform layout size.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures conversation_pool_storage_rule(pool_bytes, result)))]
pub fn conversation_pool_storage_bytes(pool_bytes: usize) -> Option<usize> {
    if pool_bytes <= u32::MAX as usize / 6 {
        Some(pool_bytes * 6)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures conversation_pool_allowance_rule(available, required, result)))]
pub fn covers_conversation_pool_storage(available: usize, required: usize) -> bool {
    available >= required
}
