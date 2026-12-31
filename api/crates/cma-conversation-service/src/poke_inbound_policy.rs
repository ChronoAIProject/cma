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
