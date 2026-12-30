//! Stateless Streamable HTTP for bounded Agent consent and document tools.
use std::{sync::Arc, time::Duration};

use axum::{
    body::to_bytes,
    extract::{Request, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use layer2_core::guild_shares::work::{GuildQuestionTool, GuildValuesTool};
use layer2_core::sandbox::agent_access::AgentAccessError;
use layer2_core::sandbox::agent_access_tool::{
    AgentAccessToolAdmission, AgentAccessToolAuthenticator,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::request_rules::{
    accept_headers, authentication_refusal, capability_offset, classify_frame,
    document_request_body_limit, is_document_tool_call, valid_rpc_id, AccessErrorKind, AuthRefusal,
    Frame, HeaderRefusal, RpcId,
};
use crate::ProblemRenderer;

mod catalog;
mod computer_recovery;
mod deliverables;
mod diagnostics;
mod dispatch;
mod documents;
mod guild;
mod guild_values;
mod limits;
mod reply;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) const VERSION: &str = "2025-06-18";
pub(crate) const BODY_LIMIT: usize =
    match document_request_body_limit(layer2_core::document_artifacts::MAX_DOCUMENT_BYTES) {
        Some(limit) => limit,
        None => panic!("MCP document request limit must fit in usize"),
    };
const DEADLINE: Duration = Duration::from_secs(15);

pub use computer_recovery::ComputerRecoveryTools;

struct AccessState {
    problems: ProblemRenderer,
    auth: Arc<dyn AgentAccessToolAuthenticator>,
    admission: Arc<dyn AgentAccessToolAdmission>,
    documents: Option<Arc<layer2_core::document_artifacts::DocumentService>>,
    deliverables: Option<Arc<layer2_core::sandbox::answer_deliverables::AnswerDeliverableService>>,
    public_origin: String,
    computer_recovery: Option<ComputerRecoveryTools>,
    questions: Option<Arc<dyn GuildQuestionTool>>,
    values: Option<Arc<dyn GuildValuesTool>>,
    initialize_result: Value,
    tools_list: Value,
    concurrency: tokio::sync::Semaphore,
    waiters: tokio::sync::Semaphore,
    rate: limits::RateLimit,
}

/// Mount outside human/browser authentication; the Agent bearer is deliberately
/// accepted only by this capability-specific endpoint.
pub fn agent_access_router(
    problems: ProblemRenderer,
    auth: Arc<dyn AgentAccessToolAuthenticator>,
    admission: Arc<dyn AgentAccessToolAdmission>,
) -> Router {
    agent_tools_router(problems, auth, admission, None, "")
}

/// Runtime authority is confined to consent proposals and private documents
/// authored by this exact Agent. It never conveys owner/share administration.
pub fn agent_tools_router(
    problems: ProblemRenderer,
    auth: Arc<dyn AgentAccessToolAuthenticator>,
    admission: Arc<dyn AgentAccessToolAdmission>,
    documents: Option<Arc<layer2_core::document_artifacts::DocumentService>>,
    public_origin: &str,
) -> Router {
    agent_delivery_tools_router(problems, auth, admission, documents, None, public_origin)
}

pub fn agent_delivery_tools_router(
    problems: ProblemRenderer,
    auth: Arc<dyn AgentAccessToolAuthenticator>,
    admission: Arc<dyn AgentAccessToolAdmission>,
    documents: Option<Arc<layer2_core::document_artifacts::DocumentService>>,
    deliverables: Option<Arc<layer2_core::sandbox::answer_deliverables::AnswerDeliverableService>>,
    public_origin: &str,
) -> Router {
    agent_platform_tools_router(
        problems,
        auth,
        admission,
        documents,
        deliverables,
        public_origin,
        None,
        None,
        None,
    )
}

pub fn agent_platform_tools_router(
    problems: ProblemRenderer,
    auth: Arc<dyn AgentAccessToolAuthenticator>,
    admission: Arc<dyn AgentAccessToolAdmission>,
    documents: Option<Arc<layer2_core::document_artifacts::DocumentService>>,
    deliverables: Option<Arc<layer2_core::sandbox::answer_deliverables::AnswerDeliverableService>>,
    public_origin: &str,
    computer_recovery: Option<ComputerRecoveryTools>,
    questions: Option<Arc<dyn GuildQuestionTool>>,
    values: Option<Arc<dyn GuildValuesTool>>,
) -> Router {
    let initialize_result = dispatch::initialize_result(documents.is_some());
    let tools_list = dispatch::tools_list(
        documents.is_some(),
        deliverables.is_some(),
        computer_recovery.is_some(),
        admission.supports_catalog_lookup(),
        questions.is_some(),
        values.is_some(),
    );
    Router::new()
        .route("/api/v1/agent-tools", post(invoke))
        .layer(axum::middleware::from_fn(headers))
        .with_state(Arc::new(AccessState {
            problems,
            auth,
            admission,
            documents,
            deliverables,
            computer_recovery,
            questions,
            values,
            public_origin: public_origin.trim_end_matches('/').to_owned(),
            initialize_result,
            tools_list,
            concurrency: tokio::sync::Semaphore::new(32),
            waiters: tokio::sync::Semaphore::new(128),
            rate: limits::RateLimit::default(),
        }))
}

async fn headers(request: Request, next: axum::middleware::Next) -> Response {
    let mut response = next.run(request).await;
    diagnostics::observe(&mut response);
    for (name, value) in [
        (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        (
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ),
        (
            axum::http::HeaderName::from_static("mcp-protocol-version"),
            HeaderValue::from_static(VERSION),
        ),
    ] {
        response.headers_mut().insert(name, value);
    }
    response
}

async fn invoke(State(state): State<Arc<AccessState>>, request: Request) -> Response {
    let deadline = tokio::time::Instant::now() + DEADLINE;
    let Ok(waiter) = state.waiters.try_acquire() else {
        return busy();
    };
    // Queue before reading any body. Keep the original processing and memory bounds.
    let Ok(Ok(_permit)) =
        tokio::time::timeout(Duration::from_secs(2), state.concurrency.acquire()).await
    else {
        return busy();
    };
    drop(waiter);
    match tokio::time::timeout_at(deadline, Box::pin(accept(&state, request))).await {
        Ok(response) => response,
        Err(_) => diagnostics::unavailable(diagnostics::UnavailableReason::AcceptTimeout),
    }
}

async fn accept(state: &AccessState, request: Request) -> Response {
    // This machine-only endpoint has no browser flow or cross-origin grants.
    let headers = request.headers();
    let mut protocols = headers.get_all("mcp-protocol-version").iter();
    let protocol =
        protocols.next().is_none_or(|value| value == VERSION) && protocols.next().is_none();
    let mut authorizations = headers.get_all(header::AUTHORIZATION).iter();
    let authorization = authorizations
        .next()
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let capability = capability_offset(authorization.as_bytes(), authorizations.next().is_some());
    let mut types = headers.get_all(header::CONTENT_TYPE).iter();
    let json = types
        .next()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<mime::Mime>().ok())
        .is_some_and(|value| value.type_() == mime::APPLICATION && value.subtype() == mime::JSON)
        && types.next().is_none();
    let offset = match accept_headers(
        headers.contains_key(header::ORIGIN),
        protocol,
        capability,
        json,
    ) {
        Ok(offset) => offset,
        Err(HeaderRefusal::BrowserOrigin) => {
            return http_error(StatusCode::FORBIDDEN, "Browser origins are not accepted");
        }
        Err(HeaderRefusal::Protocol) => {
            return http_error(StatusCode::BAD_REQUEST, "Unsupported MCP protocol version");
        }
        Err(HeaderRefusal::Capability) => return unauthorized(),
        Err(HeaderRefusal::MediaType) => {
            return http_error(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "application/json is required",
            );
        }
    };
    let capability = zeroize::Zeroizing::new(authorization[offset..].to_owned());
    let bytes = match tokio::time::timeout(
        Duration::from_secs(5),
        to_bytes(request.into_body(), BODY_LIMIT),
    )
    .await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => {
            return http_error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "MCP request body is too large",
            )
        }
        Err(_) => return http_error(StatusCode::REQUEST_TIMEOUT, "MCP request body timed out"),
    };
    let rpc: Rpc = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(error) => {
            return rpc_error(
                Value::Null,
                if error.is_syntax() || error.is_eof() {
                    -32700
                } else {
                    -32600
                },
                "Invalid JSON-RPC request",
            )
        }
    };
    let document_call =
        is_document_tool_call(&rpc.method, rpc.params.get("name").and_then(Value::as_str));
    let id = match &rpc.id {
        None => RpcId::Absent,
        Some(Value::String(value)) => RpcId::Text {
            bytes: value.len(),
            has_control: value.len() <= 128 && value.chars().any(char::is_control),
        },
        Some(value) if value.is_i64() || value.is_u64() => RpcId::Integer,
        Some(_) => RpcId::Other,
    };
    match classify_frame(
        bytes.len(),
        document_call,
        rpc.jsonrpc == "2.0",
        rpc.method.len(),
        rpc.params.is_null() || rpc.params.is_object(),
        valid_rpc_id(id),
    ) {
        Frame::Accepted => {}
        Frame::TooLarge => {
            return http_error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "MCP request body is too large",
            );
        }
        Frame::InvalidRequest => {
            return rpc_error(Value::Null, -32600, "Invalid JSON-RPC request");
        }
    }
    let recovery = rpc.method == "tools/call"
        && rpc.params.get("name").and_then(Value::as_str) == Some(computer_recovery::NAME);
    // Keep the dispatcher state out of the request future on both paths.
    let invocation = Box::pin(dispatch::invoke(state, &capability, rpc));
    if recovery {
        return match tokio::time::timeout(Duration::from_secs(10), invocation).await {
            Ok(response) => response,
            Err(_) => diagnostics::unavailable(diagnostics::UnavailableReason::AcceptTimeout),
        };
    }
    invocation.await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rpc {
    jsonrpc: String,
    #[serde(default, deserialize_with = "rpc_id")]
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}
fn rpc_id<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

