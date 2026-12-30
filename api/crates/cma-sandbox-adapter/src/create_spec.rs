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
    match result {
        CreateDisposition::Applied => evidence is Applied,
        CreateDisposition::Refused => definitive_http_refusal,
        CreateDisposition::NotSent => evidence is FailedConnect,
        CreateDisposition::Unanswered =>
            !(evidence is Applied || evidence is FailedConnect || definitive_http_refusal),
    }
}

}
