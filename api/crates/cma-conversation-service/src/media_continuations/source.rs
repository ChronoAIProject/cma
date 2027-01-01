use super::attestation_policy::{
    activity_attestation_matches, attestation_action, AttestationAction, AttestationObservation,
    ExpectedActivity, RetainedActivity,
};
use super::continuation_policy::{
    append_continuation_text, artifact_slot_matches, continuation_proof_check,
    rendered_digest_matches, retry_source_guard, ContinuationProofCheck, ContinuationReadiness,
    ContinuationSource, SourceGuardFailure, SourceWindow,
};
use super::protocol::{sha256, MediaArtifactClaim};
use super::require_media_evidence;
use super::upload_policy::MediaEvidence;
use super::upload_policy::{
    media_upload_authority_failure, upload_parent_binding_matches, ObservedParentBinding,
    UploadAuthorityFailure, UploadAuthorityRoute, UploadParentBinding,
};
use super::MediaError as Error;
use super::{media_binding_suffix, source_window_is_current, MediaContinuations, MediaUploadRecord};
use layer2_core::sandbox::agent_io::ExternalEventContinuationPolicy as _;
use layer2_core::sandbox::agent_io::{
    AdmissionReceipt, AgentCommand, AgentCommandEnvelope, AgentContent, CommandAuthorizationError,
    CommandSourceGuard, ResourceCommandAuthorizationError,
};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Attestation {
    current: bool,
}

// formal: core — Apply the proved Gateway action to the legacy media error. | media_continuations::attestation_policy::attestation_action
fn require_attestation_action(observation: AttestationObservation) -> Result<(), Error> {
    match attestation_action(observation) {
        AttestationAction::Continue => Ok(()),
        AttestationAction::Invalid => Err(Error::Invalid),
        AttestationAction::Unavailable => Err(Error::Unavailable),
        AttestationAction::Forbidden => Err(Error::Forbidden),
    }
}

impl MediaContinuations {
    // formal: core — Attest the retained activity for the exact provider binding suffix. | media_continuations::media_source_policy::media_binding_suffix
    pub(super) async fn attest(
        &self,
        parent: &AgentCommandEnvelope,
        generation: Option<u64>,
        expiry: i64,
        artifact: &MediaArtifactClaim,
    ) -> Result<(), Error> {
        self.validate_parent(parent)?;
        artifact.validate().map_err(|_| Error::Invalid)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| Error::Unavailable)?
            .as_secs();
        if !source_window_is_current(expiry, now, generation) {
            return Err(Error::Forbidden);
        }
        let event = parent.command.external_event().ok_or(Error::Forbidden)?;
        // The retained value was serialized by Gateway. Hash its complete wire
        // representation; Gateway checks that digest against its sealed Activity.
        // Manager consumes only attachment/identity fields, never normalizes it.
        let activity = event.payload.get("activity").ok_or(Error::Forbidden)?;
        let attachments = activity
            .pointer("/kind/attachments")
            .and_then(serde_json::Value::as_array)
            .ok_or(Error::Forbidden)?;
        let expected = ExpectedActivity {
            event_id: &event.event_id,
            channel_id: &event.source_id,
            conversation_id: &event.conversation_id,
            reference: &event.reference,
        };
        let observed = RetainedActivity {
            kind: activity
                .pointer("/kind/type")
                .and_then(serde_json::Value::as_str),
            has_attachment_source: attachments
                .get(usize::from(artifact.attachment_index))
                .and_then(|attachment| attachment.get("source"))
                .is_some_and(|source| !source.is_null()),
            event_id: activity.get("event_id").and_then(serde_json::Value::as_str),
            channel_id: event
                .payload
                .get("channel_id")
                .and_then(serde_json::Value::as_str),
            conversation_id: event
                .payload
                .get("conversation_id")
                .and_then(serde_json::Value::as_str),
            reference: event
                .payload
                .get("event_ref")
                .and_then(serde_json::Value::as_str),
        };
        if !activity_attestation_matches(expected, observed) {
            return Err(Error::Forbidden);
        }
        let provider_binding_id =
            media_binding_suffix(&parent.authorization.authority_id).ok_or(Error::Forbidden)?;
        let body = serde_json::json!({"event_ref":event.reference,
            "provider_binding_id":provider_binding_id,
            "channel_id":event.source_id,"conversation_id":event.conversation_id,"event_id":event.event_id,
            "activity_sha256":super::protocol::activity_digest(activity.clone()),
            "binding_generation":generation,"event_expires_at":expiry,"artifact":artifact});
        require_attestation_action(AttestationObservation::RequestLength(
            serde_json::to_vec(&body).map_err(|_| Error::Invalid)?.len(),
        ))?;
        let mut response = self
            .client
            .post(self.gateway.clone())
            .json(&body)
            .send()
            .await
            .map_err(|_| Error::Unavailable)?;
        require_attestation_action(AttestationObservation::Headers {
            status: response.status().as_u16(),
            content_length: response.content_length(),
        })?;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| Error::Unavailable)? {
            require_attestation_action(AttestationObservation::Chunk {
                received: bytes.len(),
                added: chunk.len(),
            })?;
            bytes.extend_from_slice(&chunk);
        }
        let result: Attestation = serde_json::from_slice(&bytes).map_err(|_| Error::Unavailable)?;
        require_attestation_action(AttestationObservation::CurrentFlag(result.current))
    }
    // formal: core — Recheck the exact stored parent and carry resource or custody refusal before attesting. | media_continuations::upload_policy::media_upload_authority_failure
    pub(super) async fn check_upload(
        &self,
        record: &MediaUploadRecord,
        artifact: &MediaArtifactClaim,
    ) -> Result<AdmissionReceipt, Error> {
        record.validate()?;
        if !record.artifact.is_original_of(artifact) {
            return Err(Error::Conflict);
        }
        let parent = self
            .store
            .get_command(&record.parent_command_id)
            .await
            .map_err(|_| Error::Unavailable)?
            .ok_or(Error::Forbidden)?;
        parent.validate().map_err(|_| Error::Unavailable)?;
        let receipt = parent.receipt;
        let parent = &receipt.envelope;
        self.validate_parent(parent)?;
        let expected = UploadParentBinding {
            fingerprint: &record.parent_fingerprint,
            agent: record.agent_id.as_str(),
            binding_generation: record.binding_generation,
        };
        let observed = ObservedParentBinding {
            fingerprint: &parent.request_fingerprint,
            agent: parent.agent_id.as_str(),
            binding_generation: parent.authorization.grant_revision,
        };
        if !upload_parent_binding_matches(expected, observed) {
            return Err(Error::Forbidden);
        }
        let authority = self
            .authority
            .authorize_resource_command(&self.access, parent)
            .await
            .map_err(upload_authority_error)?;
        authority
            .current_snapshot()
            .await
            .map_err(super::parent::resource_error)?;
        self.attest(
            parent,
            record.source_generation,
            record.source_expires_at,
            artifact,
        )
        .await?;
        Ok(receipt)
    }
}
// formal: core — Keep the original resource error and distinguish transient custody from refusal. | media_continuations::upload_policy::media_upload_authority_failure
fn upload_authority_error(error: ResourceCommandAuthorizationError) -> Error {
    let observed = match error {
        ResourceCommandAuthorizationError::Custody(CommandAuthorizationError::Unavailable) => {
            UploadAuthorityFailure::CustodyUnavailable
        }
        ResourceCommandAuthorizationError::Custody(
            CommandAuthorizationError::Revoked | CommandAuthorizationError::RenewalRequired,
        ) => UploadAuthorityFailure::CustodyRefused,
        ResourceCommandAuthorizationError::Resource(error) => UploadAuthorityFailure::Resource(error),
    };
    match media_upload_authority_failure(observed) {
        UploadAuthorityRoute::Unavailable => Error::Unavailable,
        UploadAuthorityRoute::Forbidden => Error::Forbidden,
        UploadAuthorityRoute::Resource(error) => super::parent::resource_error(error),
    }
}

