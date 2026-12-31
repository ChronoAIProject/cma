//! Target and peer identity for a received reconciliation hint.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("poke_inbound_policy_spec.rs");

// Rule — A received hint uses the exact expected path and query string.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures poke_target_rule(expected, target, allowed)))]
pub fn poke_target(expected: &str, target: Option<&str>) -> bool {
    match target {
        Some(actual) => actual == expected,
        None => false,
    }
}

// Rule — Only a different sender may address a hint to this exact member.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures poke_peer_rule(local, sender, receiver, allowed)))]
pub fn poke_peer(local: &str, sender: &str, receiver: &str) -> bool {
    sender != local && receiver == local
}

// Rule — The shard must be below the configured bucket count.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures poke_bucket_rule(bucket, count, valid)))]
pub fn poke_bucket(bucket: u16, count: u16) -> bool {
    bucket < count
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefreshRefusal {
    Unavailable,
    Unconfirmed,
}

// Rule — Readiness wins. Otherwise keep the exact refreshed view or distinguish an absent view from an unconfirmed sender.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures poke_refresh_rule(ready, &refreshed, current, &outcome)))]
pub fn poke_refresh<T>(ready: bool, refreshed: Option<T>, current: bool) -> Result<T, RefreshRefusal> {
    if !ready {
        return Err(RefreshRefusal::Unavailable);
    }
    match refreshed {
        Some(view) => Ok(view),
        None if current => Err(RefreshRefusal::Unconfirmed),
        None => Err(RefreshRefusal::Unavailable),
    }
}
