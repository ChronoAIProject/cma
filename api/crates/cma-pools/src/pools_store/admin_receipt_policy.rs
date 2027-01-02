//! Plain field choices for warm pool operator receipts.

use crate::warm_pool::WarmPoolLane;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("admin_receipt_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ADMIN_OUTCOME_RETENTION_MS: i64 = 86_400_000;

/// Admin write intent evaluated against the pool state and current selection.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdminPoolWriteKind {
    Create {
        image: String,
        lane: WarmPoolLane,
        target_replicas: u32,
        isolation_profile_sha256: String,
    },
    Resize {
        target_replicas: u32,
    },
    Reconcile,
}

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

/// Rule — Only a Create receipt stores its selected target and exact optional disabled predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pool_admin_receipt_selection_rule(kind, target, disabled, result),
))]
pub fn pool_admin_receipt_selection<T, U>(
    kind: &AdminPoolWriteKind,
    target: T,
    disabled: Option<U>,
) -> Option<(T, Option<U>)> {
    match kind {
        AdminPoolWriteKind::Create { .. } => Some((target, disabled)),
        AdminPoolWriteKind::Resize { .. } | AdminPoolWriteKind::Reconcile => None,
    }
}
