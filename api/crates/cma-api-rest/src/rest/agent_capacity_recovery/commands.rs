//! Personal authenticated recovery commands. Native facts never leave this route.
use std::{future::Future, sync::Arc};

use axum::{
    extract::{DefaultBodyLimit, FromRequestParts, OptionalFromRequestParts, Path, State},
    http::{request::Parts, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use layer2_core::{
    sandbox::agent_capacity_recovery::{
        commands::CapacityRecoveryCommands,
        ports::{CommitOutcome, RecoveryError},
        state::{RecoveryPhase, RecoveryRequest, RecoveryWork},
    },
    AgentId, Caller,
};
use serde_json::json;

use crate::rest::{problem_document, problem_response};
use crate::{
    recovery_command_result, recovery_credential_allowed, recovery_request_allowed,
    retain_recovery_deadline, AuthMethod, AuthenticatedCaller, AuthenticatedResourceCaller,
};
use crate::{
    recovery_problem_metadata, recovery_receipt_key, recovery_receipt_retry_at,
    recovery_unrecorded_commit, same_recovery_request, RecoveryReceiptPhase, RecoveryRefusal,
    RecoveryRequestIdentity, RecoveryUnrecordedCommit,
};

pub fn router(service: Arc<dyn CapacityRecoveryCommands>) -> Router {
    Router::new()
        .route("/api/v1/agents/{id}/capacity-recovery", get(status))
        .route(
            "/api/v1/agents/{id}/capacity-recovery/status",
            post(request_status),
        )
        .route(
            "/api/v1/agents/{id}/capacity-recovery/admit",
            post(admit_capacity_recovery),
        )
        .route("/api/v1/agents/{id}/capacity-recovery/resume", post(resume))
        .with_state(service)
        .layer(DefaultBodyLimit::max(4096))
        .layer(axum::middleware::map_response(super::private_no_store))
}

struct RequestAuthority {
    caller: Caller,
    deadline: Option<tokio::time::Instant>,
}

impl<S: Send + Sync> FromRequestParts<S> for RequestAuthority {
    type Rejection = Response;
    // formal: core — Read Axum extensions and the Tokio clock before applying the recovery credential and deadline rules. | request_rules::recovery_credential_allowed
    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let AuthenticatedCaller(caller) =
            <AuthenticatedCaller as FromRequestParts<S>>::from_request_parts(parts, state)
                .await
                .map_err(IntoResponse::into_response)?;
        let context =
            <AuthenticatedResourceCaller as OptionalFromRequestParts<S>>::from_request_parts(
                parts, state,
            )
            .await
            .map_err(IntoResponse::into_response)?;
        let source = context
            .as_ref()
            .map(|context| crate::resource_auth::resource_credential_class(context.context.credential_source));
        if !recovery_credential_allowed(parts.extensions.get::<AuthMethod>().is_some(), source) {
            return Err(error(RecoveryError::Unauthorized));
        }
        let deadline = context
            .as_ref()
            .and_then(|context| context.context.credential_deadline())
            .map(|deadline| (deadline, deadline <= tokio::time::Instant::now()));
        let deadline =
            retain_recovery_deadline(deadline).map_err(|_| error(RecoveryError::Unauthorized))?;
        Ok(Self { caller, deadline })
    }
}

impl RequestAuthority {
    // formal: core — Poll the command with Tokio's optional time bound and map its result. | request_rules::recovery_command_result
    async fn execute<T>(
        &self,
        future: impl Future<Output = Result<T, RecoveryError>>,
    ) -> Result<T, RecoveryError> {
        if let Some(deadline) = self.deadline {
            recovery_command_result(
                tokio::time::timeout_at(deadline, future).await,
                RecoveryError::Unavailable,
            )
        } else {
            future.await
        }
    }
}

type Service = Arc<dyn CapacityRecoveryCommands>;

#[utoipa::path(get, path = "/api/v1/agents/{id}/capacity-recovery", tag = "agents",
    params(("id" = String, Path)),
    responses((status = 200, body = serde_json::Value), (status = 400), (status = 401), (status = 404), (status = 409), (status = 503)))]
