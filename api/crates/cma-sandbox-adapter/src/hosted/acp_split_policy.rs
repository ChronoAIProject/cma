//! Preserve the actual admitted socket split allocation route.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_split_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(required => ensures split_storage_rule(admitted, required)))]
pub fn split_storage_required(admitted: bool) -> bool {
    admitted
}
