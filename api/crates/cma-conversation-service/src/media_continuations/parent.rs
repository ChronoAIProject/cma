use super::attestation_policy::{exact_media_binding_grant, parent_lookup_allowed};
use super::upload_policy::{
    media_access_failure, observe_media_access, MediaAccessFailure, MediaAccessObservation,
    MediaAccessSource,
};
use super::{
    parent_source_is_valid, MediaCaller, MediaContinuations, MediaError as Error, MediaPath,
};
use layer2_core::sandbox::agent_io::AdmissionIntegrity as _;
use layer2_core::{
    resource_access::{
        AccessPurpose, AuthorizedResource, CredentialSource, ResourceCapability, ResourceTarget,
    },
    sandbox::agent_io::{external_event_key, AdmittedAgentCommand, AgentCommandEnvelope},
};

#[cfg(test)]
#[path = "parent_tests.rs"]
mod tests;

impl MediaContinuations {
    // formal: core — Read the original admitted parent and use its exact current binding proof. | media_continuations::attestation_policy::exact_media_binding_grant
    pub(super) async fn parent_for_caller(
        &self,
        caller: &MediaCaller<'_>,
        path: &MediaPath,
    ) -> Result<(AdmittedAgentCommand, AuthorizedResource), Error> {
        if !parent_lookup_allowed(
            caller.context.credential_source == CredentialSource::Binding,
            path.attachment_index,
        ) {
            return Err(Error::Forbidden);
        }
        let key = external_event_key(
            &format!("binding:{}", path.binding_id),
            &path.conversation_id,
            &path.event_id,
        );
        let parent = self
            .store
            .get_external_event_command(&key)
            .await
            .map_err(|_| Error::Unavailable)?
            .ok_or(Error::Forbidden)?;
        parent.validate().map_err(|_| Error::Unavailable)?;
        self.validate_parent(&parent.receipt.envelope)?;
        let credential = caller.credential.ok_or(Error::Forbidden)?;
        let authorized = self
            .access
            .authorize(
                caller.context,
                Some(credential),
                &ResourceTarget::Agent {
                    agent_id: parent.receipt.envelope.agent_id.clone(),
                },
                ResourceCapability::Interact,
                AccessPurpose::Mutation {
                    started_at: std::time::SystemTime::now(),
                },
            )
            .await
            .map_err(resource_error)?;
        let grant = authorized
            .binding_authority()
            .map(|proof| (proof.binding.binding_id.as_str(), proof));
        let proof = exact_media_binding_grant(&path.binding_id, grant).ok_or(Error::Forbidden)?;
        proof
            .require_command(&parent.receipt.envelope)
            .map_err(|_| Error::Forbidden)?;
        Ok((parent, authorized))
    }
    // formal: core — Validate the legacy envelope before checking its binding event eligibility. | media_continuations::media_source_policy::parent_source_is_valid
    pub(super) fn validate_parent(&self, parent: &AgentCommandEnvelope) -> Result<(), Error> {
        parent.validate_integrity().map_err(|_| Error::Forbidden)?;
        if !parent_source_is_valid(
            parent.continuation.is_some(),
            parent.command.external_event().is_some(),
            parent.authorization.grant_revision,
            parent.authorization.authority_id.as_bytes(),
        ) {
            return Err(Error::Forbidden);
        }
        Ok(())
    }
}

// formal: blocked — Preserve the original Layer 2 access error before classification. | Layer 2 ResourceAccessError | Project all 19 foreign variants to observe_media_access, then keep the checked media refusal. | media_continuations::parent::tests::media_access_projection_covers_every_original_refusal
pub(super) fn project_media_access(
    error: layer2_core::resource_access::ResourceAccessError,
) -> MediaAccessObservation {
    use layer2_core::resource_access::{
        AccessError, MembershipError, ResourceAccessError, ResourceAccessStoreError,
    };
    let source = match error {
        ResourceAccessError::Store(ResourceAccessStoreError::Unavailable) => MediaAccessSource::StoreUnavailable,
        ResourceAccessError::Store(ResourceAccessStoreError::Corrupt) => MediaAccessSource::StoreCorrupt,
        ResourceAccessError::Store(ResourceAccessStoreError::Conflict) => MediaAccessSource::StoreConflict,
        ResourceAccessError::Membership(MembershipError::Unavailable) => MediaAccessSource::MembershipUnavailable,
        ResourceAccessError::Access(AccessError::RevalidationRequired) => {
            MediaAccessSource::AccessRevalidationRequired
        }
        ResourceAccessError::AccountDeletionInProgress => MediaAccessSource::AccountDeletionInProgress,
        ResourceAccessError::OwnerAgentSandboxMissing => MediaAccessSource::OwnerAgentSandboxMissing,
        ResourceAccessError::Access(AccessError::NotFound) => MediaAccessSource::AccessNotFound,
        ResourceAccessError::Access(AccessError::Forbidden) => MediaAccessSource::AccessForbidden,
        ResourceAccessError::Access(AccessError::UnsafeInteractiveShare) => {
            MediaAccessSource::AccessUnsafeInteractiveShare
        }
        ResourceAccessError::Membership(MembershipError::NotMember) => MediaAccessSource::MembershipNotMember,
        ResourceAccessError::Membership(MembershipError::InvalidEvidence) => {
            MediaAccessSource::MembershipInvalidEvidence
        }
        ResourceAccessError::Store(ResourceAccessStoreError::ShareRecipientUnavailable) => {
            MediaAccessSource::StoreShareRecipientUnavailable
        }
        ResourceAccessError::Store(ResourceAccessStoreError::NotFound) => MediaAccessSource::StoreNotFound,
        ResourceAccessError::Store(ResourceAccessStoreError::AgentSandboxAbsent(_)) => {
            MediaAccessSource::StoreAgentSandboxAbsent
        }
        ResourceAccessError::Store(ResourceAccessStoreError::UnsafeInteractiveShare) => {
            MediaAccessSource::StoreUnsafeInteractiveShare
        }
        ResourceAccessError::Store(ResourceAccessStoreError::Capacity) => MediaAccessSource::StoreCapacity,
        ResourceAccessError::Store(ResourceAccessStoreError::Invalid) => MediaAccessSource::StoreInvalid,
        ResourceAccessError::Store(ResourceAccessStoreError::IdempotencyConflict) => {
            MediaAccessSource::StoreIdempotencyConflict
        }
    };
    observe_media_access(source)
}

// formal: core — Apply the exact access result to the legacy media error. | media_continuations::upload_policy::media_access_failure
pub(super) fn resource_error(error: layer2_core::resource_access::ResourceAccessError) -> Error {
    match media_access_failure(project_media_access(error)) {
        MediaAccessFailure::Unavailable => Error::Unavailable,
        MediaAccessFailure::Forbidden => Error::Forbidden,
    }
}
