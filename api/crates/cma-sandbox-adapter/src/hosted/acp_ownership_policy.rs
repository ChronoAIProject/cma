#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_ownership_spec.rs");

// Rule — Only an observed expired owner refuses writing.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures captured_acp_owner_rule(current, allowed)))]
pub fn captured_acp_owner_allows_write(current: Option<bool>) -> bool {
    current != Some(false)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CapturedRevocation<F> {
    Legacy,
    Captured(F),
}

// Rule — Use the exact revocation observation captured for this bridge.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures captured_revocation_plan_rule(revoked, plan)))]
pub fn captured_revocation_plan<F>(revoked: Option<F>) -> CapturedRevocation<F> {
    match revoked {
        None => CapturedRevocation::Legacy,
        Some(original) => CapturedRevocation::Captured(original),
    }
}
