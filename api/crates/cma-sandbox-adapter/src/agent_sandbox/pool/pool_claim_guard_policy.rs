//! Decide whether the observed native pool claim needs readiness qualification.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pool_claim_guard_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_claim_guard_enabled_rule(enabled, native_vct, result)))]
pub fn pool_claim_guard_enabled(enabled: bool, native_vct: bool) -> bool {
    enabled && native_vct
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_claim_guard_owned_pod_rule(owned, observed, result)))]
pub fn pool_claim_guard_owned_pod<T>(owned: bool, observed: T) -> Option<T> {
    if owned {
        Some(observed)
    } else {
        None
    }
}
