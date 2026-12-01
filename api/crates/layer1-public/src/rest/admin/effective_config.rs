//! Read-only projection of the already sanitized startup snapshot.

use std::sync::Arc;

use axum::{
    body::{Body, Bytes},
    extract::State,
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Extension, Router,
};
use cma_effective_config::SnapshotReader;
use utoipa::OpenApi;

use crate::auth::{AuthenticatedSubject, EffectiveConfigRead, NotAuthenticated};

use super::{problem_document, problem_response};

pub const PATH: &str = "/api/v1/admin/effective-config";

pub fn router(reader: Arc<dyn SnapshotReader>) -> Router {
    Router::new()
        .route(PATH, get(read).head(head))
        .with_state(reader)
}

#[derive(OpenApi)]
#[openapi(paths(read, head))]
struct EffectiveConfigApi;

pub(crate) fn document() -> utoipa::openapi::OpenApi {
    EffectiveConfigApi::openapi()
}

#[utoipa::path(
    get, path = "/api/v1/admin/effective-config", tag = "administration",
    description = "Read the immutable, redacted startup settings snapshot. Requires the exact cma:admin:settings grant.",
    responses(
        (status = 200, description = "Sanitized configuration snapshot", body = Object),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Exact settings permission required"),
        (status = 503, description = "Identity or snapshot unavailable")
    )
)]
async fn read(
    State(reader): State<Arc<dyn SnapshotReader>>,
    subject: Result<AuthenticatedSubject, NotAuthenticated>,
    proof: Option<Extension<EffectiveConfigRead>>,
) -> Response {
    response(reader, subject, proof, false)
}

#[utoipa::path(
    head, path = "/api/v1/admin/effective-config", tag = "administration",
    description = "Check availability of the startup settings snapshot. Requires the exact cma:admin:settings grant.",
    responses(
        (status = 200, description = "Snapshot available"),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Exact settings permission required"),
        (status = 503, description = "Identity or snapshot unavailable")
    )
)]
async fn head(
    State(reader): State<Arc<dyn SnapshotReader>>,
    subject: Result<AuthenticatedSubject, NotAuthenticated>,
    proof: Option<Extension<EffectiveConfigRead>>,
) -> Response {
    response(reader, subject, proof, true)
}

fn response(
    reader: Arc<dyn SnapshotReader>,
    subject: Result<AuthenticatedSubject, NotAuthenticated>,
    proof: Option<Extension<EffectiveConfigRead>>,
    headers_only: bool,
) -> Response {
    let mut response = match subject {
        Err(error) => error.into_response(),
        Ok(subject) if !proof.is_some_and(|Extension(proof)| proof.matches(subject.subject())) => {
            let status = StatusCode::FORBIDDEN;
            problem_response(
                status,
                problem_document(
                    status,
                    "settings-permission-required",
                    "The exact settings permission is required.",
                    "settings_permission_required",
                ),
            )
        }
        Ok(_) => match reader.startup_snapshot() {
            None => {
                let status = StatusCode::SERVICE_UNAVAILABLE;
                problem_response(
                    status,
                    problem_document(
                        status,
                        "effective-config-unavailable",
                        "The startup configuration snapshot is unavailable.",
                        "effective_config_unavailable",
                    ),
                )
            }
            Some(snapshot) => (
                [
                    (
                        header::CONTENT_TYPE,
                        HeaderValue::from_static("application/json"),
                    ),
                    (header::CONTENT_LENGTH, snapshot.bytes().len().into()),
                ],
                if headers_only {
                    Body::empty()
                } else {
                    Body::from(Bytes::from_owner(SnapshotBytes(snapshot)))
                },
            )
                .into_response(),
        },
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    response
}

struct SnapshotBytes(Arc<cma_effective_config::SanitizedSnapshot>);

impl AsRef<[u8]> for SnapshotBytes {
    fn as_ref(&self) -> &[u8] {
        self.0.bytes()
    }
}

#[cfg(test)]
mod tests;
