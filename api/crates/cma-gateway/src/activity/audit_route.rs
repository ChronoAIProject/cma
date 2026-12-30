//! Authenticate and route the service-only Gateway activity API.
use super::audit_writer::ActivityAuditWriter;
use axum::{
    extract::{DefaultBodyLimit, State},
    http::StatusCode,
    middleware::from_fn_with_state,
    routing::post,
    Extension, Json, Router,
};
use cma_auth::auth::{attach_subject, AuthState, VerifiedAuditWriter};
use cma_service_auth::request_audit::{Event, PATH};
use std::sync::Arc;

// formal: no decision — Register the audit path, the 2048-byte body limit and authentication in Axum.
pub fn router(writer: ActivityAuditWriter, auth: Arc<AuthState>) -> Router {
    Router::new()
        .route(PATH, post(write))
        .layer(DefaultBodyLimit::max(2048))
        .layer(from_fn_with_state(auth, attach_subject))
        .with_state(Arc::new(writer))
}

// formal: core — Forward the verified subject and event to the audit writer. | rules::audit_admission::audit_principal_status
async fn write(
    State(writer): State<Arc<ActivityAuditWriter>>,
    service: Option<Extension<VerifiedAuditWriter>>,
    Json(event): Json<Event>,
) -> StatusCode {
    writer
        .write(service.as_ref().map(|service| service.subject()), event)
        .await
}
