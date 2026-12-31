//! Admission and revalidation for live Agent artifact publication.

use std::cmp::Ordering;

use cma_types::resource_access::{ResourceActor, ResourceScope, SharingIsolation};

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

/// Borrow the original actor's publication identity and delegation presence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_publication_actor_result(actor, result)))]
pub fn artifact_publication_actor(actor: &ResourceActor) -> ArtifactPublicationActor<'_> {
    match actor {
        ResourceActor::Human { subject } => ArtifactPublicationActor::Human(subject.as_str()),
        ResourceActor::Api { subject, delegation_id } => ArtifactPublicationActor::Api {
            subject: subject.as_str(),
            delegated: delegation_id.is_some(),
        },
        ResourceActor::Trigger { .. } | ResourceActor::Channel { .. } => {
            ArtifactPublicationActor::Other
        }
    }
}

/// Borrow the authorized resource scope, including its original isolation variant.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_artifact_scope_result(scope, result)))]
pub fn observed_artifact_scope(scope: &ResourceScope) -> ArtifactScopeView<'_> {
    ArtifactScopeView {
        sandbox: scope.sandbox_id.as_str(),
        agent: match &scope.agent_id {
            Some(agent) => Some(agent.as_str()),
            None => None,
        },
        owner: crate::agent_artifact_policy::artifact_owner_view(&scope.owner),
        independently_isolated: matches!(scope.sharing_isolation, SharingIsolation::IndependentlyIsolated),
    }
}

/// Match the subject and the complete ordered capability sets of the two callers.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_caller_match_result(caller, context, result)))]
pub fn artifact_caller_matches(
    caller: (&str, &[isize]),
    context: (&str, &[isize]),
) -> bool {
    if caller.0 != context.0 || caller.1.len() != context.1.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant caller.0@ == context.0@, caller.1.len() == context.1.len(),
            index <= caller.1.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] caller.1@[i] == context.1@[i],
        decreases caller.1.len() - index
    ))]
    while index < caller.1.len() {
        if caller.1[index] != context.1[index] {
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(caller.1@ =~= context.1@);
    }
    true
}

/// Rule — Authorize a contextual artifact read only for the identical subject and capability sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_read_caller_result(caller, context, result)))]
pub fn check_artifact_read_caller(
    caller: (&str, &[isize]),
    context: (&str, &[isize]),
) -> Result<(), ArtifactAuthorityError<()>> {
    if artifact_caller_matches(caller, context) {
        Ok(())
    } else {
        Err(ArtifactAuthorityError::Rejected)
    }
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

/// Match both Caller records before consulting principal validity, then classify the observed actor.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        artifact_caller_match_result(caller, context, true)
            ==> principal.requires(()) && unique_artifact_observation(principal),
        artifact_caller_match_result(caller, context, true) && principal.ensures((), true)
            ==> actor.requires(()) && unique_artifact_observation(actor),
    ensures artifact_publication_caller_result(caller, context, principal, actor, result)
))]
pub fn check_artifact_publication_caller<'a, P, A>(
    caller: (&str, &[isize]),
    context: (&str, &[isize]),
    principal: P,
    actor: A,
) -> bool
where
    P: FnOnce() -> bool,
    A: FnOnce() -> ArtifactPublicationActor<'a>,
{
    if !artifact_caller_matches(caller, context) || !principal() {
        return false;
    }
    permits_artifact_publication(true, true, actor(), caller.0)
}

/// The publication deadline takes precedence over the capability decision.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires !expired ==> capability.requires(()) && unique_artifact_observation(capability),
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

/// A publication still has time only when the clock is strictly before its deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires order is Less ==> capability.requires(()) && unique_artifact_observation(capability),
    ensures artifact_publication_deadline_result(order, capability, result)
))]
pub fn check_artifact_publication_deadline<E, C: FnOnce() -> Result<(), E>>(
    order: Ordering,
    capability: C,
) -> Result<(), ArtifactAuthorityError<E>> {
    check_artifact_publication_window(!matches!(order, Ordering::Less), capability)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_publication_fence_result(observed, authorized, result)))]
pub fn artifact_publication_fence_matches(
    observed: (&str, &str, u64),
    authorized: (&str, &str, u64),
) -> bool {
    observed.0 == authorized.0 && observed.1 == authorized.1 && observed.2 == authorized.2
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ArtifactScopeView<'a> {
    pub sandbox: &'a str,
    pub agent: Option<&'a str>,
    pub owner: (bool, &'a str),
    pub independently_isolated: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_publication_scope_result(observed, authorized, result)))]
pub fn artifact_publication_scope_matches(
    observed: ArtifactScopeView<'_>,
    authorized: ArtifactScopeView<'_>,
) -> bool {
    observed.sandbox == authorized.sandbox
        && crate::rules::option_text_equal(observed.agent, authorized.agent)
        && observed.owner.0 == authorized.owner.0
        && observed.owner.1 == authorized.owner.1
        && observed.independently_isolated == authorized.independently_isolated
}

/// Check the fence, retained binding and full scope in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        same_fence ==> binding.requires(()) && unique_artifact_observation(binding),
        same_fence && binding.ensures((), Ok(true))
            ==> scope.requires(()) && unique_artifact_observation(scope),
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
