//! Admission and revalidation for live Agent artifact publication.

use cma_types::resource_access::ResourceActor;
use cma_types::SubjectId;

/// Refusals from live publication checks and their original observations.
#[derive(Debug, PartialEq, Eq)]
pub enum ArtifactAuthorityError<E> {
    Rejected,
    Observation(E),
}

/// Only a matching authenticated human or direct API subject may publish.
pub fn permits_artifact_publication(
    caller_matches: bool,
    valid_principal: bool,
    actor: &ResourceActor,
    caller_subject: &SubjectId,
) -> bool {
    caller_matches
        && valid_principal
        && matches!(
            actor,
            ResourceActor::Human { subject }
                | ResourceActor::Api {
                    subject,
                    delegation_id: None,
                } if subject.as_str() == caller_subject.as_str()
        )
}

/// The publication deadline takes precedence over the capability decision.
pub fn check_artifact_publication_window<E>(
    expired: bool,
    capability: impl FnOnce() -> Result<(), E>,
) -> Result<(), ArtifactAuthorityError<E>> {
    if expired {
        return Err(ArtifactAuthorityError::Rejected);
    }
    match capability() {
        Ok(()) => Ok(()),
        Err(error) => Err(ArtifactAuthorityError::Observation(error)),
    }
}

/// Check the fence, retained binding and full scope in that order.
pub fn check_artifact_publication_snapshot<E>(
    same_fence: bool,
    binding: impl FnOnce() -> Result<bool, E>,
    scope: impl FnOnce() -> Result<bool, E>,
) -> Result<(), ArtifactAuthorityError<E>> {
    if !same_fence {
        return Err(ArtifactAuthorityError::Rejected);
    }
    match binding() {
        Ok(true) => {}
        Ok(false) => return Err(ArtifactAuthorityError::Rejected),
        Err(error) => return Err(ArtifactAuthorityError::Observation(error)),
    }
    match scope() {
        Ok(true) => Ok(()),
        Ok(false) => Err(ArtifactAuthorityError::Rejected),
        Err(error) => Err(ArtifactAuthorityError::Observation(error)),
    }
}
