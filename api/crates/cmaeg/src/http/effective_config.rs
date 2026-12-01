use crate::{
    auth::SettingsReader,
    effective_config::readback::SnapshotResponse,
    http::{problems, ManagementState},
};
use axum::{
    body::Body,
    extract::State,
    http::{header, StatusCode},
    response::Response,
    routing::get,
    Router,
};
use cma_effective_config::{readback::ReadbackProcess, SanitizedSnapshot, SnapshotReader};
use cma_runtime_policy::RuntimePolicyReader;
use cmaeg_core::problem::ProblemCode;

pub(super) fn routes() -> Router<ManagementState> {
    Router::new()
        .route("/v1/admin/effective-config", get(read).head(head))
        .route_layer(axum::middleware::map_response(
            |response: Response| async move { problems::no_store(response) },
        ))
}

#[utoipa::path(
    get, path = "/v1/admin/effective-config", tag = "admin",
    security(("settingsBearer" = [])),
    responses((status = 200, description = "Redacted Event Gateway startup configuration with optional runtime readback (at most 256 KiB)", body = inline(SnapshotResponse),
        headers(("Cache-Control" = String, description = "no-store"))),
        (status = 401, description = "A valid bearer token is required"),
        (status = 403, description = "The cma:admin:settings permission is required"),
        (status = 503, description = "Identity, startup configuration, or enabled runtime readback is unavailable"))
)]
pub(crate) async fn read(_: SettingsReader, State(state): State<ManagementState>) -> Response {
    snapshot(&state, false)
}

#[utoipa::path(
    head, path = "/v1/admin/effective-config", tag = "admin",
    security(("settingsBearer" = [])),
    responses((status = 200, description = "Effective configuration is available",
        headers(("Cache-Control" = String, description = "no-store"))),
        (status = 401, description = "A valid bearer token is required"),
        (status = 403, description = "The cma:admin:settings permission is required"),
        (status = 503, description = "Identity, startup configuration, or enabled runtime readback is unavailable"))
)]
pub(crate) async fn head(_: SettingsReader, State(state): State<ManagementState>) -> Response {
    snapshot(&state, true)
}

fn snapshot(state: &ManagementState, head: bool) -> Response {
    let Some(snapshot) = state.effective_config.startup_snapshot() else {
        return problems::problem(
            StatusCode::SERVICE_UNAVAILABLE,
            ProblemCode::ProviderUnavailable,
            "effective_config_unavailable",
        );
    };
    response(
        &snapshot,
        state.effective_config_readback.as_ref(),
        || state.providers.runtime_policy_reader(),
        head,
    )
}

fn response<'a>(
    snapshot: &SanitizedSnapshot,
    readback: Option<&ReadbackProcess>,
    policy_reader: impl FnOnce() -> Option<&'a dyn RuntimePolicyReader>,
    head: bool,
) -> Response {
    let bytes = if let Some(process) = readback {
        match policy_reader().and_then(|reader| process.encode(snapshot, reader).ok()) {
            Some(bytes) => bytes,
            None => {
                tracing::warn!("effective_config_readback_unavailable");
                return problems::problem(
                    StatusCode::SERVICE_UNAVAILABLE,
                    ProblemCode::ProviderUnavailable,
                    "effective_config_readback_unavailable",
                );
            }
        }
    } else {
        snapshot.bytes().to_vec()
    };
    let len = bytes.len();
    let mut response = Response::new(if head {
        Body::empty()
    } else {
        Body::from(bytes)
    });
    response
        .headers_mut()
        .insert(header::CONTENT_LENGTH, len.into());
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/json"),
    );
    response
}

#[cfg(test)]
#[path = "effective_config_tests.rs"]
mod tests;
