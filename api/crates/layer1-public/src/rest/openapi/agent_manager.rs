//! Selection of composed operations for the focused Agent Manager contract.

use cma_api_rest::rest::openapi::AGENT_MANAGER_RESOURCE_OPERATIONS;
use serde_json::Value;

#[cfg(test)]
use {
    cma_api_rest::rest::openapi::{dependencies, prune_components, HTTP_METHODS as METHODS},
    serde_json::json,
    std::collections::BTreeSet,
};

const PROTOCOL_OPERATIONS: &[(&str, &[&str])] = &[
    ("/api/v2", &["get"]),
    ("/api/v2/agents/{agent_id}/responses", &["post"]),
    ("/api/v2/responses/{response_id}", &["get"]),
    ("/api/v2/responses/{response_id}/cancel", &["post"]),
    ("/api/v2/responses/{response_id}/events", &["get"]),
    ("/api/v2/conversations/{conversation_id}", &["get"]),
    ("/api/v2/conversations/{conversation_id}/items", &["get"]),
    ("/api/v2/agents/{agent_id}/events/head", &["get"]),
    ("/api/v2/agents/{agent_id}/events/snapshot", &["get"]),
    ("/api/v2/agents/{agent_id}/events", &["get"]),
    (
        "/api/v2/agents/{agent_id}/responses/{response_id}/controls",
        &["get", "post"],
    ),
    (crate::responses::v2::CONTROL_RECEIPT_PATH, &["post"]),
    (
        "/api/v2/agents/{agent_id}/responses/{response_id}/interrupt",
        &["post"],
    ),
    ("/api/v2/agents/{agent_id}/queued-inputs", &["get"]),
    ("/api/v2/agents/{agent_id}/command-reviews", &["get"]),
    (
        "/api/v2/agents/{agent_id}/responses/{response_id}/queued-input",
        &["post"],
    ),
    (
        "/api/v2/agents/{agent_id}/responses/{response_id}/send-now",
        &["post"],
    ),
    (
        "/api/v2/agents/{agent_id}/responses/{response_id}/queued-cancellation",
        &["get", "post"],
    ),
    ("/api/v2/commands/{command_id}", &["get"]),
];

// formal: no decision — Return the resource and protocol declarations in their original order.
fn operations() -> impl Iterator<Item = &'static (&'static str, &'static [&'static str])> {
    AGENT_MANAGER_RESOURCE_OPERATIONS
        .iter()
        .chain(PROTOCOL_OPERATIONS)
}

/// Serve the focused view of the same resource and protocol schemas.
pub fn document() -> Value {
    let full = serde_json::to_value(super::document()).expect("public OpenAPI serializes");
    let selected: Vec<_> = operations().copied().collect();
    cma_api_rest::rest::openapi::project_agent_manager(full, &selected)
}

#[cfg(test)]
#[path = "agent_manager_tests.rs"]
mod tests;
