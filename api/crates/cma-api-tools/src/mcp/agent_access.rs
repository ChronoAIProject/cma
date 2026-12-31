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
use layer2_core::guild_shares::work::GuildQuestionTool;
use layer2_core::sandbox::agent_access::AgentAccessError;
use layer2_core::sandbox::agent_access_tool::{
    AgentAccessToolAdmission, AgentAccessToolAuthenticator,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::request_rules::{
    authentication_refusal, classify_rpc_envelope, document_request_body_limit, entered_tool_slot,
    observed_tool_headers, present_rpc_id, recovery_dispatch_seconds, rpc_decode_error,
    tool_ingress, AccessErrorKind, AuthRefusal, DecodedRpcId, Frame, HeaderRefusal,
    RpcDecodeFailure, RpcEnvelope, ToolHeaders, MCP_PROTOCOL_VERSION,
};
use crate::ProblemRenderer;

mod catalog;
mod computer_recovery;
mod deliverables;
mod diagnostics;
mod dispatch;
mod documents;
mod guild;
mod limits;
mod reply;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) const VERSION: &str = MCP_PROTOCOL_VERSION;
pub(crate) const BODY_LIMIT: usize =
    match document_request_body_limit(layer2_core::document_artifacts::MAX_DOCUMENT_BYTES) {
        Some(limit) => limit,
        None => panic!("MCP document request limit must fit in usize"),
    };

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
    initialize_result: Value,
    tools_list: Value,
    concurrency: tokio::sync::Semaphore,
    waiters: tokio::sync::Semaphore,
    rate: limits::RateLimit,
}

/// Mount outside human/browser authentication; the Agent bearer is deliberately
/// accepted only by this capability-specific endpoint.
// formal: no decision — Forward the original auth and admission ports to agent_tools_router with documents absent and an empty origin.
pub fn agent_access_router(
    problems: ProblemRenderer,
    auth: Arc<dyn AgentAccessToolAuthenticator>,
    admission: Arc<dyn AgentAccessToolAdmission>,
) -> Router {
    agent_tools_router(problems, auth, admission, None, "")
}

/// Runtime authority is confined to consent proposals and private documents
/// authored by this exact Agent. It never conveys owner/share administration.
// formal: no decision — Forward the original document port and origin to agent_delivery_tools_router with deliverables absent.
pub fn agent_tools_router(
    problems: ProblemRenderer,
    auth: Arc<dyn AgentAccessToolAuthenticator>,
    admission: Arc<dyn AgentAccessToolAdmission>,
    documents: Option<Arc<layer2_core::document_artifacts::DocumentService>>,
    public_origin: &str,
) -> Router {
    agent_delivery_tools_router(problems, auth, admission, documents, None, public_origin)
}

// formal: no decision — Forward the original documents, deliverables and origin to agent_platform_tools_router with recovery and Guild absent.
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
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "Preserve the public router signature for existing composition callers."
)]
// formal: core — Axum route and Tokio semaphore construction install the supplied ports with platform_tool_sections and the selected limits. | request_rules::tool_ingress
pub fn agent_platform_tools_router(
    problems: ProblemRenderer,
    auth: Arc<dyn AgentAccessToolAuthenticator>,
    admission: Arc<dyn AgentAccessToolAdmission>,
    documents: Option<Arc<layer2_core::document_artifacts::DocumentService>>,
    deliverables: Option<Arc<layer2_core::sandbox::answer_deliverables::AnswerDeliverableService>>,
    public_origin: &str,
    computer_recovery: Option<ComputerRecoveryTools>,
    questions: Option<Arc<dyn GuildQuestionTool>>,
) -> Router {
    let limits = tool_ingress();
    let initialize_result = dispatch::initialize_result(documents.is_some());
    let tools_list = dispatch::tools_list(
        documents.is_some(),
        deliverables.is_some(),
        computer_recovery.is_some(),
        admission.supports_catalog_lookup(),
        questions.is_some(),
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
            public_origin: public_origin.trim_end_matches('/').to_owned(),
            initialize_result,
            tools_list,
            concurrency: tokio::sync::Semaphore::new(limits.parallel),
            waiters: tokio::sync::Semaphore::new(limits.waiting),
            rate: limits::RateLimit::default(),
        }))
}

// formal: no decision — Run Axum middleware and install every fixed response header; diagnostics::observe owns tracing.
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

