//! External binding management projects the core reservation and lifecycle.
use crate::binding_route_rules::{
    binding_advertisement, binding_attach, binding_failure, binding_gateway, binding_remove,
    binding_replay, binding_result, binding_state, binding_target, conversation_state,
    BindingConversationAction, BindingFailure, BindingFailureReply, BindingReadiness,
    BindingRemovalAction, BindingStatus, BindingTargetPlan, ConversationIdSource,
    ConversationStatus,
};
use crate::AuthenticatedCaller;
use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::put,
    Json, Router,
};
use layer2_core::sandbox::binding::{
    BindingConversation, BindingConversationState, BindingError, BindingService, BindingState,
    ProvidedCredential, ProviderBinding, SessionAffinity,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use utoipa::ToSchema;
pub(super) mod inspection;
pub(super) mod reset;
pub use reset::binding_conversation_reset_router;
mod native_endpoints;
use native_endpoints::validate_native_endpoint;
pub(super) mod preparation;

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PutBindingRequest {
    pub schema_version: u16,
    #[serde(default)]
    pub target: BindingTarget,
    pub profile: serde_json::Value,
    pub profile_digest: String,
    pub agent_key: String,
    pub tools: BindingTools,
}
#[derive(Deserialize, Serialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum BindingTarget {
    Profile {},
    ExistingAgent { agent_id: String },
}
impl Default for BindingTarget {
    fn default() -> Self {
        Self::Profile {}
    }
}
impl BindingTarget {
    fn is_profile(&self) -> bool {
        matches!(self, Self::Profile {})
    }
}
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BindingTools {
    pub native_mcp_url: String,
    pub nyxid_service_slug: String,
}

#[derive(Serialize, ToSchema)]
pub struct BindingRefusal {
    pub field: String,
    pub reason: String,
}
#[derive(Serialize, ToSchema)]
pub struct BindingView {
    /// Maximum queue wait for newly admitted binding messages, in seconds.
    #[schema(required = false)]
    pub queue_lifetime_seconds: u32,
    pub binding_id: String,
    #[serde(skip_serializing_if = "BindingTarget::is_profile")]
    pub target: BindingTarget,
    pub owner: String,
    pub profile_digest: String,
    pub sandbox_id: String,
    pub workspace_id: String,
    pub level: String,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub honoured: Vec<String>,
    pub refused: Vec<BindingRefusal>,
    pub generation: u64,
    pub created_at: String,
    pub updated_at: String,
}
#[derive(Serialize, ToSchema)]
pub struct BindingConversationView {
    pub conversation_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    pub state: String,
}

#[derive(Clone)]
pub(super) struct BindingRouteState {
    service: Arc<BindingService>,
    native_endpoint: Option<String>,
    native_advertisement_aliases: Vec<String>,
    preparation_enabled: bool,
    reset_enabled: bool,
}

pub fn binding_router(service: Arc<BindingService>) -> Router {
    routes(BindingRouteState {
        service,
        native_endpoint: None,
        native_advertisement_aliases: vec![],
        preparation_enabled: false,
        reset_enabled: false,
    })
}

/// The configured destination is trusted deployment authority, never request data.
/// Agent startup additionally requires the actual runtime's proxy support proof.
pub fn binding_router_with_native_tools(
    service: Arc<BindingService>,
    endpoint: &str,
) -> Result<Router, String> {
    binding_router_with_native_tools_alias(service, endpoint, endpoint)
}

/// Accept one exact deployment-owned advertisement alias while retaining the
/// configured destination as immutable binding and runtime proxy authority.
pub fn binding_router_with_native_tools_alias(
    service: Arc<BindingService>,
    endpoint: &str,
    advertisement_alias: &str,
) -> Result<Router, String> {
    binding_router_with_native_tools_alias_and_preparation(
        service,
        endpoint,
        advertisement_alias,
        false,
    )
}

pub fn binding_router_with_native_tools_alias_and_preparation(
    service: Arc<BindingService>,
    endpoint: &str,
    advertisement_alias: &str,
    preparation_enabled: bool,
) -> Result<Router, String> {
    binding_router_with_native_tools_aliases_and_preparation(
        service,
        endpoint,
        &[advertisement_alias.into()],
        preparation_enabled,
        false,
    )
}

