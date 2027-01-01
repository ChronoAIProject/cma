//! Queue and cooldown for the dedicated Sandbox reconciliation wake.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use tokio::time::Instant;

use crate::{
    reconcile_wake_policy::{
        reconcile_admission, reconcile_peer_full, relay_pending_peer_count, ReconcileAdmission,
    },
    scheduler_pickup::queue_backoff_pending,
};

/// Pending requests and tracked cooldowns use the exact peer and bucket.
pub type ReconcileKey = (String, u16);

/// Limits supplied by the relay's shared queue configuration.
pub struct ReconcileLimits {
    pub pending: usize,
    pub tracked: usize,
    pub per_peer: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueResult {
    Queued,
    Coalesced,
    RateLimited,
    Full,
}

/// Enqueue under the original relay queue guard.
// formal: core — Drop expired keys, coalesce exact matches before capacity, then check the selected peer's quota. | reconcile_wake_policy::reconcile_admission
pub fn enqueue(
    pending: &mut BTreeSet<ReconcileKey>,
    recent: &mut BTreeMap<ReconcileKey, Instant>,
    key: &ReconcileKey,
    now: Instant,
    limits: ReconcileLimits,
) -> QueueResult {
    recent.retain(|_, until| {
        queue_backoff_pending(
            until
                .checked_duration_since(now)
                .map(|time| time.as_nanos()),
        )
    });
    let pending_key = pending.contains(key);
    let recent_key = !pending_key && recent.contains_key(key);
    match reconcile_admission(
        pending_key,
        recent_key,
        pending.len(),
        recent.len(),
        limits.pending,
        limits.tracked,
    ) {
        ReconcileAdmission::Coalesced => return QueueResult::Coalesced,
        ReconcileAdmission::RateLimited => return QueueResult::RateLimited,
        ReconcileAdmission::Full => return QueueResult::Full,
        ReconcileAdmission::CheckPeer => {}
    }
    let peers: Vec<&str> = pending.iter().map(|(peer, _)| peer.as_str()).collect();
    if reconcile_peer_full(relay_pending_peer_count(&peers, &key.0), limits.per_peer) {
        return QueueResult::Full;
    }
    pending.insert(key.clone());
    QueueResult::Queued
}

/// Release the exact pending key and keep a cooldown only after transport was attempted.
// formal: core — An attempted send retains the key until the checked strict deadline. | scheduler_pickup::queue_backoff_pending
pub fn complete<K: Clone + Ord>(
    pending: &mut BTreeSet<K>,
    recent: &mut BTreeMap<K, Instant>,
    key: &K,
    attempted: bool,
    repeat_interval: Duration,
) {
    pending.remove(key);
    if attempted {
        recent.insert(key.clone(), Instant::now() + repeat_interval);
    }
}