// formal: core — Tokio Semaphore and timeout enforce the tool_ingress budgets, and the selected permit is held through accept. | request_rules::entered_tool_slot
async fn invoke(State(state): State<Arc<AccessState>>, request: Request) -> Response {
    let limits = tool_ingress();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(limits.request_seconds);
    let Ok(waiter) = state.waiters.try_acquire() else {
        return busy();
    };
    // Queue before reading any body. Keep the original processing and memory bounds.
    let acquired = tokio::time::timeout(
        Duration::from_secs(limits.queue_seconds),
        state.concurrency.acquire(),
    )
    .await;
    let Some(_permit) = entered_tool_slot(acquired) else {
        return busy();
    };
    drop(waiter);
    match tokio::time::timeout_at(deadline, Box::pin(accept(&state, request))).await {
        Ok(response) => response,
        Err(_) => diagnostics::unavailable(diagnostics::UnavailableReason::AcceptTimeout),
    }
}

// formal: core — Axum header and body reads, MIME parsing and Serde JSON supply the input; tool_ingress, rpc_decode_error, classify_rpc_envelope and recovery_dispatch_seconds select the remaining response and dispatch decisions. | request_rules::observed_tool_headers
async fn accept(state: &AccessState, request: Request) -> Response {
    // This machine-only endpoint has no browser flow or cross-origin grants.
    let headers = request.headers();
    let mut protocols = headers.get_all("mcp-protocol-version").iter();
    let protocol = protocols
        .next()
        .map(|value| value.to_str().unwrap_or_default());
    let mut authorizations = headers.get_all(header::AUTHORIZATION).iter();
    let authorization = authorizations
        .next()
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let header_decision = {
        let mut types = headers.get_all(header::CONTENT_TYPE).iter();
        let media = types
            .next()
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<mime::Mime>().ok());
        observed_tool_headers(ToolHeaders {
            origin: headers.contains_key(header::ORIGIN),
            protocol,
            repeated_protocol: protocols.next().is_some(),
            authorization: authorization.as_bytes(),
            repeated_authorization: authorizations.next().is_some(),
            media: media
                .as_ref()
                .map(|value| (value.type_().as_str(), value.subtype().as_str())),
            repeated_media: types.next().is_some(),
        })
    };
    let offset = match header_decision {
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
        Duration::from_secs(tool_ingress().body_seconds),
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
                rpc_decode_error(match error.classify() {
                    serde_json::error::Category::Syntax | serde_json::error::Category::Eof => {
                        RpcDecodeFailure::SyntaxOrEof
                    }
                    serde_json::error::Category::Data | serde_json::error::Category::Io => {
                        RpcDecodeFailure::DataOrIo
                    }
                }),
                "Invalid JSON-RPC request",
            )
        }
    };
    let name = rpc.params.get("name").and_then(Value::as_str);
    let id = match &rpc.id {
        None => DecodedRpcId::Absent,
        Some(Value::String(value)) => DecodedRpcId::Text(value),
        Some(Value::Number(value)) if value.is_i64() || value.is_u64() => DecodedRpcId::Integer,
        Some(_) => DecodedRpcId::Other,
    };
    match classify_rpc_envelope(RpcEnvelope {
        bytes: bytes.len(),
        version: &rpc.jsonrpc,
        method: &rpc.method,
        name,
        params_object_or_null: matches!(rpc.params, Value::Null | Value::Object(_)),
        id,
    }) {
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
    let recovery_seconds = recovery_dispatch_seconds(&rpc.method, name);
    // Keep the dispatcher state out of the request future on both paths.
    let invocation = Box::pin(dispatch::invoke(state, &capability, rpc));
    if let Some(seconds) = recovery_seconds {
        return match tokio::time::timeout(Duration::from_secs(seconds), invocation).await {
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
// formal: core — Serde decodes the value; present_rpc_id keeps null distinct from a missing field. | request_rules::present_rpc_id
fn rpc_id<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    present_rpc_id(Value::deserialize(deserializer))
}

// formal: no decision — Encode the supplied JSON-RPC ID, error code and message.
fn rpc_error(id: Value, code: i32, message: &'static str) -> Response {
    Json(json!({"jsonrpc":"2.0", "id":id, "error":{"code":code,"message":message}})).into_response()
}
// formal: no decision — Encode the supplied JSON-RPC ID and result.
fn result(id: Value, result: Value) -> Response {
    Json(json!({"jsonrpc":"2.0", "id":id, "result":result})).into_response()
}
// formal: no decision — Encode the supplied HTTP status and message.
fn http_error(status: StatusCode, message: &'static str) -> Response {
    (status, Json(json!({"error":message}))).into_response()
}
// formal: no decision — Render the fixed invalid bearer response with its challenge.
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
// formal: no decision — Render the fixed HTTP rate refusal with its retry interval.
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
