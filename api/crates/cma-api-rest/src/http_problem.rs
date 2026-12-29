//! HTTP-level refusals before a resource operation starts.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("http_problem_spec.rs");

/// HTTP-level failures raised before a core operation begins.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpProblem {
    RequestBudgetUnavailable,
    RequestTooLarge,
    RateLimited { retry_after_seconds: u64 },
    PublicStreamCapacityExhausted,
    RuntimeRequestCapacityExhausted,
    RuntimeStreamCapacityExhausted,
    SandboxBackendUnavailable,
    RelayObserverCapacityExhausted,
    RelayCapacityExhausted,
    BufferedReadCapacityExhausted,
    NotFound,
    MethodNotAllowed,
}

/// Status code, Retry-After seconds, problem slug, detail, and code.
pub type HttpProblemMetadata = (u16, Option<u64>, &'static str, &'static str, &'static str);

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl HttpProblem {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures http_problem_rule(self, result)))]
    pub fn metadata(self) -> HttpProblemMetadata {
        match self {
            Self::RateLimited { retry_after_seconds } => (
                429,
                Some(if retry_after_seconds == 0 { 1 } else { retry_after_seconds }),
                "rate-limited",
                "This caller has exhausted the request budget for this route.",
                "rate_limited",
            ),
            Self::BufferedReadCapacityExhausted => (
                429,
                Some(1),
                "buffered-read-capacity-exhausted",
                "Shared read capacity is busy. Retry this read after the indicated delay.",
                "buffered_read_capacity_exhausted",
            ),
            Self::RuntimeRequestCapacityExhausted => (
                429,
                Some(1),
                "runtime-request-capacity-exhausted",
                "Runtime request capacity is busy. Retry after the indicated delay.",
                "runtime_request_capacity_exhausted",
            ),
            Self::RuntimeStreamCapacityExhausted => (
                429,
                Some(1),
                "runtime-stream-capacity-exhausted",
                "Runtime stream capacity is busy. Existing work continues.",
                "runtime_stream_capacity_exhausted",
            ),
            Self::RelayObserverCapacityExhausted => (
                429,
                Some(1),
                "relay-observer-capacity-exhausted",
                "Observation relay capacity is busy. Reconnect with the durable cursor.",
                "relay_observer_capacity_exhausted",
            ),
            Self::RelayCapacityExhausted => (
                429,
                Some(1),
                "relay-capacity-exhausted",
                "Agent relay capacity is busy. Retry the original operation after the indicated delay.",
                "relay_capacity_exhausted",
            ),
            Self::PublicStreamCapacityExhausted => (
                429,
                Some(1),
                "public-stream-capacity-exhausted",
                "Public observation capacity is busy. Retry with the original request key or cursor.",
                "public_stream_capacity_exhausted",
            ),
            Self::RequestBudgetUnavailable => (
                503,
                None,
                "request-budget-unavailable",
                "Request capacity is temporarily unavailable.",
                "request_budget_unavailable",
            ),
            Self::SandboxBackendUnavailable => (
                503,
                None,
                "sandbox-backend-unavailable",
                "Sandbox execution is unavailable in this deployment.",
                "sandbox_backend_unavailable",
            ),
            Self::RequestTooLarge => (
                413,
                None,
                "request-too-large",
                "The request body exceeds what this service accepts.",
                "request_too_large",
            ),
            Self::NotFound => (
                404,
                None,
                "not-found",
                "No REST route matches this request path.",
                "not_found",
            ),
            Self::MethodNotAllowed => (
                405,
                None,
                "method-not-allowed",
                "This REST route does not accept the request method.",
                "method_not_allowed",
            ),
        }
    }
}

#[cfg(not(any(test, verus_keep_ghost)))]
impl axum::response::IntoResponse for HttpProblem {
    // formal: core — Render the metadata for the selected HTTP refusal. | http_problem::HttpProblem::metadata
    fn into_response(self) -> axum::response::Response {
        crate::rest::http_problem_response(self, |_| {})
    }
}
