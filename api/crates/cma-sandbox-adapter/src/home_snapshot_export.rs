//! Export authority and metadata for one immutable home snapshot.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{AdapterError, HomeSnapshotObservation, HomeSnapshotRequest, Result};
use cma_runtime_wire::home_snapshot_export::{
    HomeSnapshotExportAuthority, HomeSnapshotExportBinding, RuntimeSnapshotExportInput,
    SnapshotExportInputError,
};

pub use cma_runtime_wire::home_snapshot_export::{
    HomeSnapshotConversationIdentity, HomeSnapshotExportConversation, HomeSnapshotExportReceipt,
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

    // formal: open — Check the exact retained authority, capture stamp and ordered conversation identities.
    pub fn validate(&self) -> Result<()> {
        self.observation.receipt.validate_for(&self.snapshot)?;
        let stamp = self.observation.captured_at.as_ref().ok_or_else(invalid)?;
        let _: k8s_openapi::apimachinery::pkg::apis::meta::v1::Time =
            serde_json::from_value(serde_json::Value::String(stamp.clone()))
                .map_err(|_| invalid())?;
        if !self.observation.ready || self.runtime_generation == 0 {
            return Err(invalid());
        }
        Self::validate_conversations(&self.conversations)
    }

    /// Validate the identity set before the immutable snapshot is allocated.
    pub fn validate_conversations(identities: &[HomeSnapshotConversationIdentity]) -> Result<()> {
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

    pub fn computed_sha256(&self) -> Result<String> {
        self.validate()?;
        let bytes = serde_json::to_vec(self).map_err(|_| invalid())?;
        Ok(request_digest(&bytes))
    }
}

/// Decode and validate the existing provider request format before exposing runtime fields.
// formal: blocked — Require valid provider and Home authority before projecting the exact runtime fields and the canonical request. | Serde and native Home authority | Runtime fixtures check the original publication bytes and refusal of mismatched source authority. | snapshot_export::tests::export_uses_one_fixed_tree_and_the_admitted_conversation
// formal: open — Retain the canonical native request and project only its validated home authority.
pub fn decode_snapshot_export_input(
    bytes: &[u8],
) -> std::result::Result<RuntimeSnapshotExportInput, SnapshotExportInputError> {
    let request: HomeSnapshotExportRequest =
        serde_json::from_slice(bytes).map_err(|_| SnapshotExportInputError::MalformedRecord)?;
    request
        .validate()
        .map_err(|_| SnapshotExportInputError::InvalidRequest)?;
    let home_identity = request
        .snapshot
        .home
        .identity()
        .map_err(|_| SnapshotExportInputError::InvalidHomeIdentity)?;
    let request_record =
        serde_json::to_vec(&request).map_err(|_| SnapshotExportInputError::UnencodableRecord)?;
    Ok(RuntimeSnapshotExportInput {
        sandbox_id: request.snapshot.home.request.sandbox_id,
        home_identity,
        runtime_generation: request.runtime_generation,
        snapshot_epoch: request.snapshot.epoch,
        request_sha256: request_digest(&request_record),
        conversations: request.conversations,
        request_record,
    })
}

/// Compare a retained publication using the same typed provider record equality as the writer.
// formal: blocked — Decode both native records and compare their complete typed authority. | Serde and native Home authority | Runtime replay checks the same authority with different JSON whitespace and rejects a changed timestamp spelling. | snapshot_export::tests::output_cannot_be_reused_by_another_capture_or_accept_corrupted_bytes
// formal: open — Compare the complete decoded request, including the original captured_at spelling.
pub fn same_snapshot_export_record(stored: &[u8], expected: &[u8]) -> serde_json::Result<bool> {
    Ok(serde_json::from_slice::<HomeSnapshotExportRequest>(stored)?
        == serde_json::from_slice::<HomeSnapshotExportRequest>(expected)?)
}

fn request_digest(bytes: &[u8]) -> String {
    let mut digest = Sha256::new();
    digest.update(b"cma-home-snapshot-export-v1\0");
    digest.update(bytes);
    format!("{:x}", digest.finalize())
}

impl HomeSnapshotExportAuthority for HomeSnapshotExportRequest {
    type Error = AdapterError;

    // formal: core — Pass the validated request digest, the exact epoch and the borrowed conversation order. | home_snapshot_export::HomeSnapshotExportRequest::computed_sha256
    fn export_binding(&self) -> Result<HomeSnapshotExportBinding<'_>> {
        Ok(HomeSnapshotExportBinding {
            request_sha256: self.computed_sha256()?,
            snapshot_epoch: self.snapshot.epoch,
            conversations: &self.conversations,
        })
    }
}

fn invalid() -> AdapterError {
    AdapterError::Rejected("snapshot export authority or receipt is inconsistent".into())
}
