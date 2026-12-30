verus! {

pub open spec fn allocation_refusal(code: u16, reason: &str) -> bool {
    (code == 400 && reason@ == "BadRequest"@)
        || (code == 401 && reason@ == "Unauthorized"@)
        || (code == 403 && reason@ == "Forbidden"@)
        || (code == 404 && reason@ == "NotFound"@)
        || (code == 405 && reason@ == "MethodNotAllowed"@)
        || (code == 409 && reason@ == "AlreadyExists"@)
        || (code == 422 && reason@ == "Invalid"@)
        || (code == 429 && reason@ == "TooManyRequests"@)
}

pub open spec fn create_disposition_rule(
    policy: CreatePolicy,
    evidence: CreateEvidence,
    result: CreateDisposition,
) -> bool {
    let definitive_http_refusal = match evidence {
        CreateEvidence::Status { code, reason } => match policy {
            CreatePolicy::Pool => 400 <= code < 500 && code != 408,
            CreatePolicy::Allocation => allocation_refusal(code, reason),
        },
        _ => false,
    };
    let proved_unsent = evidence is FailedConnect || evidence is FailedBeforeDispatch;
    match result {
        CreateDisposition::Applied => evidence is Applied,
        CreateDisposition::Refused => definitive_http_refusal,
        CreateDisposition::NotSent => proved_unsent,
        CreateDisposition::Unanswered =>
            !(evidence is Applied || proved_unsent || definitive_http_refusal),
    }
}

pub open spec fn allocation_create_action_rule(
    disposition: CreateDisposition,
    attempt: u8,
    limit: u8,
    result: AllocationCreateAction,
) -> bool {
    let can_repeat = disposition is NotSent && 1 <= attempt < limit;
    match result {
        AllocationCreateAction::Repeat { next_attempt } =>
            can_repeat && next_attempt as int == attempt as int + 1,
        AllocationCreateAction::Keep => disposition is Unanswered,
        AllocationCreateAction::Settle => !(can_repeat || disposition is Unanswered),
    }
}

}
