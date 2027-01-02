use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};

pub fn identity_failure() -> Response {
    identity_failure_after(3)
}

pub(in crate::auth) fn identity_failure_after(seconds: u64) -> Response {
    let mut response = (
        StatusCode::SERVICE_UNAVAILABLE,
        [
            (axum::http::header::CONTENT_TYPE, "application/problem+json"),
            (axum::http::header::RETRY_AFTER, "3"),
            (axum::http::header::CACHE_CONTROL, "no-store"),
        ],
        Json(serde_json::json!({
            "type": "https://spec.chrono-ai.fun/cma/1.0/problems/identity-unavailable",
            "title": "Identity service temporarily unavailable",
            "status": 503,
            "detail": "The identity service is temporarily unavailable. Please retry shortly.",
            "code": "identity_unavailable",
            "retryable": true,
        })),
    )
        .into_response();
    response.headers_mut().insert(
        axum::http::header::RETRY_AFTER,
        seconds.max(1).to_string().parse().expect("integer header"),
    );
    response
}

pub fn store_failure() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(serde_json::json!({
            "type": "https://spec.chrono-ai.fun/cma/1.0/problems/store-failed",
            "title": "store failed",
            "status": 503,
            "detail": "Authentication authority is temporarily unavailable.",
            "code": "store_failed",
            // Invalid provider evidence also reaches this response. A 503 alone
            // must not authorize automatic browser identity retries.
            "retryable": false,
        })),
    )
        .into_response()
}
