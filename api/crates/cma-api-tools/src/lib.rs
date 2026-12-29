//! Agent Manager's MCP capability routes, A2A discovery, and PTY refusal.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod a2a;
pub mod mcp;
#[doc(hidden)]
pub mod request_rules;

#[cfg(test)]
#[path = "../tests/support/problem_renderer.rs"]
mod test_problems;
#[cfg(test)]
mod test_support;

/// Render problem details through the public interface's existing HTTP policy.
#[derive(Clone, Copy)]
pub struct ProblemRenderer {
    pub document: fn(axum::http::StatusCode, &str, &str, &str) -> serde_json::Value,
    pub response: fn(axum::http::StatusCode, serde_json::Value) -> axum::response::Response,
}
