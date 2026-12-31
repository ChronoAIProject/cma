//! Selection of composed operations for the focused Agent Manager contract.

use serde_json::Value;
use utoipa::openapi::OpenApi;

// formal: no decision — Return the resource and protocol declarations in their original order.
pub fn focused_operations(
    control_receipt: &'static str,
) -> [(&'static str, &'static [&'static str]); 99] {
    [
        ("/api/v1/usage/metrics/reports", &["post"]),
        ("/api/v1/usage/metrics/reports/{report}", &["get"]),
        ("/api/v1/usage/metrics/reports/{report}/sandboxes", &["get"]),
        (
            "/api/v1/usage/metrics/reports/{report}/sandboxes/{sandbox}",
            &["get"],
        ),
        ("/api/v1/usage/metrics/reports/{report}/series", &["get"]),
        ("/api/v1/admin/usage/metrics/reports", &["post"]),
        ("/api/v1/admin/usage/metrics/options", &["post"]),
        (
            "/api/v1/admin/usage/metrics/reports/{report}/owner-allocations",
            &["get"],
        ),
        ("/api/v1/admin/usage/metrics/reports/{report}", &["get"]),
        (
            "/api/v1/admin/usage/metrics/reports/{report}/sandboxes",
            &["get"],
        ),
        (
            "/api/v1/admin/usage/metrics/reports/{report}/sandboxes/{sandbox}",
            &["get"],
        ),
        (
            "/api/v1/admin/usage/metrics/reports/{report}/series",
            &["get"],
        ),
        (
            "/api/v1/admin/usage/metrics/reports/{report}/owners",
            &["get"],
        ),
        ("/api/v1/usage", &["get"]),
        ("/api/v1/usage/sandboxes", &["get"]),
        ("/api/v1/usage/sandboxes/{id}", &["get"]),
        ("/api/v1/usage/sandboxes/{id}/events", &["get"]),
        ("/api/v1/admin/usage", &["get"]),
        ("/api/v1/admin/usage/sandboxes", &["get"]),
        ("/api/v1/documents", &["get", "post"]),
        ("/api/v1/documents/quota", &["get"]),
        ("/api/v1/documents/{id}", &["get", "patch"]),
        ("/api/v1/documents/{id}/source", &["get"]),
        ("/api/v1/documents/{id}/revisions", &["get"]),
        ("/api/v1/documents/{id}/shares", &["get"]),
        ("/api/v1/documents/{id}/share-recipients", &["get"]),
        (
            "/api/v1/documents/{id}/shares/{subject}",
            &["put", "delete"],
        ),
        ("/api/v1/documents/{id}/share-links", &["get", "post"]),
        ("/api/v1/documents/{id}/share-links/{link_id}", &["delete"]),
        ("/api/v1/documents/{id}/comments", &["get", "post"]),
        ("/api/v1/documents/{id}/comments/{comment_id}", &["delete"]),
        ("/api/v1/agents", &["get", "post"]),
        ("/api/v1/desktop-capability", &["get"]),
        ("/api/v1/agents/{id}", &["get", "delete"]),
        ("/api/v1/agents/{id}/recover-worktree", &["post"]),
        ("/api/v1/agents/{id}/desktop", &["get"]),
        ("/api/v1/agents/{id}/desktop/ws", &["get"]),
        ("/api/v1/agent-lifecycle/{id}", &["get"]),
        ("/api/v1/agent-lifecycle/{id}/cancel", &["post"]),
        ("/api/v1/agents/{id}/transcript", &["get"]),
        ("/api/v1/agents/{id}/usage", &["get"]),
        ("/api/v1/agents/{id}/provider-associations", &["get"]),
        ("/api/v1/agents/{id}/models", &["get"]),
        ("/api/v1/agents/{id}/preferences", &["get", "patch"]),
        ("/api/v1/agents/{id}/settings", &["get", "patch"]),
        ("/api/v1/agents/{id}/message-feedback", &["get"]),
        ("/api/v1/agents/{id}/suggestions", &["get"]),
        (
            "/api/v1/agents/{id}/messages/{message_id}/feedback",
            &["get", "put"],
        ),
        (
            "/api/v1/agents/{id}/messages/{message_id}/feedback/reasons",
            &["put"],
        ),
        ("/api/v1/agents/{id}/attachments", &["post"]),
        ("/api/v1/agents/{id}/share-links", &["get", "post"]),
        ("/api/v1/agents/{id}/share-links/{share_id}", &["delete"]),
        ("/api/v1/agents/{id}/share-recipients", &["get"]),
        ("/api/v1/agents/{id}/original-request", &["get"]),
        ("/api/v1/agents/{id}/reply-preview", &["get"]),
        ("/api/v1/agent-share-links/{share_id}/redeem", &["post"]),
        ("/api/v1/agents/{id}/files", &["post", "delete"]),
        ("/api/v1/agents/{id}/files/rename", &["post"]),
        ("/api/v1/agents/{id}/files/tree", &["get"]),
        ("/api/v1/agents/{id}/files/content", &["get"]),
        ("/api/v1/agents/{id}/files/download", &["get"]),
        ("/api/v1/agents/{id}/artifacts", &["get"]),
        ("/api/v1/agents/{id}/deliverable-references", &["post"]),
        (
            "/api/v1/agents/{id}/answers/{answer_id}/deliverables",
            &["get"],
        ),
        (
            "/api/v1/agents/{id}/answers/{answer_id}/deliverables/{delivery_id}",
            &["get"],
        ),
        (
            "/api/v1/agents/{id}/answers/{answer_id}/deliverables/{delivery_id}/download",
            &["get"],
        ),
        ("/api/v1/agents/{id}/artifacts/{artifact_id}", &["get"]),
        (
            "/api/v1/agents/{id}/artifacts/{artifact_id}/download",
            &["get"],
        ),
        ("/api/v1/agents/{id}/service-access", &["put"]),
        ("/api/v1/agents/{id}/access-requests", &["get"]),
        (
            "/api/v1/agents/{id}/access-requests/{request_id}/approve",
            &["post"],
        ),
        (
            "/api/v1/agents/{id}/access-requests/{request_id}/deny",
            &["post"],
        ),
        ("/api/v1/sandboxes", &["get"]),
        ("/api/v1/sandboxes/{id}", &["get", "delete"]),
        ("/api/v1/sandboxes/{id}/pause", &["post"]),
        ("/api/v1/sandboxes/{id}/revive", &["post"]),
        ("/api/v1/sandboxes/{id}/runtime-update", &["post"]),
        ("/api/v1/sandboxes/{id}/events", &["get"]),
        ("/api/v1/sandboxes/{id}/workspaces", &["get"]),
        ("/api/v1/workspaces/{id}", &["get"]),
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
    ]
}

/// Serve the focused view of the supplied resource and protocol schemas.
// formal: core — Serialize the full document and delegate projection with the declared operation list. | request_rules::selected_path
pub fn focused_document(full: OpenApi, control_receipt: &'static str) -> Value {
    let full = serde_json::to_value(full).expect("public OpenAPI serializes");
    super::project_agent_manager(full, &focused_operations(control_receipt))
}
