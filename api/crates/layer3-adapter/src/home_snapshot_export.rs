//! Export authority and metadata for one immutable home snapshot.

use std::collections::BTreeSet;

use sha2::{Digest, Sha256};

use crate::{
    AdapterError, HomeSnapshotObservation, HomeSnapshotRequest, Result,
    WriterState,
};

pub use cma_runtime_wire::home_snapshot_export::{
    HomeSnapshotConversationIdentity, HomeSnapshotExportConversation, HomeSnapshotExportReceipt,
    MAX_SNAPSHOT_EXPORT_CONVERSATIONS,
};

use crate::agent_sandbox::NativePoolClaimRequest;
use cma_runtime_wire::home_snapshot_export::HomeSnapshotExportAuthority;

pub type HomeSnapshotExportRequest =
    cma_runtime_wire::home_snapshot_export::HomeSnapshotExportRequest<NativePoolClaimRequest>;

impl HomeSnapshotExportAuthority for NativePoolClaimRequest {
    fn capture_seconds(export: &HomeSnapshotExportRequest) -> Result<u64> {
        export.validate()?;
        let stamp = export.observation.captured_at.as_ref().ok_or_else(invalid)?;
        let time: k8s_openapi::apimachinery::pkg::apis::meta::v1::Time =
            serde_json::from_value(serde_json::Value::String(stamp.clone()))
                .map_err(|_| invalid())?;
        u64::try_from(time.0.as_second()).map_err(|_| invalid())
    }

    fn validate_export(export: &HomeSnapshotExportRequest) -> Result<()> {
        export.observation.receipt.validate_for(&export.snapshot)?;
        let stamp = export.observation.captured_at.as_ref().ok_or_else(invalid)?;
        let _: k8s_openapi::apimachinery::pkg::apis::meta::v1::Time =
            serde_json::from_value(serde_json::Value::String(stamp.clone()))
                .map_err(|_| invalid())?;
        if !export.observation.ready || export.runtime_generation == 0 {
            return Err(invalid());
        }
        Self::validate_conversation_set(&export.conversations)
    }

    fn validate_conversation_set(
        identities: &[HomeSnapshotConversationIdentity],
    ) -> Result<()> {
        if identities.len() > MAX_SNAPSHOT_EXPORT_CONVERSATIONS {
            return Err(invalid());
        }
        let mut agents = BTreeSet::new();
        let mut conversations = BTreeSet::new();
        let mut previous = None;
        for identity in identities {
            if identity.agent_id.is_empty()
                || identity.agent_id.len() > 64
                || identity.agent_id.starts_with('.')
                || !identity
                    .agent_id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
                || identity.conversation_id.is_empty()
                || identity.conversation_id.len() > 256
                || identity.conversation_id.trim() != identity.conversation_id
                || identity.conversation_id.chars().any(char::is_control)
                || !agents.insert(&identity.agent_id)
                || !conversations.insert(&identity.conversation_id)
                || previous.is_some_and(|prior| prior >= identity)
            {
                return Err(invalid());
            }
            previous = Some(identity);
        }
        Ok(())
    }

    fn export_digest(export: &HomeSnapshotExportRequest) -> Result<String> {
        export.validate()?;
        let bytes = serde_json::to_vec(export).map_err(|_| invalid())?;
        let mut digest = Sha256::new();
        digest.update(b"cma-home-snapshot-export-v1\0");
        digest.update(bytes);
        Ok(format!("{:x}", digest.finalize()))
    }

    fn validate_export_receipt(
        receipt: &HomeSnapshotExportReceipt,
        request: &HomeSnapshotExportRequest,
    ) -> Result<()> {
        if receipt.request_sha256 != request.computed_sha256()?
            || receipt.checkpoint.epoch != request.snapshot.epoch
            || receipt.checkpoint.writers != WriterState::Resumed
            || !sha256(&receipt.checkpoint.sha256)
            || receipt.checkpoint.object_reference != format!("home-{}.cma", receipt.checkpoint.sha256)
            || receipt.archive_bytes == 0
            || receipt.archive_bytes > 17 * 1024 * 1024 * 1024
            || receipt.conversations.len() != request.conversations.len()
            || receipt
                .conversations
                .iter()
                .zip(&request.conversations)
                .any(|(observed, expected)| {
                    &observed.identity != expected || !sha256(&observed.archive_sha256)
                })
        {
            return Err(invalid());
        }
        Ok(())
    }
}

fn sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn invalid() -> AdapterError {
    AdapterError::Rejected("snapshot export authority or receipt is inconsistent".into())
}