#[async_trait::async_trait]
impl CommandSourceGuard for MediaContinuations {
    // formal: core — Retry a continuation only for the original unavailable or not-ready result. | media_continuations::continuation_policy::retry_source_guard
    async fn check(
        &self,
        envelope: &AgentCommandEnvelope,
    ) -> Result<(), CommandAuthorizationError> {
        let Err(error) = self.check_continuation(envelope).await else {
            return Ok(());
        };
        let failure = match error {
            Error::Unavailable => SourceGuardFailure::Unavailable,
            Error::NotReady => SourceGuardFailure::NotReady,
            _ => SourceGuardFailure::Refused,
        };
        if retry_source_guard(failure) {
            Err(CommandAuthorizationError::Unavailable)
        } else {
            Err(CommandAuthorizationError::Revoked)
        }
    }
}
impl MediaContinuations {
    // formal: core — Require the original continuation proof before decoding or reading its source. | media_continuations::continuation_policy::continuation_proof_check
    async fn check_continuation(&self, envelope: &AgentCommandEnvelope) -> Result<(), Error> {
        let proof = match continuation_proof_check(envelope.continuation.as_ref()) {
            ContinuationProofCheck::Ordinary => return Ok(()),
            ContinuationProofCheck::Validate(proof) => proof,
        };
        proof.validate().map_err(|_| Error::Forbidden)?;
        let artifact: MediaArtifactClaim =
            serde_json::from_value(proof.source_proof.clone()).map_err(|_| Error::Forbidden)?;
        if !artifact_slot_matches(
            &artifact.attachment_index.to_string(),
            artifact.kind,
            &proof.artifact_id,
        ) {
            return Err(Error::Forbidden);
        }
        let record = self
            .uploads
            .get_media_upload(&MediaUploadRecord::id(
                &proof.parent_command_id,
                artifact.attachment_index,
            ))
            .await?;
        let record = require_media_evidence(record, MediaEvidence::ContinuationAuthority)?;
        let requested = ContinuationSource::Resume {
            binding_generation: proof.binding_generation,
            source: SourceWindow {
                generation: proof.source_generation,
                expires_at: proof.source_expires_at,
            },
        };
        if record.continuation_readiness(requested) != ContinuationReadiness::Ready {
            return Err(Error::Forbidden);
        }
        let text = match &envelope.command {
            AgentCommand::Message { input, .. } => {
                let mut text = String::new();
                for item in &input.content {
                    let part = match item {
                        AgentContent::Text { text } => Some(text.as_str()),
                        _ => None,
                    };
                    if !append_continuation_text(&mut text, part) {
                        return Err(Error::Forbidden);
                    }
                }
                text
            }
            _ => return Err(Error::Forbidden),
        };
        if !rendered_digest_matches(artifact.text_sha256.as_deref(), &sha256(text.as_bytes())) {
            return Err(Error::Forbidden);
        }
        let parent = self.check_upload(&record, &artifact).await?;
        proof
            .require_parent(envelope, &parent)
            .map_err(|_| Error::Forbidden)?;
        Ok(())
    }
}
