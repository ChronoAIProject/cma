//! Persisted Agent log segment formats and collection handles.
use layer2_core::sandbox::store::SandboxStoreError;

pub mod active_proof;
pub mod adoption_pressure;
pub mod audit_command;
pub mod capture_budget;
pub mod capture_legacy;
pub mod capture_point_rules;
pub mod capture_points;
pub mod capture_tail;
mod codec;
#[doc(hidden)]
pub mod codec_rules;
#[cfg(test)]
mod codec_tests;
mod collections;
pub mod digest;
mod envelope;
pub mod evidence;
pub mod evidence_rules;
pub mod preview_budget;
pub mod projection;
pub mod projection_output;
pub mod publication;
pub mod read_observation;
pub mod reads;
pub mod snapshot;
pub mod source_keys;
pub mod startup_failure_rules;
pub mod transcript_materialize;
pub mod writer_admission;
pub mod writer_gate;
pub mod writer_plan;
pub mod writer_projection;
pub mod writer_reconcile;

pub use codec::{Head, Seal};
pub use collections::SegmentCollections;
pub use digest::{incarnation, incarnation_fields, valid_digest};
pub use envelope::{read_format, require_agent_version, validate_identity};

pub use crate::agent_log_storage::retention_plan::{HEADS, PROJECTIONS};

pub const SEGMENTS: &str = "agent_log_segments";
pub const PUBLICATIONS: &str = "agent_log_publications";
pub const EVIDENCE: &str = "agent_log_evidence";
pub const AUDITS: &str = "agent_log_audits";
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
