//! Admission and revalidation for live Agent artifact publication.

use std::cmp::Ordering;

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

/// Match the subject and the complete ordered capability sets of the two callers.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_caller_match_result(caller, context, result)))]
pub(crate) fn artifact_caller_matches(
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
        artifact_caller_match_result(caller, context, true) ==> principal.requires(()),
        actor.requires(()),
    ensures artifact_publication_caller_result(caller, context, principal, actor, result)
))]
pub(crate) fn check_artifact_publication_caller<'a, P, A>(
    caller: (&str, &[isize]),
    context: (&str, &[isize]),
    principal: P,
    actor: A,
) -> bool
where
    P: FnOnce() -> bool,
    A: FnOnce() -> ArtifactPublicationActor<'a>,
{
    let same_caller = artifact_caller_matches(caller, context);
    let valid_principal = same_caller && principal();
    let observed_actor = actor();
    permits_artifact_publication(same_caller, valid_principal, observed_actor, caller.0)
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

/// A publication still has time only when the clock is strictly before its deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires order is Less ==> capability.requires(()),
    ensures artifact_publication_deadline_result(order, capability, result)
))]
pub(crate) fn check_artifact_publication_deadline<E, C: FnOnce() -> Result<(), E>>(
    order: Ordering,
    capability: C,
) -> Result<(), ArtifactAuthorityError<E>> {
    check_artifact_publication_window(!matches!(order, Ordering::Less), capability)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_publication_fence_result(observed, authorized, result)))]
pub(crate) fn artifact_publication_fence_matches(
    observed: (&str, &str, u64),
    authorized: (&str, &str, u64),
) -> bool {
    observed.0 == authorized.0 && observed.1 == authorized.1 && observed.2 == authorized.2
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub(crate) struct ArtifactScopeView<'a> {
    pub(crate) sandbox: &'a str,
    pub(crate) agent: Option<&'a str>,
    pub(crate) owner: (bool, &'a str),
    pub(crate) independently_isolated: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_publication_scope_result(observed, authorized, result)))]
pub(crate) fn artifact_publication_scope_matches(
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artifact_publication_requires_time_strictly_before_its_deadline() {
        assert_eq!(
            check_artifact_publication_deadline(Ordering::Less, || Err(7u8)),
            Err(ArtifactAuthorityError::Observation(7))
        );
        assert_eq!(
            check_artifact_publication_deadline::<u8, _>(Ordering::Less, || Ok(())),
            Ok(())
        );
        for order in [Ordering::Equal, Ordering::Greater] {
            assert_eq!(
                check_artifact_publication_deadline::<u8, _>(order, || {
                    panic!("capability must not be read after the window closes")
                }),
                Err(ArtifactAuthorityError::Rejected)
            );
        }
    }

    #[test]
    fn artifact_publication_compares_all_observed_fence_fields() {
        let fence = ("sandbox", "creation", 5);
        assert!(artifact_publication_fence_matches(fence, fence));
        for changed in [
            ("other", "creation", 5),
            ("sandbox", "recreated", 5),
            ("sandbox", "creation", 6),
        ] {
            assert!(!artifact_publication_fence_matches(changed, fence));
        }
    }

    #[test]
    fn artifact_publication_compares_all_observed_scope_fields() {
        let scope = ArtifactScopeView {
            sandbox: "sandbox",
            agent: Some("agent"),
            owner: (false, "owner"),
            independently_isolated: true,
        };
        assert!(artifact_publication_scope_matches(scope, scope));
        for changed in [
            ArtifactScopeView { sandbox: "other", ..scope },
            ArtifactScopeView { agent: None, ..scope },
            ArtifactScopeView { agent: Some("other"), ..scope },
            ArtifactScopeView { owner: (true, "owner"), ..scope },
            ArtifactScopeView { owner: (false, "other"), ..scope },
            ArtifactScopeView { independently_isolated: false, ..scope },
        ] {
            assert!(!artifact_publication_scope_matches(changed, scope));
        }
    }
}
