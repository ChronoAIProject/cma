//! Persisted Agent log segment formats and collection handles.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use layer2_core::sandbox::store::SandboxStoreError;

pub mod active_proof;
pub mod adoption_pressure;
pub mod answer;
pub mod audit;
pub mod audit_command;
pub mod capture;
pub mod capture_budget;
pub mod capture_legacy;
pub mod capture_point_context;
pub mod capture_point_rules;
pub mod capture_points;
pub mod capture_tail;
mod codec;
#[doc(hidden)]
pub mod codec_rules;
#[cfg(test)]
mod codec_tests;
pub mod collection_lookup;
mod collections;
pub mod command_evidence;
pub mod conversation;
pub mod current_publication;
pub mod digest;
mod envelope;
#[doc(hidden)]
pub mod event_views;
pub mod evidence;
pub mod evidence_rules;
pub mod keyed;
pub mod log_store;
pub mod ordinary;
pub mod preview_budget;
pub mod projection;
pub mod projection_output;
pub mod publication;
pub mod read_observation;
pub mod reads;
pub mod retention;
pub mod schema;
pub mod snapshot;
pub mod source_keys;
pub mod startup_failure;
pub mod startup_failure_rules;
pub mod telemetry;
pub mod terminal;
pub mod transaction_scope;
pub mod transcript_materialize;
pub mod writer_admission;
pub mod writer_bootstrap;
pub mod writer_commit;
pub mod writer_control;
pub mod writer_gate;
pub mod writer_plan;
pub mod writer_projection;
pub mod writer_readback;
pub mod writer_reconcile;
pub mod writer_transactions;

pub use codec::{Head, Seal};
pub use collections::SegmentCollections;
pub use digest::{incarnation, incarnation_fields, valid_digest};
pub use envelope::{read_format, require_agent_version, validate_identity};

pub use crate::agent_log_storage::retention_plan::{HEADS, PROJECTIONS};

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SEGMENTS: &str = "agent_log_segments";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PUBLICATIONS: &str = "agent_log_publications";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const EVIDENCE: &str = "agent_log_evidence";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const AUDITS: &str = "agent_log_audits";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RECOVERY_WORK: &str = "agent_capacity_recovery_work";
pub const COLLECTIONS: &[&str] = &[
    HEADS,
    SEGMENTS,
    PUBLICATIONS,
    PROJECTIONS,
    EVIDENCE,
    AUDITS,
    writer_gate::COLLECTION,
    writer_admission::COLLECTION,
    RECOVERY_WORK,
];
pub const FORMAT: &str = crate::rules::SEGMENTED_FORMAT;
pub const READER: &str = crate::rules::SEGMENT_READER;
pub const MIGRATION: &str = crate::rules::SEGMENT_MIGRATION;
pub const MAX_SEQUENCE: i64 = crate::rules::SEGMENT_MAX_SEQUENCE;
pub const MAX_ENTRIES: i64 = crate::rules::SEGMENT_MAX_ENTRIES;
pub const NORMAL_AGENT_LOG_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_BYTES: i64 =
    NORMAL_AGENT_LOG_BYTES as i64 + STOP_RESERVE_BYTES as i64 + DELETE_RESERVE_BYTES as i64;
pub use codec_rules::MAX_SEAL_BYTES;

// Stop may finish one durable assistant message.
pub const STOP_RESERVE_BYTES: usize =
    512 * 1024 + layer2_core::sandbox::MAX_DURABLE_AGENT_MESSAGE_BYTES;
pub const DELETE_RESERVE_BYTES: usize = 512 * 1024;

#[derive(Debug)]
pub enum TransactionLogError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

impl From<SandboxStoreError> for TransactionLogError {
    // formal: no decision — Wrap the existing domain error without changing it.
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(error)
    }
}

#[track_caller]
// formal: blocked — Record the caller and return the fixed segment error. | layer2_core diagnostics | No choice here. The error text never changes. | agent_log_handles::a_segment_error_names_its_caller_and_keeps_one_text
pub fn corrupt() -> SandboxStoreError {
    layer2_core::dependency_diagnostics::response_integrity::Branch::Segment.record();
    SandboxStoreError::Corrupt("Agent log segment identity, format or integrity is invalid".into())
}

// formal: blocked — Read a field that must be present but may be null. | Serde | Serde refuses a missing field and reads null as no value. | agent_log_handles::a_nullable_segment_field_must_be_present
pub fn required_nullable<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    <Option<T> as serde::Deserialize>::deserialize(deserializer)
}
