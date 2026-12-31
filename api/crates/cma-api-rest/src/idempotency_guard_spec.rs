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

pub open spec fn decoded_body_rule<T, E>(
    decoded: &Result<T, E>, result: Option<&T>,
) -> bool {
    &&& (result.is_some() <==> decoded.is_ok())
    &&& (if let Ok(body) = decoded { result == Some(body) } else { true })
}

pub open spec fn capture_creation_digest_rule(path: &str, backend_present: bool, result: bool) -> bool {
    result <==> backend_present
        && set!["/api/v1/sandboxes"@, "/api/v1/agents"@].contains(path@)
}

pub open spec fn json_media_type_rule(
    major: &str, subtype: &str, suffix: Option<&str>, result: bool,
) -> bool {
    &&& (result ==> major@ == "application"@)
    &&& (major@ == "application"@ ==> (result <==>
        subtype@ == "json"@ || (suffix.is_some() && suffix.unwrap()@ == "json"@)))
}

pub open spec fn covered_key_request_rule(
    covered: bool, method: &str, path: &str, query_present: bool, backend_present: bool,
    result: bool,
) -> bool {
    !result <==> covered && (!backend_present || query_present || method@ != "POST"@
        || !set!["/api/v1/sandboxes"@, "/api/v1/agents"@].contains(path@))
}

}
