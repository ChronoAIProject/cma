//! Wire hint and queue admission for the shared poke.

use std::collections::{BTreeMap, BTreeSet};
use tokio::time::Instant;

use crate::{
    poke_outbound_policy::poke_recent_wake,
    prepared_wake_policy::WakeRoute,
    reconcile_wake::ReconcileLimits,
    reconcile_wake_policy::{
        reconcile_admission, reconcile_peer_full, relay_pending_peer_count, ReconcileAdmission,
    },
    scheduler_pickup::queue_backoff_pending,
};

/// The existing wire form of an ordinary poke.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hint {
    pub shard_id: u16,
}

/// An ordinary poke tracks both its destination and the originating work kind.
pub type PokeKey<K> = (String, u16, K);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueResult {
    Queued { delay_until: Option<Instant> },
    Coalesced,
    RateLimited,
    Full,
}

/// Admit an ordinary poke under the caller's original queue lock.
// formal: core — Honor the exact pending key, recent deadline and checked queue limits before inserting. | poke_outbound_policy::poke_recent_wake
pub fn enqueue<K: Clone + Ord>(
    pending: &mut BTreeSet<PokeKey<K>>,
    recent: &mut BTreeMap<PokeKey<K>, Instant>,
    key: &PokeKey<K>,
    now: Instant,
    limits: ReconcileLimits,
    is_warm_pool: impl FnOnce(&K) -> bool,
) -> QueueResult {
    recent.retain(|_, until| {
        queue_backoff_pending(
            until
                .checked_duration_since(now)
                .map(|time| time.as_nanos()),
        )
    });
    if pending.contains(key) {
        return QueueResult::Coalesced;
    }
    let Ok(delay_until) = poke_recent_wake(is_warm_pool(&key.2), recent.get(key).copied()) else {
        return QueueResult::RateLimited;
    };
    let capacity = reconcile_admission(
        false,
        false,
        pending.len(),
        recent.len(),
        limits.pending,
        limits.tracked,
    );
    if capacity == ReconcileAdmission::Full {
        return QueueResult::Full;
    }
    let peers: Vec<&str> = pending.iter().map(|(peer, _, _)| peer.as_str()).collect();
    if reconcile_peer_full(relay_pending_peer_count(&peers, &key.0), limits.per_peer) {
        return QueueResult::Full;
    }
    pending.insert(key.clone());
    QueueResult::Queued { delay_until }
}

impl<P> WakeRoute<P> {
    /// The original relay label for this route.
    // formal: no decision — Return the fixed telemetry label for this route.
    pub fn label(&self) -> &'static str {
        match self {
            Self::NoCurrentView => "no_current_view",
            Self::NoOwner => "no_owner",
            Self::Local => "local",
            Self::Peer(_) => "peer",
            Self::Unrouted => "unrouted",
        }
    }
}

impl WakeRoute<&str> {
    /// Preserve the route while owning the peer name for the outbound task.
    // formal: core — Keep the exact owner selected for this wake when copying its peer name. | poke_outbound_policy::poke_route
    pub fn into_owned(self) -> WakeRoute<String> {
        match self {
            Self::NoCurrentView => WakeRoute::NoCurrentView,
            Self::NoOwner => WakeRoute::NoOwner,
            Self::Local => WakeRoute::Local,
            Self::Peer(peer) => WakeRoute::Peer(peer.to_owned()),
            Self::Unrouted => WakeRoute::Unrouted,
        }
    }
}
