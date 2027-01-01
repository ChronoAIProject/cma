use super::continuation_policy::{
    artifact_slot, rendered_digest_matches, supplement_index_matches, ContinuationReadiness,
    ContinuationSource, SourceWindow,
};
use super::protocol::{sha256, supplement_text, MediaArtifactClaim};
use super::require_media_evidence;
use super::upload_policy::{
    media_supplement_admission_failure, MediaEvidence, SupplementAdmissionFailure,
    SupplementAdmissionRoute,
};
use super::{
    MediaCaller, MediaContinuations, MediaError as Error, MediaPath, MediaSupplement,
    MediaUploadRecord,
};
use crate::agent_command_service::CommandAdmissionError;
use layer2_core::sandbox::agent_io::{
    AgentResponseReading, CommandAuthorizationError, CommandLedgerError, ExternalEventContinuation,
};
impl MediaContinuations {
    // formal: core — Submit the exact checked continuation and retain the original admission refusal. | media_continuations::upload_policy::media_supplement_admission_failure
    pub async fn supplement(
        &self,
        caller: MediaCaller<'_>,
        path: MediaPath,
        body: MediaSupplement,
    ) -> Result<AgentResponseReading, Error> {
        let (parent, _) = self.parent_for_caller(&caller, &path).await?;
        let parent_response_id = require_media_evidence(
            parent.receipt.response_id.clone(),
            MediaEvidence::ContinuationAuthority,
        )?;
        let parent = parent.receipt.envelope;
        let artifact: MediaArtifactClaim =
            serde_json::from_value(body.artifact).map_err(|_| Error::Invalid)?;
        artifact
            .validate_derived_text(&body.derived_text)
            .map_err(|_| Error::Invalid)?;
        if !supplement_index_matches(path.attachment_index, artifact.attachment_index) {
            return Err(Error::Invalid);
        }
        let record = self
            .uploads
            .get_media_upload(&MediaUploadRecord::id(
                &parent.command_id,
                path.attachment_index,
            ))
            .await?;
        let record = require_media_evidence(record, MediaEvidence::SupplementUpload)?;
        record.validate()?;
        let requested = ContinuationSource::Supplement {
            parent_fingerprint: &parent.request_fingerprint,
            source: SourceWindow {
                generation: body.gateway_binding_generation,
                expires_at: body.event_expires_at,
            },
        };
        match record.continuation_readiness(requested) {
            ContinuationReadiness::Ready => {}
            ContinuationReadiness::NotReady => return Err(Error::NotReady),
            ContinuationReadiness::Conflict => return Err(Error::Conflict),
            ContinuationReadiness::Forbidden => return Err(Error::Forbidden),
        }
        let receipt =
            require_media_evidence(record.receipt.as_ref(), MediaEvidence::SupplementUpload)?;
        if !record.artifact.is_original_of(&artifact) {
            return Err(Error::Conflict);
        }
        let text = supplement_text(&artifact, &receipt.path, &body.derived_text)
            .map_err(|_| Error::Invalid)?;
        if !rendered_digest_matches(artifact.text_sha256.as_deref(), &sha256(text.as_bytes())) {
            return Err(Error::Conflict);
        }
        let proof = ExternalEventContinuation {
            parent_response_id,
            parent_command_id: parent.command_id,
            parent_fingerprint: parent.request_fingerprint,
            binding_generation: require_media_evidence(
                parent.authorization.grant_revision,
                MediaEvidence::ContinuationAuthority,
            )?,
            source_generation: body.gateway_binding_generation,
            source_expires_at: body.event_expires_at,
            artifact_id: artifact_slot(&artifact.attachment_index.to_string(), artifact.kind),
            source_proof: serde_json::to_value(&artifact).map_err(|_| Error::Invalid)?,
        };
        self.commands
            .admit_external_continuation(
                caller.context,
                caller.credential.ok_or(Error::Forbidden)?,
                proof,
                text,
                self,
            )
            .await
            .map_err(supplement_admission_error)
    }
}

// formal: core — Retain the original ledger and custody error classes and the resource payload. | media_continuations::upload_policy::media_supplement_admission_failure
fn supplement_admission_error(error: CommandAdmissionError) -> Error {
    let observed = match error {
        CommandAdmissionError::Ledger(CommandLedgerError::Unavailable) => {
            SupplementAdmissionFailure::LedgerUnavailable
        }
        CommandAdmissionError::Ledger(CommandLedgerError::Corrupt) => {
            SupplementAdmissionFailure::LedgerCorrupt
        }
        CommandAdmissionError::Ledger(CommandLedgerError::QueueFull) => {
            SupplementAdmissionFailure::LedgerQueueFull
        }
        CommandAdmissionError::Ledger(CommandLedgerError::IdempotencyConflict) => {
            SupplementAdmissionFailure::LedgerIdempotencyConflict
        }
        CommandAdmissionError::Ledger(CommandLedgerError::Conflict) => {
            SupplementAdmissionFailure::LedgerConflict
        }
        CommandAdmissionError::Authority(CommandAuthorizationError::Unavailable) => {
            SupplementAdmissionFailure::AuthorityUnavailable
        }
        CommandAdmissionError::Access(error) => SupplementAdmissionFailure::Resource(error),
        CommandAdmissionError::Input(_) => SupplementAdmissionFailure::Input,
        _ => SupplementAdmissionFailure::Refused,
    };
    match media_supplement_admission_failure(observed) {
        SupplementAdmissionRoute::Unavailable => Error::Unavailable,
        SupplementAdmissionRoute::Conflict => Error::Conflict,
        SupplementAdmissionRoute::Invalid => Error::Invalid,
        SupplementAdmissionRoute::Forbidden => Error::Forbidden,
        SupplementAdmissionRoute::Resource(error) => super::parent::resource_error(error),
    }
}
