//! Export authority and metadata for one immutable home snapshot.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{AdapterError, HomeSnapshotObservation, HomeSnapshotRequest, Result};
use cma_runtime_wire::home_snapshot_export::{
    parse_capture_seconds, HomeSnapshotExportAuthority, HomeSnapshotExportBinding,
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
        let seconds = parse_capture_seconds(stamp).ok_or_else(invalid)?;
        u64::try_from(seconds).map_err(|_| invalid())
    }

    pub fn validate(&self) -> Result<()> {
        self.observation.receipt.validate_for(&self.snapshot)?;
        let stamp = self.observation.captured_at.as_ref().ok_or_else(invalid)?;
        parse_capture_seconds(stamp).ok_or_else(invalid)?;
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
        let mut digest = Sha256::new();
        digest.update(b"cma-home-snapshot-export-v1\0");
        digest.update(bytes);
        Ok(format!("{:x}", digest.finalize()))
    }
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
