//! Receiver selection for a queued Sandbox reconciliation wake.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reconcile_wake_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReconcileOwner {
    Local,
    QueuedPeer,
    Changed,
}

// Rule — The local owner takes precedence. Otherwise send only to the exact queued peer.
#[cfg_attr(verus_keep_ghost, verus_spec(destination => ensures reconcile_wake_owner_rule(current, local, queued, destination)))]
pub fn reconcile_wake_owner(current: &str, local: &str, queued: &str) -> ReconcileOwner {
    if current == local {
        ReconcileOwner::Local
    } else if current == queued {
        ReconcileOwner::QueuedPeer
    } else {
        ReconcileOwner::Changed
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReconcileAdmission {
    Coalesced,
    RateLimited,
    Full,
    CheckPeer,
}

// Rule — A pending key coalesces before recent rate limiting. Capacity checks run only for a new key.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures reconcile_admission_rule(pending_key, recent_key, pending, recent, pending_limit, tracked_limit, next)))]
pub fn reconcile_admission(
    pending_key: bool,
    recent_key: bool,
    pending: usize,
    recent: usize,
    pending_limit: usize,
    tracked_limit: usize,
) -> ReconcileAdmission {
    if pending_key {
        ReconcileAdmission::Coalesced
    } else if recent_key {
        ReconcileAdmission::RateLimited
    } else if pending == pending_limit
        || pending >= tracked_limit
        || recent >= tracked_limit - pending
    {
        ReconcileAdmission::Full
    } else {
        ReconcileAdmission::CheckPeer
    }
}

// Rule — The per-peer queue refuses exactly at the configured pending count.
#[cfg_attr(verus_keep_ghost, verus_spec(full => ensures reconcile_peer_full_rule(pending, limit, full)))]
pub fn reconcile_peer_full(pending: usize, limit: usize) -> bool {
    pending == limit
}

// Rule — Count each pending key whose original peer exactly matches the selected peer.
#[cfg_attr(verus_keep_ghost, verus_spec(count => ensures relay_pending_peer_count_rule(pending@, peer, count)))]
pub fn relay_pending_peer_count(pending: &[&str], peer: &str) -> usize {
    let mut index = 0;
    let mut count = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            count <= index <= pending.len(),
            count as nat == pending_peer_matches(pending@.take(index as int), peer),
        decreases pending.len() - index,
    ))]
    while index < pending.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = pending@.take(index as int + 1);
            assert(prefix.drop_last() =~= pending@.take(index as int));
            assert(prefix.last() == pending@[index as int]);
            reveal_with_fuel(pending_peer_matches, 2);
        }
        if pending[index] == peer {
            count += 1;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(pending@.take(index as int) =~= pending@);
    }
    count
}
