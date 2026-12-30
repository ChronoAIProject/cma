use crate::checkpoint::{CheckpointReceipt, WriterState};
use crate::runtime_failure::WireValueError;
use serde::{Deserialize, Serialize};

mod receipt_checks;

pub use receipt_checks::{snapshot_archive_size_valid, snapshot_export_header_matches};
#[cfg(verus_keep_ghost)]
include!("home_snapshot_export_spec.rs");

pub const MAX_SNAPSHOT_EXPORT_CONVERSATIONS: usize = 256;

/// Read the signed Unix seconds from a provider capture timestamp. The caller
/// keeps the original timestamp spelling in the export authority.
// formal: blocked — Decode the provider timestamp and project its signed Unix seconds. | jiff and serde | The timestamp grammar belongs to the pinned timestamp decoder used by Kubernetes Time. | snapshot_capture_timestamp_preserves_seconds_and_rejects_invalid_spelling
pub fn parse_capture_seconds(value: &str) -> Option<i64> {
    let timestamp: jiff::Timestamp =
        serde_json::from_value(serde_json::Value::String(value.to_owned())).ok()?;
    Some(timestamp.as_second())
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeSnapshotConversationIdentity {
    pub agent_id: String,
    pub conversation_id: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeSnapshotExportConversation {
    pub identity: HomeSnapshotConversationIdentity,
    pub archive_sha256: String,
}

/// Validated request fields required to compare an export receipt.
pub struct HomeSnapshotExportBinding<'a> {
    pub request_sha256: String,
    pub snapshot_epoch: u64,
    pub conversations: &'a [HomeSnapshotConversationIdentity],
}

/// The originating request must validate before it exposes receipt authority.
pub trait HomeSnapshotExportAuthority {
    type Error: From<WireValueError>;

    fn export_binding(&self) -> Result<HomeSnapshotExportBinding<'_>, Self::Error>;
}

/// The home archive and conversation hashes were read from the same immutable source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeSnapshotExportReceipt {
    pub request_sha256: String,
    pub checkpoint: CheckpointReceipt,
    pub archive_bytes: u64,
    pub conversations: Vec<HomeSnapshotExportConversation>,
}

impl HomeSnapshotExportReceipt {
    // formal: blocked — Require the exact request and epoch, final writers, canonical archive evidence and ordered conversations. | request authority projection | The provider request still owns digest selection and native storage validation. | snapshot_export_receipt_checks_bound_digest_finality_and_order
    pub fn validate_for<A: HomeSnapshotExportAuthority>(
        &self,
        request: &A,
    ) -> Result<(), A::Error> {
        let binding = request.export_binding()?;
        if !snapshot_export_header_matches(
            self.request_sha256.as_str(),
            binding.request_sha256.as_str(),
            self.checkpoint.epoch,
            binding.snapshot_epoch,
            self.checkpoint.writers == WriterState::Resumed,
        ) || !crate::runtime_ledger_maintenance::valid_sha256(&self.checkpoint.sha256)
            || !receipt_checks::snapshot_archive_reference_matches(
                self.checkpoint.object_reference.as_bytes(),
                self.checkpoint.sha256.as_bytes(),
            )
            || !snapshot_archive_size_valid(self.archive_bytes)
            || self.conversations.len() != binding.conversations.len()
            || self
                .conversations
                .iter()
                .zip(binding.conversations)
                .any(|(observed, expected)| {
                    &observed.identity != expected
                        || !crate::runtime_ledger_maintenance::valid_sha256(
                            &observed.archive_sha256,
                        )
                })
        {
            return Err(WireValueError::Rejected(
                "snapshot export authority or receipt is inconsistent".into(),
            )
            .into());
        }
        Ok(())
    }
}
