verus! {

pub open spec fn acquired_claim_rule<S, C, R>(
    guard: &IdempotencyGuard<S, C, R>, result: Option<&C>,
) -> bool {
    &&& (result.is_some() <==> guard is Acquired)
    &&& (if let IdempotencyGuard::Acquired { claim, .. } = guard {
        result == Some(claim)
    } else {
        true
    })
}

pub open spec fn completion_target_rule<S, C, R>(
    guard: IdempotencyGuard<S, C, R>, result: Option<(S, C)>,
) -> bool {
    &&& (result.is_some() <==> guard is Acquired)
    &&& (if let IdempotencyGuard::Acquired { store, claim, .. } = guard {
        result == Some((store, claim))
    } else {
        true
    })
}

pub open spec fn legacy_guard_rule<S, C, R>(
    guard: IdempotencyGuard<S, C, R>,
    result: Result<IdempotencyGuard<S, C, R>, IdempotencyProblem>,
) -> bool {
    &&& (result.is_err() <==> guard is Fenced)
    &&& (if let IdempotencyGuard::Fenced(refusal) = guard {
        result == Err(refusal)
    } else {
        true
    })
    &&& (result.is_ok() ==> result == Ok(guard))
}

pub open spec fn fresh_guard_rule<S, C, R>(
    observed: Result<IdempotencyGuard<S, C, R>, R>,
    result: Result<IdempotencyGuard<S, C, R>, R>,
) -> bool {
    let replayed = match observed {
        Ok(IdempotencyGuard::Replay(response)) => Some(response),
        _ => None,
    };
    &&& (result.is_ok() <==> observed.is_ok() && replayed.is_none())
    &&& (result.is_ok() ==> result == observed)
    &&& (observed.is_err() ==> result == observed)
    &&& (if let Some(response) = replayed {
        result == Err(response)
    } else {
        true
    })
}

}
