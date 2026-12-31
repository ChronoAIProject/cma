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
