//! Plain field choices for warm pool operator receipts.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("admin_receipt_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ADMIN_OUTCOME_RETENTION_MS: i64 = 86_400_000;

/// Rule — A settled pool operator receipt expires one day after settlement, capped at Int64 maximum.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pool_admin_receipt_expiry_rule(now_ms, result),
))]
pub fn pool_admin_receipt_expires_at(now_ms: i64) -> i64 {
    match now_ms.checked_add(ADMIN_OUTCOME_RETENTION_MS) {
        Some(expires_at) => expires_at,
        None => i64::MAX,
    }
}

/// Rule — A disabled predecessor is kept only as part of an actual new selection receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pool_admin_receipt_selection_rule(selected, disabled, result),
))]
pub fn pool_admin_receipt_selection<T, U>(
    selected: Option<T>,
    disabled: Option<U>,
) -> Option<(T, Option<U>)> {
    match selected {
        Some(target) => Some((target, disabled)),
        None => None,
    }
}
