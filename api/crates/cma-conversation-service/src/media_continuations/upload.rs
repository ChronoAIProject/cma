use super::continuation_policy::{retry_upload_source_guard, SourceGuardFailure};
use super::model::receipt_matches;
use super::protocol::{sha256, MediaArtifactClaim, MediaContinuationKind};
use super::require_media_evidence;
use super::upload_policy::{
    admit_upload_body, media_access_failure, media_writer_failure, upload_action,
    upload_size_matches, AttachmentWriterFailure, MediaEvidence, MediaWriterFailure, UploadAction,
    UploadBodyConflict,
};
use super::{
    MediaCaller, MediaContinuations, MediaError as Error, MediaPath, MediaUploadParams,
    MediaUploadRecord,
};
use layer2_core::sandbox::agent_attachments::{
    AgentAttachment, AttachmentAdmission, AttachmentError, AttachmentMetadata,
    AttachmentSourceGuard,
};
use std::sync::Arc;

struct UploadProof {
    service: Arc<MediaContinuations>,
    record: MediaUploadRecord,
}
#[async_trait::async_trait]
impl AttachmentSourceGuard for UploadProof {
    // formal: core — Retry only when the original upload source is unavailable. | media_continuations::continuation_policy::retry_upload_source_guard
    async fn check(&self) -> Result<(), AttachmentError> {
        let outcome = self.service.check_upload(&self.record, &self.record.artifact).await;
        let Err(error) = outcome else {
            return Ok(());
        };
        let observed = match error {
            Error::Unavailable => SourceGuardFailure::Unavailable,
            Error::NotReady => SourceGuardFailure::NotReady,
            _ => SourceGuardFailure::Refused,
        };
        if retry_upload_source_guard(observed) {
            Err(AttachmentError::Unavailable)
        } else {
            Err(AttachmentError::Conflict)
        }
    }
}
pub struct MediaUpload {
    service: Arc<MediaContinuations>,
    record: MediaUploadRecord,
    admission: AttachmentAdmission,
}
impl MediaUpload {
    // formal: core — Check the original body before revalidating the source and replaying or writing the exact receipt. | media_continuations::upload_policy::admit_upload_body
    pub async fn upload(self, bytes: Vec<u8>) -> Result<AgentAttachment, Error> {
        let size_bytes = bytes.len() as u64;
        let expected_size = self.record.artifact.size_bytes;
        let digest = upload_size_matches(expected_size, size_bytes).then(|| sha256(&bytes));
        admit_upload_body(
            expected_size,
            size_bytes,
            &self.record.artifact.source_sha256,
            digest.as_deref(),
        )
        .map_err(|UploadBodyConflict| Error::Conflict)?;
        let action = upload_action(self.record.receipt.is_some());
        self.service
            .check_upload(&self.record, &self.record.artifact)
            .await?;
        if action == UploadAction::RevalidateThenReplay {
            return require_media_evidence(self.record.receipt, MediaEvidence::CompletedWrite);
        }
        let receipt = self
            .service
            .attachments
            .upload(self.admission, bytes)
            .await
            .map_err(attachment_error)?;
        if !receipt_matches(&self.record.expected_receipt(), &receipt) {
            return Err(Error::Conflict);
        }
        let saved = self
            .service
            .uploads
            .complete_media_upload(&self.record, &receipt)
            .await?;
        self.service.check_upload(&saved, &saved.artifact).await?;
        require_media_evidence(saved.receipt, MediaEvidence::CompletedWrite)
    }
}
impl MediaContinuations {
    // formal: core — Return the exact attachment receipt only after rechecking its original source. | media_continuations::upload_policy::require_media_evidence
    pub async fn attachment(
        &self,
        caller: MediaCaller<'_>,
        path: MediaPath,
    ) -> Result<AgentAttachment, Error> {
        let (parent, _) = self.parent_for_caller(&caller, &path).await?;
        let record = self
            .uploads
            .get_media_upload(&MediaUploadRecord::id(
                &parent.receipt.envelope.command_id,
                path.attachment_index,
            ))
            .await?;
        let record = require_media_evidence(record, MediaEvidence::AttachmentLookup)?;
        self.check_upload(&record, &record.artifact).await?;
        require_media_evidence(record.receipt, MediaEvidence::AttachmentLookup)
    }

