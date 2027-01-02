//! Wire types for allocated usage custody and the retained receipt clock.

use crate::{
    allocated_outbox::FrozenUsageEvent,
    allocated_transport_rules::{allocated_receipt_decision, ReceiptEvent, ReceiptFields},
};
use serde::{Deserialize, Serialize};

pub use crate::allocated_transport_rules::{
    allocated_wire_integer as integer, Cursor, MissingRange, TransportError,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub receipt_id: String,
    pub event_id: String,
    pub stream_id: String,
    pub sequence: String,
    pub payload_digest: String,
    pub accepted_at_ms: String,
    pub custody: Custody,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Custody {
    Persisted,
}

impl Receipt {
    // formal: no decision — Borrow the actual wire fields for retention and validation.
    pub(super) fn fields(&self) -> ReceiptFields<'_> {
        ReceiptFields {
            receipt_id: &self.receipt_id,
            event_id: &self.event_id,
            stream_id: &self.stream_id,
            sequence: &self.sequence,
            digest: &self.payload_digest,
            accepted_at: &self.accepted_at_ms,
        }
    }

    // formal: core — Read the original SystemTime clock and pass both actual wire and event records. | allocated_transport_rules::allocated_receipt_decision
    pub fn validate(&self, event: &FrozenUsageEvent) -> Result<(), TransportError> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| TransportError::Invalid)?
            .as_millis();
        allocated_receipt_decision(
            &self.fields(),
            &ReceiptEvent {
                event_id: &event.event_id,
                stream_id: &event.stream_id,
                sequence: event.sequence,
                digest: &event.digest,
                produced_at: event.produced_at_ms,
            },
            now,
        )
    }
}