async fn status(
    State(service): State<Service>,
    authority: RequestAuthority,
    Path(id): Path<String>,
) -> Response {
    match authority
        .execute(service.status(&authority.caller, &AgentId(id), None))
        .await
    {
        Ok(status) => Json(status).into_response(),
        Err(err) => error(err),
    }
}

#[utoipa::path(post, path = "/api/v1/agents/{id}/capacity-recovery/status", tag = "agents",
    params(("id" = String, Path)),
    request_body(content = serde_json::Value, description = "Unchanged original request: agent_id, creation_key, creation_fingerprint, failure_seq and requested_at. This request is an identity, never authority."),
    responses((status = 200, body = serde_json::Value), (status = 400), (status = 401), (status = 404), (status = 409), (status = 503)))]
async fn request_status(
    State(service): State<Service>,
    authority: RequestAuthority,
    Path(id): Path<String>,
    Json(request): Json<RecoveryRequest>,
) -> Response {
    if !valid_request(&id, &request) {
        return invalid_request();
    }
    match authority
        .execute(service.status(&authority.caller, &request.agent_id, Some(&request)))
        .await
    {
        Ok(status) => Json(status).into_response(),
        Err(err) => error(err),
    }
}

#[utoipa::path(post, operation_id = "admit", path = "/api/v1/agents/{id}/capacity-recovery/admit", tag = "agents",
    params(("id" = String, Path)),
    request_body(content = serde_json::Value, description = "Unchanged original request: agent_id, creation_key, creation_fingerprint, failure_seq and requested_at. This request is an identity, never authority."),
    responses((status = 200, body = serde_json::Value), (status = 400), (status = 401), (status = 404), (status = 409), (status = 503) , (status = 202, body = serde_json::Value, description = "Unknown commit; retry the unchanged original request")))]
async fn admit_capacity_recovery(
    State(service): State<Service>,
    authority: RequestAuthority,
    Path(id): Path<String>,
    Json(request): Json<RecoveryRequest>,
) -> Response {
    if !valid_request(&id, &request) {
        return invalid_request();
    }
    outcome(
        &request,
        authority
            .execute(service.admit(&authority.caller, &request))
            .await,
    )
}

#[utoipa::path(post, path = "/api/v1/agents/{id}/capacity-recovery/resume", tag = "agents",
    params(("id" = String, Path)),
    request_body(content = serde_json::Value, description = "Unchanged original request: agent_id, creation_key, creation_fingerprint, failure_seq and requested_at. This request is an identity, never authority."),
    responses((status = 200, body = serde_json::Value), (status = 400), (status = 401), (status = 404), (status = 409), (status = 503) , (status = 202, body = serde_json::Value, description = "Unknown commit; retry the unchanged original request")))]
async fn resume(
    State(service): State<Service>,
    authority: RequestAuthority,
    Path(id): Path<String>,
    Json(request): Json<RecoveryRequest>,
) -> Response {
    if !valid_request(&id, &request) {
        return invalid_request();
    }
    // Accepted work has no route-level admission flag or call to admit.
    outcome(
        &request,
        authority
            .execute(service.resume(&authority.caller, &request))
            .await,
    )
}

// formal: core — Convert the path and request Agent to bytes and pass the result of the Layer 2 request validation. | request_rules::recovery_request_allowed
fn valid_request(id: &str, request: &RecoveryRequest) -> bool {
    recovery_request_allowed(
        id.as_bytes(),
        request.agent_id.as_str().as_bytes(),
        request.validate().is_ok(),
    )
}

// formal: no decision — Borrow the five original fields of the validated Layer 2 request.
fn request_identity(request: &RecoveryRequest) -> RecoveryRequestIdentity<'_> {
    RecoveryRequestIdentity {
        agent_id: request.agent_id.as_str(),
        creation_key: &request.creation_key,
        creation_fingerprint: &request.creation_fingerprint,
        failure_seq: request.failure_seq,
        requested_at: &request.requested_at,
    }
}