/// Retain exact deployment-owned advertisements without changing runtime authority.
pub fn binding_router_with_native_tools_aliases_and_preparation(
    service: Arc<BindingService>,
    endpoint: &str,
    advertisement_aliases: &[String],
    preparation_enabled: bool,
    reset_enabled: bool,
) -> Result<Router, String> {
    validate_native_endpoint(endpoint)?;
    for alias in advertisement_aliases {
        validate_native_endpoint(alias)?;
    }
    Ok(routes(BindingRouteState {
        service,
        native_endpoint: Some(endpoint.into()),
        native_advertisement_aliases: advertisement_aliases.to_vec(),
        preparation_enabled,
        reset_enabled,
    }))
}

fn routes(state: BindingRouteState) -> Router {
    Router::new()
        .merge(preparation::routes())
        .route(
            "/api/v1/cmaeg/bindings/{binding_id}",
            put(put_binding).get(get_binding).delete(delete_binding),
        )
        .route(
            "/api/v1/cmaeg/bindings/{binding_id}/conversations",
            axum::routing::get(inspection::catalog),
        )
        .route(
            "/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}",
            put(put_conversation)
                .delete(delete_conversation)
                .get(inspection::get),
        )
        .route(
            "/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}/profile-drift",
            axum::routing::post(inspection::desired_drift),
        )
        .with_state(state)
        .layer(axum::middleware::from_fn(no_store))
}
async fn no_store(request: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let mut response = next.run(request).await;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[utoipa::path(put, path = "/api/v1/cmaeg/bindings/{binding_id}", tag = "provider bindings",
    params(("binding_id" = String, Path)), request_body = PutBindingRequest,
    responses((status = 200, body = BindingView), (status = 400), (status = 401), (status = 403), (status = 409), (status = 503)))]
// formal: core — Guard the exact schema and configured gateway before the checked target dispatch. | binding_route_rules::binding_advertisement
async fn put_binding(
    State(state): State<BindingRouteState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
    body: Result<Json<PutBindingRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return super::BodyProblem::from(error).into_response(),
    };
    let credential = match ProvidedCredential::new(body.agent_key) {
        Ok(value) => value,
        Err(_) => return error(BindingError::InvalidRequest("invalid agent key".into())),
    };
    let endpoint = url::Url::parse(&body.tools.native_mcp_url);
    let parsed = endpoint.as_ref().ok().map(|url| {
        (
            url.scheme(),
            url.username().len(),
            url.password().is_some(),
            url.fragment().is_some(),
        )
    });
    if !binding_advertisement(
        body.schema_version,
        body.tools.nyxid_service_slug.as_bytes(),
        parsed,
    ) {
        return error(BindingError::InvalidRequest(
            "invalid binding schema or tools advertisement".into(),
        ));
    }
    let aliases: Vec<_> = state
        .native_advertisement_aliases
        .iter()
        .map(String::as_str)
        .collect();
    if !binding_gateway(
        state.native_endpoint.as_deref(),
        &body.tools.native_mcp_url,
        &aliases,
    ) {
        return error(BindingError::InvalidRequest(
            "tools advertisement differs from the configured gateway".into(),
        ));
    }
    let existing = match body.target {
        BindingTarget::ExistingAgent { agent_id } => Some(layer2_core::AgentId(agent_id)),
        BindingTarget::Profile {} => None,
    };
    let result = match binding_target(existing, state.native_endpoint) {
        BindingTargetPlan::Existing(agent) => {
            state
                .service
                .put_existing_agent(
                    &caller,
                    &id,
                    body.profile,
                    &body.profile_digest,
                    &credential,
                    agent,
                )
                .await
        }
        BindingTargetPlan::Profile(endpoint) => {
            state
                .service
                .put_with_tool_endpoint(
                    &caller,
                    &id,
                    body.profile,
                    &body.profile_digest,
                    &credential,
                    endpoint,
                )
                .await
        }
    };
    binding_response(result)
}

// formal: core — Retain the checked service result and map its exact HTTP outcome. | binding_route_rules::binding_result
fn binding_response(observed: Result<ProviderBinding, BindingError>) -> Response {
    match binding_result(observed, StatusCode::OK.as_u16()) {
        Ok((status, value)) => (
            StatusCode::from_u16(status).expect("checked binding reply status"),
            Json(BindingView::from(value)),
        )
            .into_response(),
        Err(value) => error(value),
    }
}

#[utoipa::path(get, path = "/api/v1/cmaeg/bindings/{binding_id}", tag = "provider bindings",
    params(("binding_id" = String, Path)), responses((status = 200, body = BindingView), (status = 401), (status = 403), (status = 404), (status = 409), (status = 503)))]
