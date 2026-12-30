use super::continuation_policy::{
    artifact_slot, rendered_digest_matches, supplement_index_matches, ContinuationReadiness,
    ContinuationSource, SourceWindow,
};
use super::protocol::{sha256, supplement_text, MediaArtifactClaim};
use super::require_media_evidence;
use super::upload_policy::MediaEvidence;
use super::{
    MediaCaller, MediaContinuations, MediaError as Error, MediaPath, MediaSupplement,
    MediaUploadRecord,
};
use layer2_core::sandbox::agent_io::{
    AgentResponseReading, CommandAdmissionError, CommandLedgerError, ExternalEventContinuation,
};
impl MediaContinuations {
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
            binding_generation: parent
                .authorization
                .grant_revision
                .ok_or(Error::Forbidden)?,
            source_generation: body.gateway_binding_generation,
            source_expires_at: body.event_expires_at,
            artifact_id: artifact_slot(
                &artifact.attachment_index.to_string(),
                artifact.kind.as_str(),
            ),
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
            .map_err(|e| match e {
                CommandAdmissionError::Ledger(
                    CommandLedgerError::Unavailable
                    | CommandLedgerError::Corrupt
                    | CommandLedgerError::QueueFull,
                ) => Error::Unavailable,
                CommandAdmissionError::Ledger(
                    CommandLedgerError::IdempotencyConflict | CommandLedgerError::Conflict,
                ) => Error::Conflict,
                CommandAdmissionError::Authority(
                    layer2_core::sandbox::agent_io::CommandAuthorizationError::Unavailable,
                ) => Error::Unavailable,
                CommandAdmissionError::Access(error) => super::parent::resource_error(error),
                CommandAdmissionError::Input(_) => Error::Invalid,
                _ => Error::Forbidden,
            })
    }
}
