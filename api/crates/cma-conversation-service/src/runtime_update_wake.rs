//! Local runtime update notifications and scoped outbound reservations.

use std::{
    collections::{BTreeSet, VecDeque},
    sync::{Arc, Mutex, PoisonError},
};

use layer2_core::SandboxId;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use crate::{
    reconcile_wake_policy::relay_pending_peer_count,
    runtime_update_wake_policy::{
        local_runtime_wake, outbound_runtime_wake, runtime_wake_hint_valid, LocalWake,
    },
};

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct RuntimeUpdateAdmissionHint {
    pub sandbox_id: SandboxId,
    pub request_id: String,
}

#[derive(Default)]
struct HeldUpdates {
    queue: VecDeque<RuntimeUpdateAdmissionHint>,
    seen: BTreeSet<(SandboxId, String)>,
}

type OutboundKey = (String, SandboxId, String);

#[derive(Default)]
pub struct RuntimeUpdateHandoff {
    held: Mutex<HeldUpdates>,
    wake: Arc<Notify>,
    outbound: Mutex<BTreeSet<OutboundKey>>,
}

impl RuntimeUpdateHandoff {
    // formal: no decision — Clone the worker notifier retained by the handoff.
    pub fn wake(&self) -> Arc<Notify> {
        Arc::clone(&self.wake)
    }

    // formal: core — Validate the exact hint, check duplicate before capacity, and wake after releasing the queue lock. | runtime_update_wake_policy::local_runtime_wake
    pub fn enqueue_local(&self, hint: RuntimeUpdateAdmissionHint) -> bool {
        if !runtime_wake_hint_valid(hint.sandbox_id.as_str(), &hint.request_id) {
            return false;
        }
        let key = (hint.sandbox_id.clone(), hint.request_id.clone());
        {
            let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
            match local_runtime_wake(held.seen.contains(&key), held.queue.len()) {
                LocalWake::AlreadyQueued => {}
                LocalWake::Full => return false,
                LocalWake::Insert => {
                    held.seen.insert(key);
                    held.queue.push_back(hint);
                }
            }
        }
        self.wake.notify_one();
        true
    }

    // formal: no decision — Take the whole FIFO and clear its deduplication keys under the same lock.
    pub fn drain(&self) -> Vec<RuntimeUpdateAdmissionHint> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.seen.clear();
        held.queue.drain(..).collect()
    }
}

/// Why an outbound notification could not take a new slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutboundRefusal {
    Coalesced,
    Full,
}

/// Retains the exact peer and hint key until this outbound attempt ends.
pub struct OutboundReservation {
    handoff: Arc<RuntimeUpdateHandoff>,
    key: OutboundKey,
}

impl Drop for OutboundReservation {
    // formal: no decision — Remove the exact key held by this reservation.
    fn drop(&mut self) {
        self.handoff
            .outbound
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.key);
    }
}

impl RuntimeUpdateHandoff {
    /// Check the pending key and the total and per-peer limits while holding the outbound lock.
    // formal: core — Coalesce the exact key before capacity, count the peer only with total capacity, and release the guard before fallback. | runtime_update_wake_policy::outbound_runtime_wake
    pub fn reserve_outbound(
        self: &Arc<Self>,
        key: (String, SandboxId, String),
        total_limit: usize,
        peer_limit: usize,
        report: impl FnOnce(OutboundRefusal),
    ) -> Result<OutboundReservation, OutboundRefusal> {
        {
            let mut outbound = self.outbound.lock().unwrap_or_else(PoisonError::into_inner);
            let pending = outbound.contains(&key);
            let count = if pending { 0 } else { outbound.len() };
            let admission = outbound_runtime_wake(pending, count, total_limit);
            if admission == LocalWake::AlreadyQueued {
                report(OutboundRefusal::Coalesced);
                return Err(OutboundRefusal::Coalesced);
            }
            if admission == LocalWake::Full || {
                let peers: Vec<&str> = outbound.iter().map(|(peer, _, _)| peer.as_str()).collect();
                let count = relay_pending_peer_count(&peers, &key.0);
                outbound_runtime_wake(false, count, peer_limit) == LocalWake::Full
            } {
                report(OutboundRefusal::Full);
                return Err(OutboundRefusal::Full);
            }
            outbound.insert(key.clone());
        }
        Ok(OutboundReservation {
            handoff: self.clone(),
            key,
        })
    }
}
