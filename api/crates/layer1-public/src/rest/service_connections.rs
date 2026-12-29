//! Owner-facing NyxID service-connection handoff routes.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use layer2_core::ServiceHandoffId;

use crate::AuthenticatedCaller;

use super::idempotency::{IdempotencyKey, RequestBody};
use super::launches::require_owned_launch;
use super::trigger_openapi_shapes::{
    CreateServiceConnectionRequest, CreatedServiceConnectionView, ServiceConnectionStatusView,
};
use super::trigger_problem::TriggerProblem;
use super::triggers::{execute_command, TriggerRoutesState};
use super::BodyProblem;

#[async_trait::async_trait]
pub trait SubscriptionKeyStore: Send + Sync {
    /// Only a complete, consistent owner inventory can establish an external key.
    async fn outside_sandboxes(&self, owner: &layer2_core::SubjectId, id: &str, hash: &str)
        -> bool;
}

/// Response-local attribution for authentication middleware. Never serialized.
#[derive(Clone, Copy, Debug)]
pub enum SubscriptionDecision {
    Start,
    Reconnect,
    Cancel,
    Launch,
}

#[derive(Clone)]
pub struct SubscriptionSignIn {
    service: &'static str,
    keys: std::sync::Arc<dyn SubscriptionKeyStore>,
}

impl SubscriptionSignIn {
    pub fn new(service: &'static str, keys: std::sync::Arc<dyn SubscriptionKeyStore>) -> Self {
        Self { service, keys }
    }

    pub async fn permits(&self, owner: &layer2_core::SubjectId, service: &str) -> bool {
        use layer2_core::sandbox::agent_io::ApprovalOrigin;
        if service != self.service {
            return true;
        }
        match ApprovalOrigin::current() {
            Some(ApprovalOrigin::Person) => true,
            Some(ApprovalOrigin::AgentKey {
                id: Some(id),
                sha256: Some(hash),
            }) if !id.is_empty() && !hash.is_empty() => {
                self.keys.outside_sandboxes(owner, &id, &hash).await
            }
            _ => false,
        }
    }

    pub fn refusal() -> Response {
        let status = StatusCode::FORBIDDEN;
        let mut response = super::problem_response(status, super::problem_document(
            status,
            "subscription-sign-in-requires-external-caller",
            "Use the owner's browser or a personal agent key outside all of this owner's Sandboxes. The owner must confirm sign-in.",
            "subscription_sign_in_requires_external_caller",
        ));
        response.headers_mut().insert(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("private, no-store"),
        );
        response
    }
}

pub(super) fn routes() -> Router<TriggerRoutesState> {
    Router::new()
        .route("/api/v1/service-connections", post(create))
        .route("/api/v1/service-connections/{handoff_id}", get(read))
}

#[utoipa::path(
    post, path = "/api/v1/service-connections", tag = "service connections",
    params(("Idempotency-Key" = String, Header)), request_body = CreateServiceConnectionRequest,
    responses(
        (status = 201, body = CreatedServiceConnectionView),
        (status = 403, description = "subscription_sign_in_requires_external_caller. Use the owner's browser or a personal agent key outside all of the owner's Sandboxes.", body = crate::rest::ProblemDocument),
        (status = 404, body = crate::rest::ProblemDocument),
        (status = 409, body = crate::rest::ProblemDocument)
    )
)]
pub(super) async fn create(
    State(state): State<TriggerRoutesState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    key: IdempotencyKey,
    body: Result<RequestBody<CreateServiceConnectionRequest>, BodyProblem>,
) -> Response {
    let mut subscription = false;
    if let Ok(body) = &body {
        if let Some(request) = body.value() {
            if let Err(problem) = require_owned_launch(&state, &caller, &request.launch_id).await {
                return problem.for_connection_launch_preflight().into_response();
            }
            subscription = request.service_id == state.sign_in.service;
            // Check the caller before operation reservation and replay.
            if !state
                .sign_in
                .permits(&caller.subject, &request.service_id)
                .await
            {
                return SubscriptionSignIn::refusal();
            }
        }
    }
    let command_state = state.clone();
    let command_caller = caller.clone();
    let mut response = execute_command(
        &state,
        &caller,
        key,
        "service-connection:create".into(),
        body,
        move |body| async move {
            let handoff = command_state
                .connections
                .create(&command_caller, body.into())
                .await?;
            Ok((
                StatusCode::CREATED,
                Json(CreatedServiceConnectionView::from(handoff)),
            )
                .into_response())
        },
    )
    .await;
    if subscription && response.status().is_success() {
        response
            .extensions_mut()
            .insert(SubscriptionDecision::Launch);
    }
    response
}

#[utoipa::path(get, path = "/api/v1/service-connections/{handoff_id}", tag = "service connections", params(("handoff_id" = String, Path)), responses((status = 200, body = ServiceConnectionStatusView), (status = 404, body = crate::rest::ProblemDocument)))]
pub(super) async fn read(
    State(state): State<TriggerRoutesState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(handoff_id): Path<String>,
) -> Result<Json<ServiceConnectionStatusView>, TriggerProblem> {
    state
        .connections
        .read_and_refresh(&caller, &ServiceHandoffId(handoff_id))
        .await
        .map(ServiceConnectionStatusView::from)
        .map(Json)
        .map_err(Into::into)
}
