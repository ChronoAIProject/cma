mod conversation;
mod desktop;
mod desktop_control;
mod ownership;
mod runtime_status;
mod stale_turn;
mod v4;
use conversation::conversation;

use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use layer3_adapter::wire::RequestFrame;
use serde::Serialize;

use crate::failure::RuntimeError;
use crate::supervisor::{Phase, Supervisor};
use layer3_adapter::agent_capacity_recovery::CapacityRecoveryRequest;

const CONTROL_BODY_BYTES: usize = 384 * 1024 * 1024;

pub(crate) fn router(supervisor: Arc<Supervisor>) -> Router {
    let router = Router::new()
        .route("/livez", get(liveness))
        .route("/ready", get(readiness))
        .route("/readyz", get(readiness_with_boot))
        .route(
            "/runtime/control",
            post(control).layer(DefaultBodyLimit::max(CONTROL_BODY_BYTES)),
        )
        .route("/runtime/agents/{agent_id}/conversation", get(conversation))
        .route(
            "/runtime/agents/{agent_id}/stale-turn/stop",
            post(stale_turn::stop).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/runtime/agents/{agent_id}/stale-turn/observe",
            post(stale_turn::observe).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/runtime/agents/{agent_id}/manager-ownership/challenge",
            post(ownership::challenge),
        )
        .route(
            "/runtime/agents/{agent_id}/manager-ownership/confirm",
            post(ownership::confirm),
        )
        .route(
            "/runtime/agents/{agent_id}/manager-ownership/revoke",
            post(ownership::revoke),
        )
        .route(
            "/runtime/agents/{agent_id}/capacity-recovery",
            post(capacity_recovery),
        )
        .route("/runtime/desktop", get(desktop::websocket))
        .route(
            "/runtime/desktop/ownership/challenge",
            post(desktop_control::challenge).layer(DefaultBodyLimit::max(8192)),
        )
        .route(
            "/runtime/desktop/ownership/confirm",
            post(desktop_control::confirm).layer(DefaultBodyLimit::max(8192)),
        )
        .route(
            "/runtime/desktop/ownership/revoke",
            post(desktop_control::revoke).layer(DefaultBodyLimit::max(8192)),
        )
        .route("/runtime/agents/{agent_id}/history", get(history));
    v4::routes(router).with_state(supervisor)
}

async fn liveness() -> &'static str {
    "ok"
}

#[derive(Serialize)]
struct Readiness {
    status: &'static str,
    phase: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    boot_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    desktop: Option<&'static str>,
}

async fn readiness(State(supervisor): State<Arc<Supervisor>>) -> Json<Readiness> {
    readiness_response(&supervisor, None).await
}

async fn readiness_with_boot(State(supervisor): State<Arc<Supervisor>>) -> Json<Readiness> {
    readiness_response(&supervisor, Some(supervisor.boot_id().to_owned())).await
}

async fn readiness_response(supervisor: &Supervisor, boot_id: Option<String>) -> Json<Readiness> {
    let phase = match supervisor.phase().await {
        Phase::Provisioned => "provisioned",
        Phase::Installed => "installed",
        Phase::Credentialed => "credentialed",
    };
    Json(Readiness {
        status: "ready",
        phase,
        boot_id,
        desktop: supervisor
            .desktop_state()
            .map(crate::desktop_process::DesktopState::as_str),
    })
}

async fn history(
    Path(agent_id): Path<String>,
    State(supervisor): State<Arc<Supervisor>>,
) -> Response {
    match supervisor.export_history(&agent_id).await {
        Ok(bytes) => {
            let mut response = Response::new(Body::from(bytes));
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/x-ndjson"),
            );
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response
        }
        Err(error) => runtime_failure(error),
    }
}

#[path = "link/capacity_recovery.rs"]
mod recovery;
use recovery::capacity_recovery;

async fn control(
    State(supervisor): State<Arc<Supervisor>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let value = match serde_json::from_slice::<serde_json::Value>(&body) {
        Ok(value) => value,
        Err(_) => {
            return protocol_failure(
                StatusCode::BAD_REQUEST,
                "malformed_frame",
                "request body is not a JSON runtime frame",
                false,
            )
        }
    };
    let Some(tag) = value
        .as_object()
        .and_then(|object| object.get("t"))
        .and_then(serde_json::Value::as_str)
    else {
        return protocol_failure(
            StatusCode::BAD_REQUEST,
            "unknown_frame",
            "runtime frame does not contain a recognized string tag",
            false,
        );
    };
    if matches!(
        tag,
        "prepare_agent_resources_v4"
            | "restart_agent"
            | "stop_agent"
            | "install_skill"
            | "rotate_credential"
    ) {
        return match serde_json::from_value(value) {
            Ok(request) => v4::control(supervisor, headers, request).await,
            Err(_) => protocol_failure(
                StatusCode::BAD_REQUEST,
                "malformed_frame",
                "runtime mutation does not match the contract 4 schema",
                false,
            ),
        };
    }
    let Some(operation) = crate::wire_operation::for_tag(tag) else {
        return protocol_failure(
            StatusCode::BAD_REQUEST,
            "unknown_frame",
            "runtime frame tag is not recognized",
            false,
        );
    };
    let request = match serde_json::from_value::<RequestFrame>(value) {
        Ok(request) => request,
        Err(_) => {
            return Json(
                RuntimeError::rejected(
                    "malformed_frame",
                    "runtime frame does not match the shared schema",
                )
                .response(operation),
            )
            .into_response()
        }
    };
    let owner = match conversation::ownership_header(&headers) {
        Ok(owner) => owner,
        Err(error) => return runtime_failure(error),
    };
    match ownership::dispatch(&supervisor, request, owner).await {
        layer3_adapter::wire::ResponseFrame::RuntimeStatus(status) => {
            runtime_status::response(&supervisor, &headers, status).await
        }
        response => Json(response).into_response(),
    }
}

#[derive(Serialize)]
struct ProtocolFailure {
    t: &'static str,
    code: String,
    detail: String,
    retryable: bool,
}

fn protocol_failure(
    status: StatusCode,
    code: impl Into<String>,
    detail: impl Into<String>,
    retryable: bool,
) -> Response {
    (
        status,
        Json(ProtocolFailure {
            t: "failure",
            code: code.into(),
            detail: detail.into(),
            retryable,
        }),
    )
        .into_response()
}

fn runtime_failure(error: RuntimeError) -> Response {
    let status = if error.retryable {
        StatusCode::SERVICE_UNAVAILABLE
    } else {
        StatusCode::BAD_REQUEST
    };
    protocol_failure(status, error.code, error.detail, error.retryable)
}

fn credential_identity(
    credential: &layer3_adapter::wire::v4::CredentialPlan,
) -> (Option<u64>, &Option<layer3_adapter::GithubCredentialRoute>) {
    (credential.custody_generation, &credential.github_route)
}

fn respond<R: Serialize, T: Serialize>(
    result: crate::mutation_ledger::Fenced<R>,
    wrap: impl FnOnce(R) -> T,
) -> Response {
    match result {
        Ok(Ok(receipt)) => Json(wrap(receipt)).into_response(),
        Ok(Err(refusal @ layer3_adapter::wire::v4::MutationRefusal::StaleFence { .. })) => {
            (StatusCode::CONFLICT, Json(refusal)).into_response()
        }
        Err(error) => runtime_failure(error),
    }
}

#[cfg(test)]
#[path = "link_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "link/v4_tests.rs"]
mod v4_tests;
