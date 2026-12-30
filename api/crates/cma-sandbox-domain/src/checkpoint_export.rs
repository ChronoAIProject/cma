//! Metadata from the same immutable disk as the uploaded home archive.

use std::time::{Duration, UNIX_EPOCH};

use cma_runtime_wire::home_snapshot_export::{
    HomeSnapshotExportPolicy, HomeSnapshotExportReceipt, HomeSnapshotExportRequest,
};
use cma_types::{rfc3339_at, AgentId};

use super::{
    invalid_checkpoint, SandboxCheckpointConversationRef, SandboxCheckpointRef, SandboxModelError,
};

impl SandboxCheckpointRef {
    /// Use the receipt returned by a verified immutable-view export/upload.
    /// This projection does not fetch storage or consult current Agent heads:
    /// those may have advanced while the captured archive was being uploaded.
    // formal: open — Prove exact immutable receipt and timestamp projection into the checkpoint.
    pub fn seal_export<Request: HomeSnapshotExportPolicy>(
        request: &HomeSnapshotExportRequest<Request>,
        receipt: &HomeSnapshotExportReceipt,
    ) -> Result<Self, SandboxModelError> {
        receipt
            .validate_for(request)
            .map_err(|_| invalid_checkpoint())?;
        let captured = UNIX_EPOCH
            .checked_add(Duration::from_secs(
                request
                    .capture_time_unix_seconds()
                    .map_err(|_| invalid_checkpoint())?,
            ))
            .ok_or_else(invalid_checkpoint)?;
        let mut reference = Self {
            epoch: receipt.checkpoint.epoch,
            object_reference: receipt.checkpoint.object_reference.clone(),
            sha256: receipt.checkpoint.sha256.clone(),
            conversations: receipt
                .conversations
                .iter()
                .map(|conversation| SandboxCheckpointConversationRef {
                    agent_id: AgentId(conversation.identity.agent_id.clone()),
                    conversation_id: conversation.identity.conversation_id.clone(),
                    archive_sha256: conversation.archive_sha256.clone(),
                })
                .collect(),
            sealed_at: rfc3339_at(captured),
            manifest_sha256: String::new(),
        };
        reference.manifest_sha256 = reference.canonical_digest()?;
        reference.validate()?;
        Ok(reference)
    }

    // formal: open — Prove exact checkpoint identity against the verified snapshot export.
    pub fn validate_export<Request: HomeSnapshotExportPolicy>(
        &self,
        request: &HomeSnapshotExportRequest<Request>,
        receipt: &HomeSnapshotExportReceipt,
    ) -> Result<(), SandboxModelError> {
        if *self != Self::seal_export(request, receipt)? {
            return Err(invalid_checkpoint());
        }
        Ok(())
    }
}
