//! Documented MCP endpoint, explicitly unavailable until its protocol is implemented.

pub(crate) mod agent_access;
pub use agent_access::agent_access_router;
pub use agent_access::agent_delivery_tools_router;
pub use agent_access::agent_tools_router;
pub use agent_access::{agent_platform_tools_router, ComputerRecoveryTools};

use axum::{extract::State, response::Response, routing::post, Router};

use crate::{request_rules::UnavailableInterface, unavailable_interface_response, ProblemRenderer};

#[derive(Debug, Default)]
pub struct McpInterface;

// formal: no decision — Mount the documented POST handler with the supplied problem renderer.
pub fn router(problems: ProblemRenderer) -> Router {
    Router::new()
        .route("/api/v1/mcp", post(not_available))
        .with_state(problems)
}

// formal: no decision — Render the fixed MCP refusal.
async fn not_available(State(problems): State<ProblemRenderer>) -> Response {
    unavailable_interface_response(problems, UnavailableInterface::Mcp)
}
