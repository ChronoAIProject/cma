use super::continuation_policy::{
    continuation_readiness, ContinuationReadiness, ContinuationSource, StoredSource,
};
use super::protocol::{sha256, MediaArtifactClaim, MediaContinuationKind};
use super::upload_policy::{
    exact_attachment_receipt, retained_upload_receipt_is_valid, upload_record_shape_is_valid,
    AttachmentReceiptFields, UploadRecordShape,
};
use super::{attachment_path, MediaError, MediaUploadIntent};
use layer2_core::{ids::AgentCommandId, sandbox::agent_attachments::AgentAttachment, AgentId};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MediaUploadRecord {
    pub id: String,
    pub parent_command_id: AgentCommandId,
    pub parent_fingerprint: String,
    pub agent_id: AgentId,
    pub binding_generation: u64,
    pub source_generation: Option<u64>,
    pub source_expires_at: i64,
    pub artifact: MediaArtifactClaim,
    pub receipt: Option<AgentAttachment>,
}
impl MediaUploadRecord {
    // formal: no decision — Hash the serialized original media identity tuple and prefix its digest.
    pub fn id(parent: &AgentCommandId, index: u8) -> String {
        format!(
            "att_{}",
            sha256(
                &serde_json::to_vec(&("cma-event-media-v1", parent, index))
                    .expect("typed identity")
            )
        )
    }
    // formal: core — Require the original upload shape and preserve the exact optional retained receipt. | media_continuations::upload_policy::retained_upload_receipt_is_valid
    pub fn validate(&self) -> Result<(), MediaError> {
        self.artifact.validate().map_err(|_| MediaError::Conflict)?;
        let derived_id = Self::id(&self.parent_command_id, self.artifact.attachment_index);
        let shape = UploadRecordShape {
            id: &self.id,
            derived_id: &derived_id,
            original: self.artifact.kind == MediaContinuationKind::Original,
            has_derived_digest: self.artifact.text_sha256.is_some(),
            parent_fingerprint_bytes: self.parent_fingerprint.len(),
            binding_generation: self.binding_generation,
            source_generation: self.source_generation,
            source_expiry: self.source_expires_at,
        };
        if !upload_record_shape_is_valid(shape) {
            return Err(MediaError::Conflict);
        }
        let expected;
        let retained = match &self.receipt {
            Some(receipt) => {
                expected = self.expected_receipt();
                Some((receipt_fields(&expected), receipt_fields(receipt)))
            }
            None => None,
        };
        if !retained_upload_receipt_is_valid(retained) {
            return Err(MediaError::Conflict);
        }
        Ok(())
    }
    // formal: core — Bind the retained receipt and source fields to the exact continuation evidence. | media_continuations::continuation_policy::continuation_readiness
    pub(super) fn continuation_readiness(
        &self,
        requested: ContinuationSource<'_>,
    ) -> ContinuationReadiness {
        let stored = StoredSource {
            has_receipt: self.receipt.is_some(),
            parent_fingerprint: &self.parent_fingerprint,
            binding_generation: self.binding_generation,
            source_generation: self.source_generation,
            source_expires_at: self.source_expires_at,
        };
        continuation_readiness(stored, requested)
    }

    // formal: core — Construct the legacy receipt with its exact attachment path. | media_continuations::attachment_path::attachment_path
    pub fn expected_receipt(&self) -> AgentAttachment {
        AgentAttachment {
            id: self.id.clone(),
            agent_id: self.agent_id.clone(),
            name: self.artifact.name.clone(),
            path: attachment_path(self.agent_id.as_str(), &self.id, &self.artifact.name),
            size_bytes: self.artifact.size_bytes,
            media_type: self.artifact.media_type.clone(),
            sha256: self.artifact.source_sha256.clone(),
        }
    }
    // formal: core — Borrow the upload identity from the Serde record and typed IDs. | media_continuations::upload_intent::MediaUploadIntent::matches
    pub fn same_intent(&self, other: &Self) -> bool {
        self.intent().matches(&other.intent())
    }

    // formal: no decision — Borrow the record and artifact fields for intent comparison.
    fn intent(&self) -> MediaUploadIntent<'_> {
        let Self {
            id,
            parent_command_id,
            parent_fingerprint,
            agent_id,
            binding_generation,
            source_generation,
            source_expires_at,
            artifact:
                MediaArtifactClaim {
                    attachment_index,
                    kind,
                    content_sha256,
                    source_sha256,
                    name,
                    media_type,
                    size_bytes,
                    text_sha256,
                },
            receipt: _,
        } = self;
        MediaUploadIntent {
            id,
            parent_command_id: &parent_command_id.0,
            parent_fingerprint,
            agent_id: &agent_id.0,
            binding_generation: *binding_generation,
            source_generation: *source_generation,
            source_expires_at: *source_expires_at,
            attachment_index: *attachment_index,
            kind: *kind as isize,
            name,
            media_type,
            size_bytes: *size_bytes,
            content_sha256,
            source_sha256,
            text_sha256,
        }
    }
}
// formal: no decision — Borrow the fields of the legacy file receipt for exact comparison.
fn receipt_fields(receipt: &AgentAttachment) -> AttachmentReceiptFields<'_> {
    let AgentAttachment {
        id,
        agent_id,
        name,
        path,
        size_bytes,
        media_type,
        sha256,
    } = receipt;
    AttachmentReceiptFields {
        id,
        agent: &agent_id.0,
        name,
        path,
        size_bytes: *size_bytes,
        media_type,
        digest: sha256,
    }
}

// formal: core — Compare the expected and observed legacy receipts across all stored fields. | media_continuations::upload_policy::exact_attachment_receipt
pub(super) fn receipt_matches(expected: &AgentAttachment, observed: &AgentAttachment) -> bool {
    exact_attachment_receipt(receipt_fields(expected), receipt_fields(observed))
}

#[async_trait::async_trait]
pub trait MediaUploadStore: Send + Sync {
    async fn get_media_upload(&self, id: &str) -> Result<Option<MediaUploadRecord>, MediaError>;
    async fn reserve_media_upload(
        &self,
        record: &MediaUploadRecord,
    ) -> Result<MediaUploadRecord, MediaError>;
    async fn complete_media_upload(
        &self,
        record: &MediaUploadRecord,
        receipt: &AgentAttachment,
    ) -> Result<MediaUploadRecord, MediaError>;
}
