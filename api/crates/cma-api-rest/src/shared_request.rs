use axum::{http::StatusCode, response::Response};

/// Return whether the caller requested a specific Prefer token.
// formal: core — Decode each ASCII field from HeaderMap and test complete tokens. | preference::prefer_field_matches
pub fn request_preferences(headers: &axum::http::HeaderMap, requested: &str) -> bool {
    for value in headers.get_all("prefer").iter() {
        if let Ok(field) = value.to_str() {
            if crate::prefer_field_matches(field.as_bytes(), requested.as_bytes()) {
                return true;
            }
        }
    }
    false
}

/// Return whether the caller requested retained tool exit codes.
// formal: core — Supply the fixed public token. | preference::prefer_field_matches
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
