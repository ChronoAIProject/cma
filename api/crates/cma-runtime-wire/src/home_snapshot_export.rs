use crate::{
    checkpoint::CheckpointReceipt,
    home_snapshot::{HomeSnapshotPolicy, HomeSnapshotObservation, HomeSnapshotRequest},
};
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

pub const MAX_SNAPSHOT_EXPORT_CONVERSATIONS: usize = 256;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeSnapshotConversationIdentity {
    pub agent_id: String,
    pub conversation_id: String,
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeSnapshotExportConversation {
    pub identity: HomeSnapshotConversationIdentity,
    pub archive_sha256: String,
}

/// Ordered identities and the provider's unrounded timestamp bind this export.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeSnapshotExportRequest<Request> {
    pub snapshot: HomeSnapshotRequest<Request>,
    pub observation: HomeSnapshotObservation,
    pub runtime_generation: u64,
    /// Identities admitted before capture; contents come exclusively from the disk view.
    pub conversations: Vec<HomeSnapshotConversationIdentity>,
}

/// The Home and per-conversation hashes describe the same immutable disk.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeSnapshotExportReceipt {
    pub request_sha256: String,
    pub checkpoint: CheckpointReceipt,
    pub archive_bytes: u64,
    pub conversations: Vec<HomeSnapshotExportConversation>,
}

/// The provider translates its own clock and owns validation and digest construction.
pub trait HomeSnapshotExportPolicy: HomeSnapshotPolicy {
    fn capture_seconds(export: &HomeSnapshotExportRequest<Self>) -> Result<u64, Self::Error>;
    fn validate_export(export: &HomeSnapshotExportRequest<Self>) -> Result<(), Self::Error>;
    fn validate_conversation_set(
        identities: &[HomeSnapshotConversationIdentity],
    ) -> Result<(), Self::Error>;
    fn export_digest(export: &HomeSnapshotExportRequest<Self>) -> Result<String, Self::Error>;
    fn validate_export_receipt(
        receipt: &HomeSnapshotExportReceipt,
        request: &HomeSnapshotExportRequest<Self>,
    ) -> Result<(), Self::Error>;
}

impl<Request: HomeSnapshotExportPolicy> HomeSnapshotExportRequest<Request> {
    // formal: no decision — Forward the original observation for provider clock conversion.
    pub fn capture_time_unix_seconds(&self) -> Result<u64, Request::Error> {
        Request::capture_seconds(self)
    }

    // formal: no decision — Forward the retained typed export to its authority.
    pub fn validate(&self) -> Result<(), Request::Error> {
        Request::validate_export(self)
    }

    // formal: no decision — Forward the complete identity list in supplied order.
    pub fn validate_conversations(
        identities: &[HomeSnapshotConversationIdentity],
    ) -> Result<(), Request::Error> {
        Request::validate_conversation_set(identities)
    }

    // formal: no decision — Forward every retained field without rounding capture time.
    pub fn computed_sha256(&self) -> Result<String, Request::Error> {
        Request::export_digest(self)
    }
}

impl HomeSnapshotExportReceipt {
    // formal: no decision — Pass the retained checkpoint, conversation digests and request together.
    pub fn validate_for<Request: HomeSnapshotExportPolicy>(
        &self,
        request: &HomeSnapshotExportRequest<Request>,
    ) -> Result<(), Request::Error> {
        Request::validate_export_receipt(self, request)
    }
}
