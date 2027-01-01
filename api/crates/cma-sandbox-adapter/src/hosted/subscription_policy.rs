//! Preserve account and warm-mode boundaries before and after the original credential request.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("subscription_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures subscription_account_rule(previous, allowed)))]
pub fn subscription_account_allowed(previous: Option<usize>) -> bool {
    match previous {
        Some(bytes) => 1 <= bytes && bytes <= 256,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures subscription_warm_rule(refresh, previous, allowed)))]
pub fn subscription_warm_allowed(refresh: bool, previous: bool) -> bool {
    !refresh && !previous
}