fn rpc_error(id: Value, code: i32, message: &'static str) -> Response {
    Json(json!({"jsonrpc":"2.0", "id":id, "error":{"code":code,"message":message}})).into_response()
}
fn result(id: Value, result: Value) -> Response {
    Json(json!({"jsonrpc":"2.0", "id":id, "result":result})).into_response()
}
fn http_error(status: StatusCode, message: &'static str) -> Response {
    (status, Json(json!({"error":message}))).into_response()
}
fn unauthorized() -> Response {
    let mut response = http_error(
        StatusCode::UNAUTHORIZED,
        "Agent access capability is not valid",
    );
    response
        .headers_mut()
        .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    response
}
// formal: no decision — Carry each AgentAccessError discriminant to the identical wire-planning tag.
fn access_error_kind(error: &AgentAccessError) -> AccessErrorKind {
    match error {
        AgentAccessError::AccountDeletionInProgress => AccessErrorKind::AccountDeletionInProgress,
        AgentAccessError::NotFound => AccessErrorKind::NotFound,
        AgentAccessError::Forbidden => AccessErrorKind::Forbidden,
        AgentAccessError::OwnerAuthorityRequired => AccessErrorKind::OwnerAuthorityRequired,
        AgentAccessError::ServiceConnectionRequired => AccessErrorKind::ServiceConnectionRequired,
        AgentAccessError::Invalid => AccessErrorKind::Invalid,
        AgentAccessError::Conflict => AccessErrorKind::Conflict,
        AgentAccessError::StaleGithubApproval => AccessErrorKind::StaleGithubApproval,
        AgentAccessError::CatalogUnlisted => AccessErrorKind::CatalogUnlisted,
        AgentAccessError::CatalogChanged => AccessErrorKind::CatalogChanged,
        AgentAccessError::CatalogSlugCollision => AccessErrorKind::CatalogSlugCollision,
        AgentAccessError::CatalogUnavailable => AccessErrorKind::CatalogUnavailable,
        AgentAccessError::Unavailable => AccessErrorKind::Unavailable,
    }
}

// formal: core — Render the selected authentication refusal through Axum. | request_rules::authentication_refusal
fn auth_error(problems: ProblemRenderer, error: AgentAccessError) -> Response {
    match authentication_refusal(access_error_kind(&error)) {
        AuthRefusal::AccountDeletion => (problems.response)(
            StatusCode::FORBIDDEN,
            (problems.document)(
                StatusCode::FORBIDDEN,
                "account-deletion-in-progress",
                "Account deletion is in progress.",
                "account_deletion_in_progress",
            ),
        ),
        AuthRefusal::Unavailable => {
            diagnostics::unavailable(diagnostics::UnavailableReason::AuthenticationUnavailable)
        }
        AuthRefusal::Invalid => unauthorized(),
    }
}
fn busy() -> Response {
    let mut response = http_error(
        StatusCode::TOO_MANY_REQUESTS,
        "Agent access request limit reached",
    );
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
    response
}
