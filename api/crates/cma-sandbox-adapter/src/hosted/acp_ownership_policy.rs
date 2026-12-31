#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_ownership_spec.rs");

// Rule — Only an observed expired owner refuses writing.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures captured_acp_owner_rule(current, allowed)))]
pub fn captured_acp_owner_allows_write(current: Option<bool>) -> bool {
    current != Some(false)
}
