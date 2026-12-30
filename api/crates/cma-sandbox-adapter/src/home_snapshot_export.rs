//! Export authority and metadata for one immutable home snapshot.

use std::collections::BTreeSet;

use k8s_openapi::apimachinery::pkg::apis::meta::v1::Time;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub(crate) mod validation;
use validation::{
    snapshot_export_agent_valid, snapshot_export_capture, snapshot_export_clock,
    snapshot_export_count_valid,
};

use crate::{AdapterError, HomeSnapshotObservation, HomeSnapshotRequest, Result};
use cma_runtime_wire::home_snapshot_export::{
    HomeSnapshotExportAuthority, HomeSnapshotExportBinding, RuntimeSnapshotExportInput,
    SnapshotExportInputError,
};
use cma_runtime_wire::home_volume::identifier;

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
        let observed = self.observation.captured_at.as_deref().and_then(capture_seconds);
        snapshot_export_clock(observed.ok_or_else(invalid)?).ok_or_else(invalid)
    }

    // formal: open — Check the exact retained authority, capture stamp and ordered conversation identities.
    pub fn validate(&self) -> Result<()> {
        self.observation.receipt.validate_for(&self.snapshot)?;
        let observed = self.observation.captured_at.as_deref().and_then(capture_seconds);
        snapshot_export_capture(observed, self.observation.ready, self.runtime_generation)
            .ok_or_else(invalid)?;
        Self::validate_conversations(&self.conversations)
    }

    /// Validate the identity set before the immutable snapshot is allocated.
    // formal: open — Check exact combined ordering and uniqueness after the proved count and identifier rules.
    pub fn validate_conversations(identities: &[HomeSnapshotConversationIdentity]) -> Result<()> {
        if !snapshot_export_count_valid(identities.len()) {
            return Err(invalid());
        }
        let mut agents = BTreeSet::new();
        let mut conversations = BTreeSet::new();
        let mut previous = None;
        for identity in identities {
            if !snapshot_export_agent_valid(identity.agent_id.as_bytes())
                || !identifier(&identity.conversation_id)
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

fn capture_seconds(stamp: &str) -> Option<i64> {
    let time: Time = serde_json::from_value(serde_json::Value::String(stamp.to_owned())).ok()?;
    Some(time.0.as_second())
}

/// Decode and validate the existing provider request format before exposing runtime fields.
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
