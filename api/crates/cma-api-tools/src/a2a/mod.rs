//! Public provider discovery; the A2A message protocol remains unavailable.

use axum::{
    extract::State,
    http::header,
    response::Response,
    routing::{any, get},
    Json, Router,
};

use crate::{
    request_rules::{agent_card_plan, public_base_end, UnavailableInterface},
    unavailable_interface_response, ProblemRenderer,
};

#[derive(Debug, Default)]
pub struct A2aInterface;

// formal: core — Normalize the supplied public base at public_base_end, then mount the fixed Axum routes. | request_rules::public_base_end
pub fn router(public_base: &str, problems: ProblemRenderer) -> Router {
    // Removing only ASCII slash bytes preserves a UTF-8 boundary.
    let end = public_base_end(public_base.as_bytes());
    Router::new()
        .route("/.well-known/agent-card.json", get(agent_card))
        .route("/api/v1/a2a", any(not_available))
        .with_state((public_base[..end].to_owned(), problems))
}
// formal: core — Axum state supplies the public base. The JSON object and cache header use the supplied card fields. | request_rules::agent_card_plan
async fn agent_card(
    State((public_base, _)): State<(String, ProblemRenderer)>,
) -> impl axum::response::IntoResponse {
    let card = agent_card_plan(&public_base, env!("CARGO_PKG_VERSION"));
    (
        [(header::CACHE_CONTROL, card.cache_control)],
        Json(serde_json::json!({
            "name": card.name,
            "version": card.version,
            "url": card.url,
            "capabilities": {
                "streaming": card.streaming, "activity_items": card.activity_items, "client_tools": card.client_tools,
                "cancel": card.cancel, "rich_input": card.rich_input
            },
            "provider_contract": {
                "binding": card.binding,
                "conversation": card.conversation,
                "responses": card.responses
            },
            "authentication": { "schemes": [card.scheme] }
        })),
    )
}

// formal: no decision — Render the fixed A2A refusal.
async fn not_available(State((_, problems)): State<(String, ProblemRenderer)>) -> Response {
    unavailable_interface_response(problems, UnavailableInterface::A2a)
}
