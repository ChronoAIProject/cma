//! Takes in Guild's signed batches of events. Nothing of a batch is read,
//! and nothing touches storage, before its signature has been checked:
//! whoever can reach the address can send one.
//!
//! What this service acts on is stored before the delivery is answered.
//! Guild sends a batch again until it is answered with a success, and
//! sends nothing else of that workspace meanwhile.
use super::{
    events,
    signature::{self, Key, Refusal},
};
use async_trait::async_trait;
use layer2_core::{
    guild_shares::work::GuildWorkEventStore,
    signed_delivery::{DeliveryIntake, DeliveryOutcome, SignedDelivery},
};
use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Guild waits ten seconds for an answer. A write that takes longer than
/// this is answered as not stored, in time for Guild to hear it.
const STORE_BUDGET: Duration = Duration::from_secs(8);

type Keys = dyn Fn() -> Option<Vec<Key>> + Send + Sync;
type Clock = dyn Fn() -> SystemTime + Send + Sync;

pub(crate) struct GuildEventIntake {
    keys: Box<Keys>,
    runtime_id: String,
    events: Arc<dyn GuildWorkEventStore>,
    clock: Box<Clock>,
}

impl GuildEventIntake {
    /// `keys` yields the keys of the signing secrets as they are now, or
    /// nothing while they cannot be read. `runtime_id` is the id Guild
    /// knows this service by.
    pub(crate) fn new(
        keys: impl Fn() -> Option<Vec<Key>> + Send + Sync + 'static,
        runtime_id: String,
        events: Arc<dyn GuildWorkEventStore>,
    ) -> Self {
        Self {
            keys: Box::new(keys),
            runtime_id,
            events,
            clock: Box::new(SystemTime::now),
        }
    }

    async fn judge(&self, delivery: SignedDelivery<'_>) -> (DeliveryOutcome, &'static str) {
        use DeliveryOutcome::{Accepted, Malformed, Unauthentic, Unavailable};
        let headers = (
            delivery.header(signature::DELIVERY_ID),
            delivery.header(signature::TIMESTAMP),
            delivery.header(signature::SIGNATURE),
        );
        let (Some(delivery_id), Some(timestamp), Some(signed)) = headers else {
            return (Malformed, "unsigned");
        };
        let Some(keys) = (self.keys)() else {
            return (Unavailable, "secret_unavailable");
        };
        let now = (self.clock)()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let verified = signature::verify(&keys, delivery_id, timestamp, delivery.body, signed, now);
        drop(keys);
        match verified {
            Ok(()) => {}
            Err(Refusal::MalformedTimestamp) => return (Malformed, "malformed_timestamp"),
            Err(Refusal::NoMatch) => return (Unauthentic, "bad_signature"),
            Err(Refusal::OutsideTolerance) => return (Unauthentic, "stale"),
        }
        // From here on the batch is Guild's own.
        let Some(batch) = events::decode(delivery.body, &self.runtime_id) else {
            return (Malformed, "malformed");
        };
        count("ignored", batch.ignored);
        count("unreadable", batch.unreadable);
        if batch.unreadable > 0 {
            tracing::warn!(
                parent: None,
                unreadable = batch.unreadable,
                "guild events could not be read and were passed over"
            );
        }
        if batch.events.is_empty() {
            return (Accepted, "nothing_kept");
        }
        let recorded = self.events.record(&batch.events);
        match tokio::time::timeout(STORE_BUDGET, recorded).await {
            Ok(Ok(recorded)) => {
                count("recorded", recorded);
                count("repeated", batch.events.len().saturating_sub(recorded));
                (Accepted, "stored")
            }
            Ok(Err(_)) => (Unavailable, "store_unavailable"),
            Err(_) => (Unavailable, "store_slow"),
        }
    }
}

fn count(disposition: &'static str, events: usize) {
    metrics::counter!("cma_guild_events_total", "disposition" => disposition)
        .increment(events as u64);
}

#[async_trait]
impl DeliveryIntake for GuildEventIntake {
    async fn deliver(&self, delivery: SignedDelivery<'_>) -> DeliveryOutcome {
        let (outcome, reason) = self.judge(delivery).await;
        metrics::counter!("cma_guild_event_deliveries_total", "outcome" => reason).increment(1);
        outcome
    }
}

#[cfg(test)]
#[path = "intake_tests.rs"]
mod tests;
