//! Route creation publication while preserving the captured lifecycle fence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SettlementRoute<'a> {
    Claimed(&'a str),
    ReadPredecessor([&'static str; 4]),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum StoredLifecycleToken<'a> {
    Absent,
    Claim(Option<(&'a str, i64)>),
    WrongType,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum StoredLifecycleExpiry {
    Absent,
    Date,
    WrongType,
}

/// Rule — A supplied string claim goes through the existing guarded writer. Otherwise read the four predecessor fields.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures lifecycle_settlement_route_rule(token, route)))]
pub fn lifecycle_settlement_route(token: Option<&str>) -> SettlementRoute<'_> {
    match token {
        Some(token) => SettlementRoute::Claimed(token),
        None => SettlementRoute::ReadPredecessor([
            "status",
            "op_lease",
            "lease_token",
            "lease_expires_at",
        ]),
    }
}

/// Rule — Accept either a null token and null expiry or the exact holder and fence with a BSON date.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures lifecycle_predecessor_claim_rule(token, holder, fence, expiry, valid)))]
pub fn lifecycle_predecessor_claim(
    token: StoredLifecycleToken<'_>,
    holder: Option<&str>,
    fence: Option<i64>,
    expiry: StoredLifecycleExpiry,
) -> bool {
    match token {
        StoredLifecycleToken::Absent => matches!(expiry, StoredLifecycleExpiry::Absent),
        StoredLifecycleToken::Claim(Some((expected_holder, expected_fence))) => {
            matches!(holder, Some(actual) if actual == expected_holder)
                && fence == Some(expected_fence)
                && matches!(expiry, StoredLifecycleExpiry::Date)
        }
        _ => false,
    }
}