// formal: core — Retain the exact service read outcome. | binding_route_rules::binding_result
async fn get_binding(
    State(state): State<BindingRouteState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
) -> Response {
    binding_response(state.service.read(&caller, &id).await)
}
#[utoipa::path(delete, path = "/api/v1/cmaeg/bindings/{binding_id}", tag = "provider bindings",
    params(("binding_id" = String, Path)), responses((status = 204), (status = 401), (status = 403), (status = 409), (status = 503)))]
// formal: core — Retain the exact retirement result and no-content reply. | binding_route_rules::binding_result
async fn delete_binding(
    State(state): State<BindingRouteState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
) -> Response {
    retirement_response(state.service.retire(&caller, &id).await)
}
#[utoipa::path(put, path = "/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}", tag = "provider bindings",
    params(("binding_id" = String, Path), ("conversation_id" = String, Path), ("x-cma-binding-generation" = Option<u64>, Header)),
    responses((status = 201, body = BindingConversationView), (status = 200, body = BindingConversationView), (status = 400), (status = 401), (status = 403), (status = 404), (status = 409), (status = 503)))]
// formal: core — Apply the exact source-user generation and readiness decision before attaching. | binding_route_rules::binding_attach
async fn put_conversation(
    State(state): State<BindingRouteState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path((id, conversation)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let generation = match preparation::generation_header(&headers) {
        Ok(value) => value,
        Err(value) => return error(value),
    };
    let binding = match state.service.read(&caller, &id).await {
        Ok(binding) => binding,
        Err(value) => return error(value),
    };
    let readiness = match binding.state {
        BindingState::Provisioning => BindingReadiness::Provisioning,
        BindingState::Ready => BindingReadiness::Ready,
        BindingState::Retired | BindingState::Failed { .. } => BindingReadiness::Unavailable,
    };
    match binding_attach(
        binding.existing_agent.is_some(),
        binding.profile.session_affinity == SessionAffinity::SourceUser,
        readiness,
        binding.generation,
        generation,
        binding.generation_guard.is_some(),
        conversation.as_bytes(),
    ) {
        BindingConversationAction::Domain => {}
        BindingConversationAction::Conflict => return error(BindingError::Conflict),
        BindingConversationAction::Unavailable => return error(BindingError::ResourcesUnavailable),
        BindingConversationAction::InvalidIdentifier => {
            return error(BindingError::InvalidRequest(
                "invalid conversation identifier".into(),
            ))
        }
        BindingConversationAction::Transport => {
            // A transport conversation is acknowledged without reserving an Agent.
            return Json(BindingConversationView {
                conversation_id: conversation,
                agent_id: None,
                state: "ready".into(),
            })
            .into_response();
        }
    }
    match state
        .service
        .ensure_conversation_at_generation(&caller, &id, &conversation, generation)
        .await
    {
        Ok((value, created)) => {
            let mut view = BindingConversationView::from(value);
            let (status, id_source) = binding_replay(created, view.conversation_id.as_bytes());
            if id_source == ConversationIdSource::Requested {
                view.conversation_id = conversation;
            }
            (
                StatusCode::from_u16(status).expect("checked binding reply status"),
                Json(view),
            )
                .into_response()
        }
        Err(value) => error(value),
    }
}
#[utoipa::path(delete, path = "/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}", tag = "provider bindings",
    params(("binding_id" = String, Path), ("conversation_id" = String, Path)),
    responses((status = 204), (status = 400), (status = 401), (status = 403), (status = 404), (status = 409), (status = 503)))]
// formal: core — Retire only domain-owned conversations and preserve transport-only acknowledgements. | binding_route_rules::binding_remove
async fn delete_conversation(
    State(state): State<BindingRouteState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path((id, conversation)): Path<(String, String)>,
) -> Response {
    let binding = match state.service.read_for_retirement(&caller, &id).await {
        Ok(binding) => binding,
        Err(value) => return error(value),
    };
    match binding_remove(
        binding.existing_agent.is_some(),
        binding.profile.session_affinity == SessionAffinity::SourceUser,
        conversation.as_bytes(),
    ) {
        BindingRemovalAction::Domain => retirement_response(
            state
                .service
                .retire_conversation(&caller, &id, &conversation)
                .await,
        ),
        BindingRemovalAction::Transport => StatusCode::NO_CONTENT.into_response(),
        BindingRemovalAction::InvalidIdentifier => error(BindingError::InvalidRequest(
            "invalid conversation identifier".into(),
        )),
    }
}

