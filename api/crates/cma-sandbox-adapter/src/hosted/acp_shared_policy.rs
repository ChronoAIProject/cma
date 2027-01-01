//! Select the original admitted or legacy owner and preserve pointer custody.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_shared_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(owned => ensures shared_owner_belongs_rule(admitted, observed, owned)))]
pub fn shared_owner_belongs(admitted: bool, observed: Option<bool>) -> bool {
    admitted && observed == Some(true)
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures shared_owner_identity_rule(left_admitted, right_admitted, pointer, same)))]
pub fn shared_owner_same(left_admitted: bool, right_admitted: bool, pointer: Option<bool>) -> bool {
    left_admitted == right_admitted && pointer == Some(true)
}

#[cfg_attr(verus_keep_ghost, verus_spec(bytes => ensures shared_owner_bytes_rule(admitted, requested, bytes)))]
pub fn shared_owner_bytes(admitted: bool, requested: usize) -> usize {
    if admitted { requested } else { 0 }
}
