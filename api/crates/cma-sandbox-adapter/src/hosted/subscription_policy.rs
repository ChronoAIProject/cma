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

/// Rule — Send the original admitted reply, or the fixed credential refusal if no reply is available.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subscription_delivery_rule(reply, result)))]
pub fn subscription_delivery<T>(reply: Option<T>) -> Result<T, (i32, &'static str)> {
    match reply {
        Some(reply) => Ok(reply),
        None => Err((-32001, "Re-login with Codex subscription to continue")),
    }
}

/// Rule — Legacy credential requests can use only their original legacy source.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subscription_legacy_lane_rule(source, result)))]
pub fn subscription_legacy_lane<L, A>(source: Result<L, A>) -> Result<L, &'static str> {
    match source {
        Ok(legacy) => Ok(legacy),
        Err(_) => Err("admitted subscription binding requires an ownership policy"),
    }
}

/// Rule — Admitted credential requests can use only their original admitted source.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subscription_admitted_lane_rule(source, result)))]
pub fn subscription_admitted_lane<L, A>(source: Result<L, A>) -> Result<A, &'static str> {
    match source {
        Err(admitted) => Ok(admitted),
        Ok(_) => Err("subscription binding ownership"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SubscriptionCustody {
    Source,
    Credential,
}

/// Rule — Preserve the phase-specific refusal when the original owner does not hold.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subscription_custody_rule(stage, owned, result)))]
pub fn subscription_custody_refusal(stage: SubscriptionCustody, owned: bool) -> Option<&'static str> {
    if owned {
        return None;
    }
    match stage {
        SubscriptionCustody::Source => Some("subscription source ownership"),
        SubscriptionCustody::Credential => Some("subscription result ownership"),
    }
}

/// Rule — A credential exchange is requested only with both the existing binding and parameters.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subscription_inputs_rule(binding, params, result)))]
pub fn subscription_inputs<B, P>(binding: Option<B>, params: Option<P>) -> Option<(B, P)> {
    match (binding, params) {
        (Some(binding), Some(params)) => Some((binding, params)),
        _ => None,
    }
}

/// Rule — Refresh is requested only by an actual Boolean true.
#[cfg_attr(verus_keep_ghost, verus_spec(refresh => ensures subscription_refresh_rule(flag, refresh)))]
pub fn subscription_refresh(flag: Option<bool>) -> bool {
    flag == Some(true)
}
