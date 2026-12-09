use crate::{
    auth::SettingsReader,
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
use cma_effective_config::SnapshotReader;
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
    responses((status = 200, description = "Redacted Event Gateway startup configuration", body = Object),
        (status = 401, description = "A valid bearer token is required"),
        (status = 403, description = "The cma:admin:settings permission is required"),
        (status = 503, description = "Identity or startup configuration is unavailable"))
)]
pub(crate) async fn read(_: SettingsReader, State(state): State<ManagementState>) -> Response {
    snapshot(&state)
}

#[utoipa::path(
    head, path = "/v1/admin/effective-config", tag = "admin",
    security(("settingsBearer" = [])),
    responses((status = 200, description = "Startup configuration is available"),
        (status = 401, description = "A valid bearer token is required"),
        (status = 403, description = "The cma:admin:settings permission is required"),
        (status = 503, description = "Identity or startup configuration is unavailable"))
)]
pub(crate) async fn head(_: SettingsReader, State(state): State<ManagementState>) -> Response {
    snapshot(&state)
}

fn snapshot(state: &ManagementState) -> Response {
    let Some(snapshot) = state.effective_config.startup_snapshot() else {
        return problems::problem(
            StatusCode::SERVICE_UNAVAILABLE,
            ProblemCode::ProviderUnavailable,
            "effective_config_unavailable",
        );
    };
    let mut response = Response::new(Body::from(snapshot.bytes().to_vec()));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/json"),
    );
    response
}
