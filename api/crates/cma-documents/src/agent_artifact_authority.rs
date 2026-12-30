//! Admission and revalidation for live Agent artifact publication.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_artifact_authority_spec.rs");

/// Refusals from live publication checks and their original observations.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ArtifactAuthorityError<E> {
    Rejected,
    Observation(E),
}

/// Actor fields supplied by the host's authenticated resource context.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ArtifactPublicationActor<'a> {
    Human(&'a str),
    Api { subject: &'a str, delegated: bool },
    Other,
}

/// Only a matching authenticated human or direct API subject may publish.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_authority_context_result(caller_matches, valid_principal, actor, caller_subject, result)))]
pub fn permits_artifact_publication(
    caller_matches: bool,
    valid_principal: bool,
    actor: ArtifactPublicationActor<'_>,
    caller_subject: &str,
) -> bool {
    caller_matches
        && valid_principal
        && match actor {
            ArtifactPublicationActor::Human(subject) => subject == caller_subject,
            ArtifactPublicationActor::Api { subject, delegated } => {
                !delegated && subject == caller_subject
            }
            ArtifactPublicationActor::Other => false,
        }
}

/// The publication deadline takes precedence over the capability decision.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires !expired ==> capability.requires(()),
    ensures artifact_authority_window_result(expired, capability, result)
))]
pub fn check_artifact_publication_window<E, C: FnOnce() -> Result<(), E>>(
    expired: bool,
    capability: C,
) -> Result<(), ArtifactAuthorityError<E>> {
    if expired {
        return Err(ArtifactAuthorityError::Rejected);
    }
    let observed = capability();
    match observed {
        Ok(()) => Ok(()),
        Err(error) => Err(ArtifactAuthorityError::Observation(error)),
    }
}

/// Check the fence, retained binding and full scope in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires binding.requires(()), scope.requires(()),
    ensures artifact_authority_snapshot_result(same_fence, binding, scope, result)
))]
pub fn check_artifact_publication_snapshot<E, B, S>(
    same_fence: bool,
    binding: B,
    scope: S,
) -> Result<(), ArtifactAuthorityError<E>>
where
    B: FnOnce() -> Result<bool, E>,
    S: FnOnce() -> Result<bool, E>,
{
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
