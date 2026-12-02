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
use cma_effective_config::{readback::ReadbackProcess, SanitizedSnapshot, SnapshotReader};
use cma_runtime_policy::{RuntimePolicyReader, Scope};
use utoipa::OpenApi;

use crate::auth::{AuthenticatedSubject, EffectiveConfigRead, NotAuthenticated};

use super::{problem_document, problem_response};

pub const PATH: &str = "/api/v1/admin/effective-config";

#[derive(Clone)]
struct Projection {
    reader: Arc<dyn SnapshotReader>,
    readback: Option<RuntimeReadback>,
}

#[derive(Clone)]
pub struct RuntimeReadback {
    process: ReadbackProcess,
    policy: Option<Arc<dyn RuntimePolicyReader>>,
}

impl RuntimeReadback {
    pub fn new(process: ReadbackProcess, policy: Option<Arc<dyn RuntimePolicyReader>>) -> Self {
        Self { process, policy }
    }
}

pub fn router(reader: Arc<dyn SnapshotReader>) -> Router {
    routes(Projection {
        reader,
        readback: None,
    })
}

pub fn router_with_readback(reader: Arc<dyn SnapshotReader>, readback: RuntimeReadback) -> Router {
    routes(Projection {
        reader,
        readback: Some(readback),
    })
}

fn routes(projection: Projection) -> Router {
    Router::new()
        .route(PATH, get(read).head(head))
        .with_state(projection)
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
        (status = 200, description = "Sanitized configuration snapshot", body = inline(SnapshotResponse)),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Exact settings permission required"),
        (status = 503, description = "Identity, startup snapshot or enabled runtime readback unavailable")
    )
)]
async fn read(
    State(projection): State<Projection>,
    subject: Result<AuthenticatedSubject, NotAuthenticated>,
    proof: Option<Extension<EffectiveConfigRead>>,
) -> Response {
    response(projection, subject, proof, false)
}

#[utoipa::path(
    head, path = "/api/v1/admin/effective-config", tag = "administration",
    description = "Check availability of the startup settings snapshot. Requires the exact cma:admin:settings grant.",
    responses(
        (status = 200, description = "Snapshot available"),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Exact settings permission required"),
        (status = 503, description = "Identity, startup snapshot or enabled runtime readback unavailable")
    )
)]
async fn head(
    State(projection): State<Projection>,
    subject: Result<AuthenticatedSubject, NotAuthenticated>,
    proof: Option<Extension<EffectiveConfigRead>>,
) -> Response {
    response(projection, subject, proof, true)
}

fn response(
    projection: Projection,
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
        Ok(_) => match projection.reader.startup_snapshot() {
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
            Some(snapshot) => {
                snapshot_response(snapshot, projection.readback.as_ref(), headers_only)
            }
        },
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    response
}

fn snapshot_response(
    snapshot: Arc<SanitizedSnapshot>,
    readback: Option<&RuntimeReadback>,
    headers_only: bool,
) -> Response {
    let bytes = match readback {
        None => Bytes::from_owner(SnapshotBytes(snapshot)),
        Some(readback) => {
            let encoded = readback
                .policy
                .as_deref()
                .and_then(|policy| readback.process.encode(&snapshot, policy).ok());
            match encoded {
                Some(bytes) => Bytes::from(bytes),
                None => {
                    tracing::warn!(
                        code = "effective_config_readback_unavailable",
                        "Runtime readback unavailable"
                    );
                    let status = StatusCode::SERVICE_UNAVAILABLE;
                    return problem_response(
                        status,
                        problem_document(
                            status,
                            "effective-config-readback-unavailable",
                            "The enabled runtime configuration readback is unavailable.",
                            "effective_config_readback_unavailable",
                        ),
                    );
                }
            }
        }
    };
    let len = bytes.len();
    (
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            ),
            (header::CONTENT_LENGTH, len.into()),
        ],
        if headers_only {
            Body::empty()
        } else {
            Body::from(bytes)
        },
    )
        .into_response()
}

struct SnapshotResponse;

impl utoipa::ToSchema for SnapshotResponse {}

impl utoipa::PartialSchema for SnapshotResponse {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::Schema> {
        use utoipa::openapi::schema::{ObjectBuilder, Type};

        let readback: utoipa::openapi::Schema = serde_json::from_value(
            cma_effective_config::readback::readback_schema(Scope::AgentManager),
        )
        .expect("shared readback schema must be representable in OpenAPI");
        ObjectBuilder::new()
            .schema_type(Type::Object)
            .description(Some("Version 1 startup configuration"))
            .property("readback_v1", readback)
            .into()
    }
}

struct SnapshotBytes(Arc<cma_effective_config::SanitizedSnapshot>);

impl AsRef<[u8]> for SnapshotBytes {
    fn as_ref(&self) -> &[u8] {
        self.0.bytes()
    }
}

#[cfg(test)]
mod tests;