    // formal: core — Require the attested parent binding before reserving the original upload. | media_continuations::upload_policy::require_media_evidence
    pub async fn prepare_upload(
        self: Arc<Self>,
        caller: MediaCaller<'_>,
        path: MediaPath,
        params: MediaUploadParams,
        media_type: String,
        size_bytes: u64,
    ) -> Result<MediaUpload, Error> {
        let (parent, authorized) = self.parent_for_caller(&caller, &path).await?;
        let parent = parent.receipt.envelope;
        let artifact = MediaArtifactClaim {
            attachment_index: path.attachment_index,
            kind: MediaContinuationKind::Original,
            content_sha256: params.sha256.clone(),
            source_sha256: params.sha256,
            name: params.name,
            media_type,
            size_bytes,
            text_sha256: None,
        };
        artifact.validate().map_err(|_| Error::Invalid)?;
        self.attest(
            &parent,
            params.gateway_binding_generation,
            params.event_expires_at,
            &artifact,
        )
        .await?;
        let binding_generation = require_media_evidence(
            parent.authorization.grant_revision,
            MediaEvidence::ContinuationAuthority,
        )?;
        let record = MediaUploadRecord {
            id: MediaUploadRecord::id(&parent.command_id, path.attachment_index),
            parent_command_id: parent.command_id.clone(),
            parent_fingerprint: parent.request_fingerprint.clone(),
            agent_id: parent.agent_id.clone(),
            binding_generation,
            source_generation: params.gateway_binding_generation,
            source_expires_at: params.event_expires_at,
            artifact,
            receipt: None,
        };
        let record = self.uploads.reserve_media_upload(&record).await?;
        let admission = self
            .attachments
            .admit_external_event(
                authorized,
                &parent,
                record.id.clone(),
                AttachmentMetadata {
                    key: &record.id,
                    name: &record.artifact.name,
                    media_type: &record.artifact.media_type,
                },
                Arc::new(UploadProof {
                    service: self.clone(),
                    record: record.clone(),
                }),
            )
            .map_err(attachment_error)?;
        Ok(MediaUpload {
            service: self,
            record,
            admission,
        })
    }
}
// formal: core — Translate legacy writer evidence and preserve the exact media failure. | media_continuations::upload_policy::media_writer_failure
fn attachment_error(error: AttachmentError) -> Error {
    let observed = match error {
        AttachmentError::RuntimeCapacity(capacity) => {
            AttachmentWriterFailure::RuntimeCapacity(capacity)
        }
        AttachmentError::Invalid => AttachmentWriterFailure::Invalid,
        AttachmentError::TooLarge => AttachmentWriterFailure::TooLarge,
        AttachmentError::NotReady => AttachmentWriterFailure::NotReady,
        AttachmentError::Unsupported => AttachmentWriterFailure::Unsupported,
        AttachmentError::Conflict => AttachmentWriterFailure::Conflict,
        AttachmentError::Access(error) => AttachmentWriterFailure::Resource(media_access_failure(
            super::parent::project_media_access(error),
        )),
        AttachmentError::Unavailable => AttachmentWriterFailure::Unavailable,
    };
    match media_writer_failure(observed) {
        MediaWriterFailure::RuntimeCapacity(capacity) => Error::RuntimeCapacity(capacity),
        MediaWriterFailure::Invalid => Error::Invalid,
        MediaWriterFailure::TooLarge => Error::TooLarge,
        MediaWriterFailure::NotReady => Error::NotReady,
        MediaWriterFailure::Conflict => Error::Conflict,
        MediaWriterFailure::Forbidden => Error::Forbidden,
        MediaWriterFailure::Unavailable => Error::Unavailable,
    }
}
