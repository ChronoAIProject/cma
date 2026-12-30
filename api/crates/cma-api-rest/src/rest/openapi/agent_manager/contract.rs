//! Selection of composed operations for the focused Agent Manager contract.

use serde_json::Value;
use utoipa::openapi::OpenApi;

use crate::rest::openapi::AGENT_MANAGER_RESOURCE_OPERATIONS;

// formal: no decision — Return the resource and protocol declarations in their original order.
pub fn focused_operations(
    control_receipt: &'static str,
) -> impl Iterator<Item = (&'static str, &'static [&'static str])> {
    let protocol_operations: [(&str, &[&str]); 19] = [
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
        (control_receipt, &["post"]),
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
    AGENT_MANAGER_RESOURCE_OPERATIONS
        .iter()
        .copied()
        .chain(protocol_operations)
}

/// Serve the focused view of the supplied resource and protocol schemas.
pub fn focused_document(full: OpenApi, control_receipt: &'static str) -> Value {
    let full = serde_json::to_value(full).expect("public OpenAPI serializes");
    let selected: Vec<_> = focused_operations(control_receipt).collect();
    super::project_agent_manager(full, &selected)
}
