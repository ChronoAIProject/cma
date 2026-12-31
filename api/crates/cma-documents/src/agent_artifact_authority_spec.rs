verus! {

pub(crate) open spec fn artifact_caller_match_result(
    caller: (&str, &[isize]), context: (&str, &[isize]), result: bool,
) -> bool {
    result <==> caller.0@ == context.0@ && caller.1@ == context.1@
}

pub open spec fn artifact_read_caller_result(
    caller: (&str, &[isize]),
    context: (&str, &[isize]),
    result: Result<(), ArtifactAuthorityError<()>>,
) -> bool {
    result == if caller.0@ == context.0@ && caller.1@ == context.1@ {
        Ok(())
    } else {
        Err(ArtifactAuthorityError::Rejected)
    }
}

pub open spec fn artifact_authority_context_result(
    caller_matches: bool,
    valid_principal: bool,
    actor: ArtifactPublicationActor<'_>,
    caller: &str,
    result: bool,
) -> bool {
    let direct_subject = match actor {
        ArtifactPublicationActor::Human(subject)
        | ArtifactPublicationActor::Api { subject, delegated: false } => Some(subject@),
        _ => None,
    };
    result <==> caller_matches && valid_principal && direct_subject == Some(caller@)
}

#[verifier::prophetic]
pub(crate) open spec fn artifact_publication_caller_result<'a, P, A>(
    caller: (&str, &[isize]), context: (&str, &[isize]), principal: P, read_actor: A,
    result: bool,
) -> bool
where
    P: FnOnce() -> bool,
    A: FnOnce() -> ArtifactPublicationActor<'a>,
{
    let same_caller = caller.0@ == context.0@ && caller.1@ == context.1@;
    exists|actor: ArtifactPublicationActor<'a>| #[trigger] read_actor.ensures((), actor) && (
        if same_caller {
            exists|valid: bool| #[trigger] principal.ensures((), valid)
                && artifact_authority_context_result(true, valid, actor, caller.0, result)
        } else {
            !result
        }
    )
}

#[verifier::prophetic]
pub open spec fn artifact_authority_window_result<E, C: FnOnce() -> Result<(), E>>(
    expired: bool,
    capability: C,
    outcome: Result<(), ArtifactAuthorityError<E>>,
) -> bool {
    if expired {
        outcome == Err(ArtifactAuthorityError::Rejected)
    } else {
        exists|observed: Result<(), E>| #[trigger] capability.ensures((), observed)
            && outcome == match observed {
                Ok(()) => Ok(()),
                Err(error) => Err(ArtifactAuthorityError::Observation(error)),
            }
    }
}

#[verifier::prophetic]
pub(crate) open spec fn artifact_publication_deadline_result<E, C: FnOnce() -> Result<(), E>>(
    order: Ordering, capability: C, outcome: Result<(), ArtifactAuthorityError<E>>,
) -> bool {
    artifact_authority_window_result(!(order is Less), capability, outcome)
}

pub(crate) open spec fn artifact_publication_fence_result(
    observed: (&str, &str, u64), authorized: (&str, &str, u64), result: bool,
) -> bool {
    result <==> (observed.0@, observed.1@, observed.2) == (authorized.0@, authorized.1@, authorized.2)
}

pub(crate) open spec fn artifact_publication_scope_result(
    observed: ArtifactScopeView<'_>, authorized: ArtifactScopeView<'_>, result: bool,
) -> bool {
    let original = (authorized.sandbox@, authorized.owner.0, authorized.owner.1@,
        authorized.independently_isolated);
    let current = (observed.sandbox@, observed.owner.0, observed.owner.1@,
        observed.independently_isolated);
    result <==> current == original && crate::rules::option_text_result(observed.agent, authorized.agent, true)
}

#[verifier::prophetic]
pub open spec fn artifact_authority_snapshot_result<E, B, S>(
    same_fence: bool,
    binding: B,
    scope: S,
    outcome: Result<(), ArtifactAuthorityError<E>>,
) -> bool
    where B: FnOnce() -> Result<bool, E>, S: FnOnce() -> Result<bool, E>,
{
    if !same_fence {
        outcome == Err(ArtifactAuthorityError::Rejected)
    } else {
        let matching_binding = binding.ensures((), Ok(true));
        match outcome {
            Ok(()) => matching_binding && scope.ensures((), Ok(true)),
            Err(ArtifactAuthorityError::Rejected) => binding.ensures((), Ok(false))
                || (matching_binding && scope.ensures((), Ok(false))),
            Err(ArtifactAuthorityError::Observation(error)) => binding.ensures((), Err(error))
                || (matching_binding && scope.ensures((), Err(error))),
        }
    }
}

}
