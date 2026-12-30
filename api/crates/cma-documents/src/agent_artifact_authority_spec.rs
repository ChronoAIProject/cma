verus! {

pub open spec fn artifact_authority_context_result(
    caller_matches: bool,
    valid_principal: bool,
    actor: &ResourceActor,
    caller: &SubjectId,
    result: bool,
) -> bool {
    let direct_subject = match actor {
        ResourceActor::Human { subject } => Some(subject.0@),
        ResourceActor::Api { subject, delegation_id } => {
            if delegation_id is None { Some(subject.0@) } else { None }
        },
        _ => None,
    };
    result <==> caller_matches && valid_principal && direct_subject == Some(caller.0@)
}

pub open spec fn publication_observation<E>(
    observed: Result<bool, E>,
    outcome: Result<(), ArtifactAuthorityError<E>>,
) -> bool {
    match observed {
        Ok(matches) => outcome == if matches { Ok(()) } else { Err(ArtifactAuthorityError::Rejected) },
        Err(error) => outcome == Err(ArtifactAuthorityError::Observation(error)),
    }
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
        exists|observed: Result<(), E>| capability.ensures((), observed)
            && publication_observation(
                match observed { Ok(()) => Ok(true), Err(error) => Err(error) },
                outcome,
            )
    }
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
        exists|observed: Result<bool, E>| binding.ensures((), observed)
            && if observed == Ok(true) {
                exists|current: Result<bool, E>| scope.ensures((), current)
                    && publication_observation(current, outcome)
            } else {
                publication_observation(observed, outcome)
            }
    }
}

}
