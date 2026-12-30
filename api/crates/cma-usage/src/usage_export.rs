//! Wire records and validation for retained usage evidence.

#[cfg(feature = "reporting")]
pub mod allocated_payload;
#[cfg(feature = "reporting")]
pub mod allocated_projection;
#[allow(dead_code)]
pub(crate) mod allocated_projection_rules;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(feature = "reporting")]
pub mod completeness;
#[allow(dead_code)]
pub(crate) mod completeness_rules;
pub(crate) mod contract;
#[cfg(feature = "reporting")]
pub mod custody_records;
#[allow(dead_code)]
pub(crate) mod custody_rules;
#[allow(dead_code)]
pub(crate) mod delivery_rules;
#[cfg(feature = "reporting")]
pub mod delivery_state;
#[allow(dead_code)]
pub(crate) mod identifier;
#[allow(dead_code)]
pub(crate) mod inventory;
#[cfg(feature = "reporting")]
pub mod inventory_records;
#[cfg(feature = "reporting")]
pub mod measured;
#[allow(dead_code)]
pub(crate) mod measured_bridge_rules;
pub mod measured_completeness_rules;
#[allow(dead_code)]
pub(crate) mod measured_delivery_rules;
#[allow(dead_code)]
pub(crate) mod measured_discovery_rules;
#[allow(dead_code)]
pub(crate) mod measured_lease_rules;
#[allow(dead_code)]
pub(crate) mod measured_preparation_rules;
#[allow(dead_code)]
pub(crate) mod measured_publication_rules;
#[allow(dead_code)]
pub(crate) mod measured_publish_rules;
#[allow(dead_code)]
pub(crate) mod measured_rebuild_rules;
#[allow(dead_code)]
pub(crate) mod measured_repair_rules;
#[allow(dead_code)]
pub(crate) mod measured_residual_rules;
#[allow(dead_code)]
pub(crate) mod measured_resource_rules;
#[allow(dead_code)]
pub(crate) mod measured_rules;
pub mod measured_selection;
#[allow(dead_code)]
pub(crate) mod measured_statement_state;
#[allow(dead_code)]
pub(crate) mod measured_timeline_rules;
#[cfg(feature = "reporting")]
mod outbox;
#[cfg(feature = "reporting")]
pub mod records;
pub mod wire;

pub use contract::{
    integer, retry_seconds, CompletenessReceipt, Cursor, Custody, MissingRange, Receipt,
};

/// The retained producer bytes are the transport input, including on retry.
#[derive(Clone, Debug)]
pub struct FrozenUsageEvent {
    pub event_id: String,
    pub stream_id: String,
    pub namespace: String,
    pub sequence: u64,
    pub digest: String,
    pub produced_at_ms: u64,
    pub payload: Vec<u8>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportError {
    Unavailable,
    RateLimited(u64),
    Unauthorized,
    Forbidden,
    CursorChanged,
    Prerequisite,
    Conflict,
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EvidenceError {
    Corrupt,
    MissingBinding,
}
