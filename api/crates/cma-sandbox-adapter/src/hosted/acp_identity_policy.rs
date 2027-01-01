//! Preserve exact original pending registration and correlation allocation arithmetic.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_identity_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures pending_registration_rule(admitted, entries, duplicate, allowed)))]
pub fn pending_registration_allowed(admitted: bool, entries: usize, duplicate: Option<bool>) -> bool {
    !admitted || (entries != 128 && matches!(duplicate, Some(false)))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures descriptor_layout_expansion_rule(bytes, result)))]
pub fn descriptor_layout_expansion(bytes: usize) -> Option<usize> {
    bytes.checked_mul(4)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures handshake_descriptor_add_rule(total, bytes, result)))]
pub fn handshake_descriptor_add(total: usize, bytes: usize) -> Option<usize> {
    total.checked_add(bytes)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rpc_correlation_bytes_rule(namespace, result)))]
pub fn rpc_correlation_bytes(namespace: usize) -> Option<usize> {
    let candidate = namespace.checked_add(32)?;
    Some(if candidate < 77 { 77 } else { candidate })
}
