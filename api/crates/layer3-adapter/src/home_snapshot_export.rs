//! Export authority and metadata for one immutable home snapshot.

use cma_sandbox_contract::home_snapshot_authority::{
    snapshot_archive, snapshot_archive_roster, snapshot_encoded, snapshot_export, snapshot_roster,
    ConversationArchive, ExportArchive, ExportObservation, ExportStep,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    AdapterError, CheckpointReceipt, HomeSnapshotObservation, HomeSnapshotRequest, Result,
    WriterState,
};

pub use cma_runtime_wire::home_snapshot_export::{
    HomeSnapshotConversationIdentity, HomeSnapshotExportConversation,
    MAX_SNAPSHOT_EXPORT_CONVERSATIONS,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeSnapshotExportRequest {
    pub snapshot: HomeSnapshotRequest,
    pub observation: HomeSnapshotObservation,
    pub runtime_generation: u64,
    /// Identities admitted before capture; contents come exclusively from the disk view.
    pub conversations: Vec<HomeSnapshotConversationIdentity>,
}

impl HomeSnapshotExportRequest {
    /// Normalize the provider timestamp only when projecting into a service
    /// clock. The full original timestamp remains bound by the request digest.
    pub fn capture_time_unix_seconds(&self) -> Result<u64> {
        self.validate()?;
        let stamp = self.observation.captured_at.as_ref().ok_or_else(invalid)?;
        let time: k8s_openapi::apimachinery::pkg::apis::meta::v1::Time =
            serde_json::from_value(serde_json::Value::String(stamp.clone()))
                .map_err(|_| invalid())?;
        u64::try_from(time.0.as_second()).map_err(|_| invalid())
    }

    // formal: no decision — Supply the original capture and the timestamp parse result to cma_sandbox_contract::home_snapshot_authority::snapshot_export before validate_conversations.
    pub fn validate(&self) -> Result<()> {
        self.observation.receipt.validate_for(&self.snapshot)?;
        let ExportStep::Parse(stamp) = snapshot_export(
            ExportObservation::Capture(self.observation.captured_at.as_deref()),
        ) else {
            return Err(invalid());
        };
        let timestamp = serde_json::from_value::<k8s_openapi::apimachinery::pkg::apis::meta::v1::Time>(
            serde_json::Value::String(stamp.to_owned()),
        );
        if snapshot_export(ExportObservation::Parsed {
            timestamp: timestamp.is_ok(),
            ready: self.observation.ready,
            generation: self.runtime_generation,
        }) != ExportStep::ValidateRoster {
            return Err(invalid());
        }
        Self::validate_conversations(&self.conversations)
    }

    /// Validate the identity set before the immutable snapshot is allocated.
    // formal: no decision — Project every requested Agent and conversation in stored order through cma_sandbox_contract::home_snapshot_authority::snapshot_roster.
    pub fn validate_conversations(identities: &[HomeSnapshotConversationIdentity]) -> Result<()> {
        let rows: Vec<_> = identities
            .iter()
            .map(|row| (row.agent_id.as_str(), row.conversation_id.as_str()))
            .collect();
        if !snapshot_roster(&rows) {
            return Err(invalid());
        }
        Ok(())
    }

    // formal: no decision — Admit the original request, then hash only the complete successful encoding through cma_sandbox_contract::home_snapshot_authority::snapshot_encoded.
    pub fn computed_sha256(&self) -> Result<String> {
        self.validate()?;
        let bytes = snapshot_encoded(serde_json::to_vec(self)).ok_or_else(invalid)?;
        let mut digest = Sha256::new();
        digest.update(b"cma-home-snapshot-export-v1\0");
        digest.update(bytes);
        Ok(format!("{:x}", digest.finalize()))
    }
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
    // formal: no decision — Use cma_sandbox_contract::home_snapshot_authority::snapshot_archive before snapshot_archive_roster on the original ordered rows.
    pub fn validate_for(&self, request: &HomeSnapshotExportRequest) -> Result<()> {
        let computed = request.computed_sha256()?;
        if !snapshot_archive(ExportArchive {
            stored_request: &self.request_sha256,
            computed_request: &computed,
            snapshot_epoch: request.snapshot.epoch,
            archive_epoch: self.checkpoint.epoch,
            resumed: self.checkpoint.writers == WriterState::Resumed,
            archive_digest: &self.checkpoint.sha256,
            reference: &self.checkpoint.object_reference,
            bytes: self.archive_bytes,
        }) {
            return Err(invalid());
        }
        let requested: Vec<_> = request
            .conversations
            .iter()
            .map(|row| (row.agent_id.as_str(), row.conversation_id.as_str())).collect();
        let found: Vec<_> = self
            .conversations
            .iter()
            .map(|row| ConversationArchive {
                identity: (&row.identity.agent_id, &row.identity.conversation_id),
                digest: &row.archive_sha256,
            })
            .collect();
        if !snapshot_archive_roster(&requested, &found) {
            return Err(invalid());
        }
        Ok(())
    }
}

fn invalid() -> AdapterError {
    AdapterError::Rejected("snapshot export authority or receipt is inconsistent".into())
}
