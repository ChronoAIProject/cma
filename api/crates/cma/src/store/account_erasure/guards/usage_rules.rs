//! Delivery decisions made before deleting retained usage events.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("usage_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum UsageDeletePolicy {
    Delivered,
    DeliveredOrUnclaimed,
}

/// A delivered event goes, and so does one that billing neither claimed nor can claim any more.
/// `delivered` is nothing without the field, and holds nothing when the field is no boolean.
#[cfg_attr(verus_keep_ghost, verus_spec(hold =>
    ensures erasure_usage_hold_rule(delivered, billing_enabled, has_claim, unsettled, damaged, hold),
))]
pub fn usage_hold<B>(
    delivered: Option<Option<bool>>,
    billing_enabled: bool,
    has_claim: bool,
    unsettled: B,
    damaged: B,
) -> Option<B> {
    match delivered {
        Some(Some(true)) => None,
        _ if !billing_enabled && !has_claim => None,
        Some(None) => Some(damaged),
        _ => Some(unsettled),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(policy =>
    ensures erasure_usage_delete_policy_rule(billing_enabled, policy),
))]
pub fn usage_delete_policy(billing_enabled: bool) -> UsageDeletePolicy {
    if billing_enabled {
        UsageDeletePolicy::Delivered
    } else {
        UsageDeletePolicy::DeliveredOrUnclaimed
    }
}
