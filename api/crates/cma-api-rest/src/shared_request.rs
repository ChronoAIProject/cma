use axum::{http::StatusCode, response::Response};

/// Return whether the caller requested a specific Prefer token.
// formal: blocked — Match a complete Prefer token across HeaderMap values and library string operations. | request_preferences_match_exact_public_tokens
pub fn request_preferences(headers: &axum::http::HeaderMap, requested: &str) -> bool {
    headers.get_all("prefer").iter().any(|value| {
        value.to_str().is_ok_and(|value| {
            value
                .split(',')
                .any(|token| token.trim().eq_ignore_ascii_case(requested))
        })
    })
}

/// Return whether the caller requested retained tool exit codes.
// formal: blocked — Delegate the fixed tool exit code token to the shared HeaderMap extractor. | request_preferences_match_exact_public_tokens
pub fn tool_exit_codes(headers: &axum::http::HeaderMap) -> bool {
    request_preferences(headers, "cma-tool-exit-codes")
}

/// Project the Responses predecessor mismatch as a problem document.
// formal: no decision — Render the fixed predecessor refusal.
pub fn previous_conflict() -> Response {
    let mut body = crate::rest::problem_document(
        StatusCode::CONFLICT,
        "previous-response-conflict",
        "previous_response_id is not the conversation's latest response.",
        "previous_response_id_conflict",
    );
    body["field"] = "previous_response_id".into();
    crate::rest::problem_response(StatusCode::CONFLICT, body)
}