// formal: core — Preserve the domain refusal or the exact no-content response. | binding_route_rules::binding_result
fn retirement_response(observed: Result<(), BindingError>) -> Response {
    match binding_result(observed, StatusCode::NO_CONTENT.as_u16()) {
        Ok((status, ())) => StatusCode::from_u16(status)
            .expect("checked binding reply status")
            .into_response(),
        Err(value) => error(value),
    }
}

impl From<ProviderBinding> for BindingView {
    // formal: core — Preserve the exact observed binding status and failure reason. | binding_route_rules::binding_state
    fn from(value: ProviderBinding) -> Self {
        let (state, reason) = binding_state(match value.state {
            BindingState::Provisioning => BindingStatus::Provisioning,
            BindingState::Ready => BindingStatus::Ready,
            BindingState::Retired => BindingStatus::Retired,
            BindingState::Failed { reason } => BindingStatus::Failed(reason),
        });
        Self {
            queue_lifetime_seconds: value.profile.effective_queue_lifetime_seconds(),
            binding_id: value.binding_id,
            target: match binding_target(
                value.existing_agent.map(|agent| agent.agent_id.to_string()),
                None::<()>,
            ) {
                BindingTargetPlan::Existing(agent_id) => BindingTarget::ExistingAgent { agent_id },
                BindingTargetPlan::Profile(_) => BindingTarget::Profile {},
            },
            owner: value.owner.to_string(),
            profile_digest: value.profile_digest,
            sandbox_id: value.sandbox_id.to_string(),
            workspace_id: value.workspace_id.to_string(),
            level: format!("l{}", value.level),
            state: state.into(),
            reason,
            honoured: value.honoured,
            refused: value
                .refused
                .into_iter()
                .map(|value| BindingRefusal {
                    field: value.field,
                    reason: value.reason,
                })
                .collect(),
            generation: value.generation,
            created_at: value.created_at,
            updated_at: value.updated_at,
        }
    }
}
impl From<BindingConversation> for BindingConversationView {
    // formal: core — Translate the exact observed conversation state. | binding_route_rules::conversation_state
    fn from(value: BindingConversation) -> Self {
        let state = conversation_state(match value.state {
            BindingConversationState::Provisioning => ConversationStatus::Provisioning,
            BindingConversationState::Ready => ConversationStatus::Ready,
            BindingConversationState::Failed => ConversationStatus::Failed,
            BindingConversationState::Retiring => ConversationStatus::Retiring,
            BindingConversationState::Retired => ConversationStatus::Retired,
        });
        Self {
            conversation_id: value.conversation_id,
            agent_id: Some(value.agent_id.to_string()),
            state: state.into(),
        }
    }
}
// formal: core — Preserve the exact checked refusal and suppress only unavailable internal details. | binding_route_rules::binding_failure
fn error(error: BindingError) -> Response {
    let reason = match &error {
        BindingError::ResetRefused(code) => BindingFailure::Reset(*code),
        BindingError::AdmissionPaused => BindingFailure::AdmissionPaused,
        BindingError::GlobalCapacityReached => BindingFailure::GlobalCapacity,
        BindingError::Forbidden => BindingFailure::Forbidden,
        BindingError::NotFound => BindingFailure::NotFound,
        BindingError::InvalidRequest(_) => BindingFailure::Invalid,
        BindingError::Conflict => BindingFailure::Conflict,
        BindingError::SkillVersionUpdateUnsupported { .. } => BindingFailure::SkillVersion,
        BindingError::ReconfigurationUnsupported => BindingFailure::Reconfigure,
        BindingError::ResourcesUnavailable => BindingFailure::ResourcesUnavailable,
        BindingError::Unavailable(_) | BindingError::Corrupt(_) => BindingFailure::Unavailable,
    };
    match binding_failure(reason) {
        BindingFailureReply::Pause => super::admission_problem::paused(),
        BindingFailureReply::Capacity => super::admission_problem::home_capacity(),
        BindingFailureReply::Problem(status, code, hidden) => {
            let status = StatusCode::from_u16(status).expect("checked binding reply status");
            let detail = if hidden {
                "Binding service is unavailable.".into()
            } else {
                error.to_string()
            };
            super::problem_response(status, super::problem_document(status, code, &detail, code))
        }
    }
}

#[cfg(test)]
mod error_tests;
