//! Committed prepared consumptions travel with their wake to the lane owner.
//!
//! The PreparedBuffer wake coalesces; the receipts it carries do not. A
//! receipt goes to the member that owns its lane's bucket: locally into this
//! handoff, or to a peer as the receipt itself. The worker credits a receipt
//! only for a lane its pass owns and routes any other receipt on, so a
//! receipt keeps its identity across coalescing and owner changes.
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex, PoisonError,
};

use cma_conversation_service::prepared_wake_policy::{
    prepared_bucket_owned, prepared_handoff_available,
};
#[cfg(test)]
use cma_conversation_service::prepared_wake_policy::MAX_HELD;
use layer2_core::warm_pool::WarmPoolLane;

use super::{record, Routed, WakeAfterCommit, WorkKind};
use crate::store::native_prepared::{PreparedConsumption, PreparedConsumptionSink, PreparedWake};

/// Consumptions and cutovers handed to this member's PreparedBuffer worker.
#[derive(Default)]
pub(crate) struct PreparedHandoff {
    consumptions: Mutex<Vec<PreparedWake>>,
    cutover: AtomicBool,
}

/// Everything handed over since the worker's previous pickup.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct PreparedPickup {
    /// Receipts for lanes the picking pass owns.
    pub consumptions: Vec<PreparedWake>,
    pub cutover: bool,
}

impl WakeAfterCommit {
    /// A lane release cutover drains and refills that lane's prepared slots.
    pub(crate) fn prepared_cutover(&self, lane: WarmPoolLane) {
        self.route(lane.shard_id(), WorkKind::PreparedBuffer, || {
            self.prepared.cutover.store(true, Ordering::Release);
        });
    }

    /// Take the receipts for the lanes whose buckets the caller's pass owns,
    /// and any cutover. A receipt for another lane is routed to its owner.
    pub(crate) fn prepared_pickup(&self, owned: &[u16]) -> PreparedPickup {
        let held = std::mem::take(
            &mut *self
                .prepared
                .consumptions
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        let (consumptions, elsewhere): (Vec<_>, Vec<_>) = held
            .into_iter()
            .partition(|wake| prepared_bucket_owned(owned, wake.consumption.lane.shard_id()));
        for wake in elsewhere {
            self.reroute_prepared(wake);
        }
        PreparedPickup {
            consumptions,
            cutover: self.prepared.cutover.swap(false, Ordering::AcqRel),
        }
    }

    /// Hold `wake` for this member's worker, waking the worker if asked. A
    /// full hand-off returns the receipt untouched to its caller.
    pub(super) fn hand_over(
        &self,
        wake: PreparedWake,
        notify: bool,
    ) -> Result<(), Box<PreparedWake>> {
        {
            let mut held = self
                .prepared
                .consumptions
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if !prepared_handoff_available(held.len()) {
                return Err(Box::new(wake));
            }
            held.push(wake);
        }
        if notify {
            self.lanes[WorkKind::PreparedBuffer as usize].notify_one();
        }
        Ok(())
    }

    /// Hold `wake` here. If the hand-off is full, the receipt is abandoned:
    /// its identity is logged with `reason` and it is counted as abandoned.
    pub(super) fn hold(&self, wake: PreparedWake, notify: bool, reason: &'static str) {
        if let Err(wake) = self.hand_over(wake, notify) {
            wake.log_dropped(reason);
            record_prepared("abandoned");
        }
    }

    /// Route a receipt this member's worker does not own to the current owner.
    fn reroute_prepared(&self, wake: PreparedWake) {
        match self.resolve(wake.consumption.lane.shard_id()) {
            Routed::Peer(target) => self.forward_prepared(target, wake, "owner_changed"),
            // Ownership is changing or unknown here; a later pass routes it.
            // No wake: a pass that does not own the lane must not spin on it.
            _ => self.hold(wake, false, "handoff_full"),
        }
    }
}

impl PreparedConsumptionSink for WakeAfterCommit {
    fn committed(&self, consumption: PreparedConsumption) {
        let wake = PreparedWake::new(consumption);
        let routed = self.resolve(wake.consumption.lane.shard_id());
        wake.log_committed(routed.label());
        match routed {
            Routed::Local => {
                self.hold(wake, true, "handoff_full");
                record("local");
            }
            Routed::Peer(target) => self.forward_prepared(target, wake, "commit"),
            other => {
                if matches!(other, Routed::NoCurrentView | Routed::NoOwner) {
                    record(other.label());
                }
                // No owner can be named now: the next local pass routes it.
                self.hold(wake, false, "handoff_full");
            }
        }
    }
}

impl PreparedWake {
    /// The receipt left this member without reaching a lane owner.
    pub(super) fn log_dropped(&self, reason: &'static str) {
        let identity = crate::telemetry::evidence::process();
        let consumption = &self.consumption;
        tracing::warn!(
            operation_id = %consumption.operation_id,
            reservation_id = %consumption.reservation_id,
            sandbox_id = %consumption.sandbox_id,
            lane = %consumption.lane.as_str(),
            wake_id = %self.wake_id,
            reason = %reason,
            relay_attempts = self.relay_attempts,
            origin_incarnation = %self.origin.incarnation,
            pod = %identity.pod,
            pod_uid = %identity.pod_uid(),
            incarnation = %identity.incarnation,
            "wpv2_prepared_wake_dropped"
        );
    }
}

/// Count one prepared receipt hand-off outcome.
pub(super) fn record_prepared(result: &'static str) {
    metrics::counter!("cma_relay_prepared_wake_total", "result" => result).increment(1);
}

#[cfg(test)]
impl WakeAfterCommit {
    /// Fill this member's hand-off to capacity with distinct synthetic receipts.
    pub(in crate::agent_manager::relay) fn fixture_fill_prepared(&self, lane: WarmPoolLane) {
        let mut held = self.prepared.consumptions.lock().unwrap();
        while held.len() < MAX_HELD {
            let id = format!("fill-{}", held.len());
            held.push(PreparedWake::new(PreparedConsumption {
                operation_id: id.clone(),
                reservation_id: id.clone(),
                sandbox_id: id,
                lane,
                commit: crate::store::native_prepared::PreparedCommit::Confirmed,
            }));
        }
    }

    /// Hold `wake` exactly as given, as a pass that returned it would.
    pub(in crate::agent_manager::relay) fn fixture_hold_prepared(&self, wake: PreparedWake) {
        self.hand_over(wake, false).unwrap();
    }

    /// The receipts held here, without routing any of them.
    pub(in crate::agent_manager::relay) fn fixture_held_prepared(&self) -> Vec<PreparedWake> {
        self.prepared.consumptions.lock().unwrap().clone()
    }

    /// End the cooldown of the held receipt `wake_id` now.
    pub(in crate::agent_manager::relay) fn fixture_expire_prepared_retry(&self, wake_id: &str) {
        let mut held = self.prepared.consumptions.lock().unwrap();
        let wake = held
            .iter_mut()
            .find(|wake| wake.wake_id == wake_id)
            .unwrap();
        assert!(wake.relay_retry_at.is_some());
        wake.relay_retry_at = Some(tokio::time::Instant::now());
    }
}
