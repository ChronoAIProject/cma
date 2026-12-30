//! Documented MCP endpoint, explicitly unavailable until its protocol is implemented.

pub(crate) mod agent_access;
pub use agent_access::agent_access_router;
pub use agent_access::agent_delivery_tools_router;
pub use agent_access::agent_tools_router;
pub use agent_access::{agent_platform_tools_router, ComputerRecoveryTools};

use axum::{
    extract::State,
    http::{header, HeaderValue, StatusCode},
    response::Response,
    routing::post,
    Router,
};

use crate::ProblemRenderer;

#[derive(Debug, Default)]
pub struct McpInterface;

pub fn router(problems: ProblemRenderer) -> Router {
    Router::new()
        .route("/api/v1/mcp", post(not_available))
        .with_state(problems)
}

async fn not_available(State(problems): State<ProblemRenderer>) -> Response {
    let status = StatusCode::NOT_IMPLEMENTED;
    let mut body = (problems.document)(
        status,
        "interface-not-available",
        "The mcp interface is not yet available.",
        "interface_not_available",
    );
    body["interface"] = "mcp".into();
    let mut response = (problems.response)(status, body);
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}
