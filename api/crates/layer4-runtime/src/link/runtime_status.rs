use axum::{
    http::{header, HeaderMap},
    response::{IntoResponse, Response},
    Json,
};
use layer3_adapter::owner_protocol::SandboxOwnerWatermark;
use layer3_adapter::wire::{ResponseFrame, WireOperation};
use layer3_adapter::{
    RuntimeStatus, RUNTIME_LEDGER_STATUS_MEDIA_TYPE, RUNTIME_STARTUP_POLICY_STATUS_MEDIA_TYPE,
};
use serde::Serialize;

use crate::supervisor::Supervisor;

pub(crate) const RUNTIME_STATUS_WATERMARK_MEDIA_TYPE: &str =
    "application/vnd.chrono.cma.runtime-status-watermark.v1+json";
pub(crate) const RESTORE_BATCH_WITH_STATUS_MEDIA_TYPE: &str =
    "application/vnd.chrono.cma.restore-batch-status.v1+json";

#[derive(Serialize)]
struct RuntimeStatusWithWatermark {
    t: &'static str,
    #[serde(flatten)]
    status: RuntimeStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    owner_watermark: Option<SandboxOwnerWatermark>,
}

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
        layer3_adapter::wire::AGENT_SKILL_UPGRADE_STATUS_MEDIA_TYPE,
    );
    status.agent_browser = accepts_media_type(
        headers,
        layer3_adapter::wire::AGENT_COMPUTER_STATUS_MEDIA_TYPE,
    );
    status.exact_github_credential_route = accepts_media_type(
        headers,
        layer3_adapter::wire::GITHUB_CREDENTIAL_ROUTE_STATUS_MEDIA_TYPE,
    ) && supervisor.supports_exact_github_credential_route();
    status.github_repository_scope = status.exact_github_credential_route
        && accepts_media_type(
            headers,
            layer3_adapter::wire::GITHUB_REPOSITORY_SCOPE_STATUS_MEDIA_TYPE,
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
    if accepts_media_type(headers, RUNTIME_STATUS_WATERMARK_MEDIA_TYPE) {
        return match supervisor.runtime_status_watermark(&status).await {
            Ok(watermark) => (
                [(header::CONTENT_TYPE, RUNTIME_STATUS_WATERMARK_MEDIA_TYPE)],
                Json(RuntimeStatusWithWatermark {
                    t: "runtime_status",
                    status,
                    owner_watermark: Some(watermark),
                }),
            )
                .into_response(),
            Err(error) => Json(error.response(WireOperation::RuntimeStatus)).into_response(),
        };
    }
    Json(ResponseFrame::RuntimeStatus(status)).into_response()
}
