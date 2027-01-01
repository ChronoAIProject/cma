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

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures subscription_deferred_login_rule(pinned, legacy, allowed)))]
pub fn subscription_deferred_login(pinned: bool, legacy: bool) -> bool {
    pinned && legacy
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures subscription_login_credential_allowed_rule(value, allowed)))]
pub fn subscription_login_credential_allowed(value: Option<(usize, usize)>) -> bool {
    matches!(value, Some((token, account)) if token != 0 && account != 0)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures subscription_login_reply_allowed_rule(error, object, allowed)))]
pub fn subscription_login_reply_allowed(error: bool, object: Option<bool>) -> bool {
    !error && matches!(object, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures subscription_binding_owned_rule(binding, source, allowed)))]
pub fn subscription_binding_owned(binding: bool, source: Option<bool>) -> bool {
    binding && matches!(source, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures subscription_request_allowed_rule(object, call, allowed)))]
pub fn subscription_request_allowed(object: bool, call: Option<bool>) -> bool {
    object && matches!(call, Some(true))
}
