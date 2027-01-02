//! Route creation publication while preserving the captured lifecycle fence.

use crate::stored_value::rules::StoredValue;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SettlementRoute<'a> {
    Claimed(&'a str),
    Refuse,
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

/// Rule — Route a readable token to its writer and refuse a malformed token before reading a predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures lifecycle_settlement_route_rule(token, route)))]
pub fn lifecycle_settlement_route(token: StoredValue<&str>) -> SettlementRoute<'_> {
    match token {
        StoredValue::Present(token) => SettlementRoute::Claimed(token),
        StoredValue::Absent => SettlementRoute::ReadPredecessor([
            "status",
            "op_lease",
            "lease_token",
            "lease_expires_at",
        ]),
        StoredValue::Malformed => SettlementRoute::Refuse,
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
