//! Agent Manager's MCP capability routes, A2A discovery, and PTY refusal.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod a2a;
pub mod composition;
pub mod mcp;
pub mod pty;
#[doc(hidden)]
pub mod request_rules;

#[cfg(test)]
mod test_problems;
#[cfg(test)]
mod test_support;

/// Render problem details through the public interface's existing HTTP policy.
#[derive(Clone, Copy)]
pub struct ProblemRenderer {
    pub document: fn(axum::http::StatusCode, &str, &str, &str) -> serde_json::Value,
    pub response: fn(axum::http::StatusCode, serde_json::Value) -> axum::response::Response,
}

// formal: core — The HTTP and JSON libraries render the planned status, problem fields, and cache header. | request_rules::interface_refusal
fn unavailable_interface_response(
    problems: ProblemRenderer,
    interface: request_rules::UnavailableInterface,
) -> axum::response::Response {
    use axum::http::{header, HeaderValue, StatusCode};

    let refusal = request_rules::interface_refusal(interface);
    let status = StatusCode::from_u16(refusal.status).expect("planned HTTP status is valid");
    let mut body = (problems.document)(status, refusal.problem, refusal.detail, refusal.code);
    body["interface"] = refusal.interface.into();
    let mut response = (problems.response)(status, body);
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(refusal.cache_control),
    );
    response
}
