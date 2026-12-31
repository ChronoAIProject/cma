//! Public document projections; durable policy and mutations belong to Layer 2.
mod quota;
mod reads;
mod shapes;
#[cfg(test)]
mod tests;
mod writes;
use super::idempotency::{IdempotencyKey, RequestBody};
use crate::{
    deletion_rules::{command_response, document_token_allowed},
    AuthenticatedCaller,
};
use axum::{
    extract::{DefaultBodyLimit, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use layer2_core::document_artifacts::{DocumentError, DocumentService, MAX_DOCUMENT_BYTES};
pub(crate) use shapes::*;
use std::sync::Arc;

pub fn documents_router(service: Arc<DocumentService>) -> Router {
    Router::new()
        .route("/api/v1/documents", get(reads::list).post(writes::create))
        .route("/api/v1/documents/quota", get(quota::get))
        .route(
            "/api/v1/documents/{id}",
            get(reads::read)
                .patch(writes::update)
                .delete(writes::delete),
        )
        .route("/api/v1/documents/{id}/source", get(reads::source))
        .route("/api/v1/documents/{id}/revisions", get(reads::revisions))
        .route("/api/v1/documents/{id}/shares", get(reads::shares))
        .route(
            "/api/v1/documents/{id}/share-recipients",
            get(reads::share_recipients),
        )
        .route(
            "/api/v1/documents/{id}/shares/{subject}",
            axum::routing::put(writes::grant).delete(writes::revoke),
        )
        .route(
            "/api/v1/documents/{id}/share-links",
            get(reads::links).post(writes::create_link),
        )
        .route(
            "/api/v1/documents/{id}/share-links/{link_id}",
            axum::routing::delete(writes::revoke_link),
        )
        .route(
            "/api/v1/documents/{id}/comments",
            get(reads::comments).post(writes::comment),
        )
        .route(
            "/api/v1/documents/{id}/comments/{comment_id}",
            axum::routing::delete(writes::remove_comment),
        )
        .layer(DefaultBodyLimit::max(MAX_DOCUMENT_BYTES * 6 + 16 * 1024))
        .layer(axum::middleware::from_fn(private_response))
        .with_state(service)
}
async fn private_response(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let mut response =
        match tokio::time::timeout(std::time::Duration::from_secs(30), next.run(request)).await {
            Ok(response) => response,
            Err(_) => DocumentProblem(DocumentError::Unavailable).into_response(),
        };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "private, no-store".parse().unwrap());
    response
        .headers_mut()
        .insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    response
        .headers_mut()
        .insert(header::REFERRER_POLICY, "no-referrer".parse().unwrap());
    response
}
// formal: core — Read the first header and duplicate fact, validate the exact token bytes, then convert the admitted header to text. | deletion_rules::document_token_allowed
pub(super) fn share_token(headers: &HeaderMap) -> Result<Option<&str>, DocumentProblem> {
    let mut values = headers.get_all("x-cma-document-share-token").iter();
    let first = values.next();
    if !document_token_allowed(first.map(|value| value.as_bytes()), values.next().is_some()) {
        return Err(DocumentProblem(DocumentError::Invalid));
    }
    first
        .map(|value| {
            value
                .to_str()
                .map_err(|_| DocumentProblem(DocumentError::Invalid))
        })
        .transpose()
}
fn json_body<T>(body: Result<RequestBody<T>, super::BodyProblem>) -> Result<T, super::BodyProblem> {
    body.and_then(|b| b.into_parts().0)
}
// formal: core — Delegate the exact missing key decision. | request_rules::require_idempotency_key
fn required_key(key: IdempotencyKey) -> Result<String, super::idempotency::IdempotencyProblem> {
    key.into_required_value()
}
// formal: core — Render the exact service outcome and supplied success status. | deletion_rules::command_response
fn result<T: serde::Serialize>(value: Result<T, DocumentError>, status: StatusCode) -> Response {
    match command_response(value, status.as_u16()) {
        Ok((status, value)) => (
            StatusCode::from_u16(status).expect("reviewed document status"),
            Json(value),
        )
            .into_response(),
        Err(e) => DocumentProblem(e).into_response(),
    }
}
pub(crate) struct DocumentProblem(DocumentError);
impl From<DocumentError> for DocumentProblem {
    fn from(value: DocumentError) -> Self {
        Self(value)
    }
}
impl IntoResponse for DocumentProblem {
    fn into_response(self) -> Response {
        let (status, code) = match self.0 {
            DocumentError::AccountDeletionInProgress => {
                (StatusCode::FORBIDDEN, "account_deletion_in_progress")
            }
            DocumentError::ShareRecipientUnavailable => {
                (StatusCode::CONFLICT, "share_recipient_unavailable")
            }
            DocumentError::InvalidShareRecipient => {
                (StatusCode::BAD_REQUEST, "invalid_share_recipient")
            }
            DocumentError::RecipientDirectoryUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "recipient_directory_unavailable",
            ),
            DocumentError::Invalid | DocumentError::SourceTooLarge => {
                (StatusCode::BAD_REQUEST, "invalid_document_request")
            }
            DocumentError::NotFound => (StatusCode::NOT_FOUND, "document_not_found"),
            DocumentError::Conflict => (StatusCode::CONFLICT, "document_revision_conflict"),
            DocumentError::IdempotencyConflict => (StatusCode::CONFLICT, "idempotency_key_reused"),
            DocumentError::Capacity | DocumentError::QuotaExceeded(_) => {
                (StatusCode::TOO_MANY_REQUESTS, "document_capacity")
            }
            DocumentError::Unavailable | DocumentError::Corrupt => {
                (StatusCode::SERVICE_UNAVAILABLE, "document_unavailable")
            }
        };
        let mut body = super::problem_document(status, code, &self.0.to_string(), code);
        let reasons = quota::limit_reasons(self.0);
        if !reasons.is_empty() {
            body["limit_reasons"] = serde_json::json!(reasons);
        }
        super::problem_response(status, body)
    }
}

#[derive(utoipa::OpenApi)]
#[openapi(
    paths(
        quota::get,
        reads::list,
        reads::read,
        reads::source,
        reads::revisions,
        reads::shares,
        reads::share_recipients,
        reads::links,
        reads::comments,
        writes::create,
        writes::update,
        writes::delete,
        writes::grant,
        writes::revoke,
        writes::create_link,
        writes::revoke_link,
        writes::comment,
        writes::remove_comment
    ),
    components(schemas(
        quota::DocumentQuotaView,
        quota::DocumentLimitProblem,
        DocumentView,
        DocumentPage,
        DocumentSource,
        DocumentRevision,
        DocumentRevisionPage,
        DocumentComment,
        DocumentCommentPage,
        DocumentShare,
        DocumentShareRecipient,
        DocumentLink,
        DocumentMutation,
        DocumentDeletionReceipt,
        CreateDocumentRequest,
        UpdateDocumentRequest,
        GrantDocumentRequest,
        CreateDocumentLinkRequest,
        CreateDocumentCommentRequest,
        DocumentRevisionRequest,
        DocumentPermission,
        DocumentAccess
    ))
)]
struct DocumentApi;
pub(crate) fn document() -> utoipa::openapi::OpenApi {
    <DocumentApi as utoipa::OpenApi>::openapi()
}
