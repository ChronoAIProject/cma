use crate::checkpoint::{CheckpointReceipt, WriterState};
use crate::runtime_failure::WireValueError;
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

mod receipt_checks;

pub use receipt_checks::{snapshot_archive_size_valid, snapshot_export_header_matches};
#[cfg(verus_keep_ghost)]
include!("home_snapshot_export_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_SNAPSHOT_EXPORT_CONVERSATIONS: usize = 256;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeSnapshotConversationIdentity {
    pub agent_id: String,
    pub conversation_id: String,
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeSnapshotExportConversation {
    pub identity: HomeSnapshotConversationIdentity,
    pub archive_sha256: String,
}

// Rule — Match the ordered Agent and conversation identities and each exact lowercase digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_export_conversations_rule(observed@, expected@, result)))]
pub fn snapshot_export_conversations_match(
    observed: &[HomeSnapshotExportConversation],
    expected: &[HomeSnapshotConversationIdentity],
) -> bool {
    if observed.len() != expected.len() {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            observed.len() == expected.len(),
            index <= observed.len(),
            forall |i: int| 0 <= i < index ==>
                snapshot_export_conversation_at(#[trigger] observed@[i], expected@[i]),
        decreases observed.len() - index,
    ))]
    for index in 0..observed.len() {
        let item = &observed[index];
        let identity = &expected[index];
        if item.identity.agent_id.as_str() != identity.agent_id.as_str()
            || item.identity.conversation_id.as_str() != identity.conversation_id.as_str()
            || !crate::runtime_ledger_maintenance::valid_sha256(item.archive_sha256.as_str())
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(exists |i: int| 0 <= i < observed@.len()
                    && !snapshot_export_conversation_at(#[trigger] observed@[i], expected@[i])) by {
                    assert(0 <= (index as int) < observed@.len());
                    assert(!snapshot_export_conversation_at(observed@[index as int], expected@[index as int]));
                };
            }
            return false;
        }
    }
    true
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

/// Provider-validated input for reading a captured home from the runtime.
pub struct RuntimeSnapshotExportInput {
    pub sandbox_id: String,
    pub home_identity: String,
    pub runtime_generation: u64,
    pub snapshot_epoch: u64,
    pub request_sha256: String,
    pub conversations: Vec<HomeSnapshotConversationIdentity>,
    /// The canonical provider request, retained verbatim for publication.
    pub request_record: Vec<u8>,
}

/// Failure to decode a projected export request or validate its authority.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotExportInputError {
    MalformedRecord,
    InvalidRequest,
    InvalidHomeIdentity,
    UnencodableRecord,
}

impl HomeSnapshotExportAuthority for RuntimeSnapshotExportInput {
    type Error = WireValueError;

    // formal: no decision — Carry the digest and epoch and borrow the ordered conversations from validated input.
    fn export_binding(&self) -> Result<HomeSnapshotExportBinding<'_>, WireValueError> {
        Ok(HomeSnapshotExportBinding {
            request_sha256: self.request_sha256.clone(),
            snapshot_epoch: self.snapshot_epoch,
            conversations: &self.conversations,
        })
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
    // formal: blocked — Obtain the request binding, then apply the checked header, digest, archive and ordered receipt rules. | HomeSnapshotExportAuthority | snapshot_export_header_matches, valid_sha256, snapshot_archive_reference_matches, snapshot_archive_size_valid and snapshot_export_conversations_match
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
            || !snapshot_export_conversations_match(&self.conversations, binding.conversations)
        {
            return Err(WireValueError::Rejected(
                "snapshot export authority or receipt is inconsistent".into(),
            )
            .into());
        }
        Ok(())
    }
}
