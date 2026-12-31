//! The Agent milestone has no terminal capability. Attachment tickets stay unrouted.

use std::sync::Arc;

use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::Response,
    routing::get,
    Router,
};
use layer2_core::{sandbox::AgentReadService, AgentId};

use crate::request_rules::{terminal_outcome, TerminalUnsupported};

use cma_api_rest::{
    conversation::read_failure,
    rest::{problem_document, problem_response, ProblemDocument},
    AuthenticatedCaller,
};

// formal: no decision — Install the fixed terminal route and pass the supplied read service as state.
pub fn router(reads: Arc<AgentReadService>) -> Router {
    Router::new()
        .route("/api/v1/agents/{id}/terminal", get(terminal))
        .with_state(reads)
}

#[utoipa::path(get, path = "/api/v1/agents/{id}/terminal", tag = "agents",
    params(("id" = String, Path)), responses((status = 501, body = ProblemDocument),
    (status = 404, body = ProblemDocument)))]
// formal: blocked — AgentReadService's async store call and HTTP rendering use the result of request_rules::terminal_outcome.
async fn terminal(
    State(reads): State<Arc<AgentReadService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
) -> Response {
    let read = reads.read(&caller, &AgentId(id)).await;
    let TerminalUnsupported = match terminal_outcome(read) {
        Ok(unsupported) => unsupported,
        Err(error) => return read_failure(error, "agent_not_found"),
    };
    let mut body = problem_document(
        StatusCode::NOT_IMPLEMENTED,
        "capability-unsupported",
        "Agent terminal attachment is unavailable in this milestone.",
        "capability_unsupported",
    );
    body["capability"] = "terminal".into();
    problem_response(StatusCode::NOT_IMPLEMENTED, body)
}

/// OpenAPI contract for the terminal capability refusal.
// formal: no decision — Return the Utoipa document generated for the terminal handler.
pub fn document() -> utoipa::openapi::OpenApi {
    use utoipa::OpenApi as _;

    #[derive(utoipa::OpenApi)]
    #[openapi(paths(terminal))]
    struct TerminalDoc;

    TerminalDoc::openapi()
}
