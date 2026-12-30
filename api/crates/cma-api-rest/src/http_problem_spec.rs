verus! {

pub open spec fn http_problem_rule(problem: HttpProblem, result: HttpProblemMetadata) -> bool {
    let (status, delay, slug, detail, code) = result;
    &&& ((status == 503) <==> (problem is RequestBudgetUnavailable || problem is SandboxBackendUnavailable))
    &&& ((status == 413) <==> problem is RequestTooLarge)
    &&& ((status == 404) <==> problem is NotFound)
    &&& ((status == 405) <==> problem is MethodNotAllowed)
    &&& ((status == 429) <==> delay.is_some())
    &&& (delay.is_none() <==> (problem is RequestBudgetUnavailable || problem is SandboxBackendUnavailable
        || problem is RequestTooLarge || problem is NotFound || problem is MethodNotAllowed))
    &&& match problem {
        HttpProblem::RateLimited { retry_after_seconds } => {
            delay.is_some()
                && delay.unwrap() >= 1
                && delay.unwrap() >= retry_after_seconds
                && (delay.unwrap() == 1 || delay.unwrap() == retry_after_seconds)
        },
        _ => delay.is_some() ==> delay.unwrap() == 1,
    }
    &&& (problem is RateLimited ==> slug == "rate-limited"
        && code == "rate_limited" && detail == "This caller has exhausted the request budget for this route.")
    &&& (problem is BufferedReadCapacityExhausted ==> slug == "buffered-read-capacity-exhausted"
        && code == "buffered_read_capacity_exhausted" && detail == "Shared read capacity is busy. Retry this read after the indicated delay.")
    &&& (problem is RuntimeRequestCapacityExhausted ==> slug == "runtime-request-capacity-exhausted"
        && code == "runtime_request_capacity_exhausted" && detail == "Runtime request capacity is busy. Retry after the indicated delay.")
    &&& (problem is RuntimeStreamCapacityExhausted ==> slug == "runtime-stream-capacity-exhausted"
        && code == "runtime_stream_capacity_exhausted" && detail == "Runtime stream capacity is busy. Existing work continues.")
    &&& (problem is RelayObserverCapacityExhausted ==> slug == "relay-observer-capacity-exhausted"
        && code == "relay_observer_capacity_exhausted" && detail == "Observation relay capacity is busy. Reconnect with the durable cursor.")
    &&& (problem is RelayCapacityExhausted ==> slug == "relay-capacity-exhausted"
        && code == "relay_capacity_exhausted" && detail == "Agent relay capacity is busy. Retry the original operation after the indicated delay.")
    &&& (problem is PublicStreamCapacityExhausted ==> slug == "public-stream-capacity-exhausted"
        && code == "public_stream_capacity_exhausted" && detail == "Public observation capacity is busy. Retry with the original request key or cursor.")
    &&& (problem is RequestBudgetUnavailable ==> slug == "request-budget-unavailable"
        && code == "request_budget_unavailable" && detail == "Request capacity is temporarily unavailable.")
    &&& (problem is SandboxBackendUnavailable ==> slug == "sandbox-backend-unavailable"
        && code == "sandbox_backend_unavailable" && detail == "Sandbox execution is unavailable in this deployment.")
    &&& (problem is RequestTooLarge ==> slug == "request-too-large"
        && code == "request_too_large" && detail == "The request body exceeds what this service accepts.")
    &&& (problem is NotFound ==> slug == "not-found"
        && code == "not_found" && detail == "No REST route matches this request path.")
    &&& (problem is MethodNotAllowed ==> slug == "method-not-allowed"
        && code == "method_not_allowed" && detail == "This REST route does not accept the request method.")
}

}
