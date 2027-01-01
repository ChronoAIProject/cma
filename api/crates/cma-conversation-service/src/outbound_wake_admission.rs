//! Join exact-key, total-queue and peer-queue admission for runtime wakes.

use crate::{
    reconcile_wake_policy::relay_pending_peer_count,
    runtime_update_wake_policy::{LocalWake, outbound_runtime_wake},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbound_wake_admission_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OutboundWakeAdmission {
    Coalesced,
    Full,
    ObservePeers,
    Insert,
}

// Rule — Coalesce first. Check total capacity before observing the exact peer count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outbound_peer_wake_rule(pending, count, total_limit, peers, peer, peer_limit, &result)))]
pub fn outbound_peer_wake(
    pending: bool,
    count: usize,
    total_limit: usize,
    peers: Option<&[&str]>,
    peer: &str,
    peer_limit: usize,
) -> OutboundWakeAdmission {
    match outbound_runtime_wake(pending, count, total_limit) {
        LocalWake::AlreadyQueued => OutboundWakeAdmission::Coalesced,
        LocalWake::Full => OutboundWakeAdmission::Full,
        LocalWake::Insert => match peers {
            None => OutboundWakeAdmission::ObservePeers,
            Some(peers) => {
                if relay_pending_peer_count(peers, peer) < peer_limit {
                    OutboundWakeAdmission::Insert
                } else {
                    OutboundWakeAdmission::Full
                }
            }
        },
    }
}
