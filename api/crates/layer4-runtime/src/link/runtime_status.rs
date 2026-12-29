use axum::{
    http::{header, HeaderMap},
    response::{IntoResponse, Response},
    Json,
};
use cma_runtime_wire::runtime_ledger_status::RUNTIME_LEDGER_STATUS_MEDIA_TYPE;
use cma_runtime_wire::runtime_startup_policy::RUNTIME_STARTUP_POLICY_STATUS_MEDIA_TYPE;
use cma_runtime_wire::runtime_status::RuntimeStatus;
use cma_runtime_wire::wire::{ResponseFrame, WireOperation};

use crate::supervisor::Supervisor;

#[cfg(test)]
pub(crate) const RUNTIME_STATUS_WATERMARK_MEDIA_TYPE: &str =
    "application/vnd.chrono.cma.runtime-status-watermark.v1+json";
#[cfg(test)]
pub(crate) const RESTORE_BATCH_WITH_STATUS_MEDIA_TYPE: &str =
    "application/vnd.chrono.cma.restore-batch-status.v1+json";

pub(super) fn accepts_media_type(headers: &HeaderMap, media_type: &str) -> bool {
    headers
        .get_all(header::ACCEPT)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|value| value.trim() == media_type)
}

pub(super) fn apply_capability_headers(
    supervisor: &Supervisor,
    headers: &HeaderMap,
    status: &mut RuntimeStatus,
) {
    status.agent_skill_upgrade = accepts_media_type(
        headers,
        cma_runtime_wire::wire::AGENT_SKILL_UPGRADE_STATUS_MEDIA_TYPE,
    );
    status.agent_browser = accepts_media_type(
        headers,
        cma_runtime_wire::wire::AGENT_COMPUTER_STATUS_MEDIA_TYPE,
    );
    status.exact_github_credential_route = accepts_media_type(
        headers,
        cma_runtime_wire::wire::GITHUB_CREDENTIAL_ROUTE_STATUS_MEDIA_TYPE,
    ) && supervisor.supports_exact_github_credential_route();
    status.github_repository_scope = status.exact_github_credential_route
        && accepts_media_type(
            headers,
            cma_runtime_wire::wire::GITHUB_REPOSITORY_SCOPE_STATUS_MEDIA_TYPE,
        );
}

pub(super) async fn response(
    supervisor: &Supervisor,
    headers: &HeaderMap,
    mut status: RuntimeStatus,
) -> Response {
    // Existing status readers deny unknown fields. New envelopes require an explicit Accept value.
    apply_capability_headers(supervisor, headers, &mut status);
    if accepts_media_type(headers, RUNTIME_LEDGER_STATUS_MEDIA_TYPE) {
        return match supervisor.ledger_observation(status).await {
            Ok(observation) => (
                [(header::CONTENT_TYPE, RUNTIME_LEDGER_STATUS_MEDIA_TYPE)],
                Json(observation),
            )
                .into_response(),
            Err(error) => Json(error.response(WireOperation::RuntimeStatus)).into_response(),
        };
    }
    if accepts_media_type(headers, RUNTIME_STARTUP_POLICY_STATUS_MEDIA_TYPE) {
        return (
            [(
                header::CONTENT_TYPE,
                RUNTIME_STARTUP_POLICY_STATUS_MEDIA_TYPE,
            )],
            Json(supervisor.startup_policy_observation(status)),
        )
            .into_response();
    }
    Json(ResponseFrame::RuntimeStatus(status)).into_response()
}