fn invalid_request() -> Response {
    let status = StatusCode::BAD_REQUEST;
    problem_response(
        status,
        problem_document(
            status,
            "invalid-recovery-request",
            "Supply the unchanged original recovery request for this Agent.",
            "invalid_recovery_request",
        ),
    )
}

// formal: core — Check the stored request and render the proved recorded-response fields. | request_rules::recovery_receipt_key
fn outcome(
    request: &RecoveryRequest,
    result: Result<CommitOutcome<RecoveryWork>, RecoveryError>,
) -> Response {
    match result {
        Ok(CommitOutcome::Recorded(work)) => {
            let key = work.request.key().ok();
            let request_matches = key.is_some()
                && same_recovery_request(request_identity(request), request_identity(&work.request));
            let evidence_valid = request_matches && work.validate().is_ok();
            let Some(key) = recovery_receipt_key(key, request_matches, evidence_valid) else {
                return error(RecoveryError::InvalidEvidence);
            };
            let phase = match work.phase {
                RecoveryPhase::Admitted => RecoveryReceiptPhase::Admitted,
                RecoveryPhase::Attaching => RecoveryReceiptPhase::Attaching,
                RecoveryPhase::Completed => RecoveryReceiptPhase::Completed,
                RecoveryPhase::Superseded => RecoveryReceiptPhase::Superseded,
            };
            let retry_at = recovery_receipt_retry_at(phase, &work.ready_at);
            Json(json!({
                "outcome": "recorded",
                "operation_key": key,
                "phase": work.phase,
                "attempts": work.attempts,
                "retry_at": retry_at,
                "completed_at": work.completed_at,
            }))
            .into_response()
        }
        Ok(CommitOutcome::Unknown) => unrecorded_outcome(RecoveryUnrecordedCommit::Unknown),
        Ok(CommitOutcome::KnownAbort) => unrecorded_outcome(RecoveryUnrecordedCommit::KnownAbort),
        Err(err) => error(err),
    }
}

// formal: core — Render the exact status and outcome selected for the store result. | request_rules::recovery_unrecorded_commit
fn unrecorded_outcome(commit: RecoveryUnrecordedCommit) -> Response {
    let (status, outcome) = recovery_unrecorded_commit(commit);
    let status = StatusCode::from_u16(status).expect("reviewed recovery outcome status");
    (status, Json(json!({"outcome": outcome}))).into_response()
}

// formal: core — Classify the Layer 2 error and render only its public problem metadata. | request_rules::recovery_problem_metadata
fn error(error: RecoveryError) -> Response {
    let refusal = match error {
        RecoveryError::Unauthorized => RecoveryRefusal::Unauthorized,
        RecoveryError::Disabled => RecoveryRefusal::Disabled,
        RecoveryError::Unavailable => RecoveryRefusal::Unavailable,
        RecoveryError::WorkspaceCapacityFull { .. } => RecoveryRefusal::WorkspaceCapacityFull,
        RecoveryError::Conflict => RecoveryRefusal::Conflict,
        RecoveryError::InvalidEvidence => RecoveryRefusal::InvalidEvidence,
        RecoveryError::Disposition(_) => RecoveryRefusal::Disposition,
    };
    let (status, code, detail) = recovery_problem_metadata(refusal);
    let status = StatusCode::from_u16(status).expect("reviewed recovery refusal status");
    problem_response(
        status,
        problem_document(status, "capacity-recovery", detail, code),
    )
}

#[derive(utoipa::OpenApi)]
#[openapi(paths(status, request_status, admit_capacity_recovery, resume))]
struct RecoveryCommandsApi;

pub(super) fn document() -> utoipa::openapi::OpenApi {
    use utoipa::OpenApi;
    RecoveryCommandsApi::openapi()
}

#[cfg(test)]
mod tests;
