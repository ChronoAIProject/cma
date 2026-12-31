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
    document_read_rules::{document_observation, document_refusal, DocumentRefusal},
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
// formal: core — Preserve the completed document response or surface the bounded wait refusal. | document_read_rules::document_observation
async fn private_response(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let observed =
        tokio::time::timeout(std::time::Duration::from_secs(30), next.run(request)).await;
    let mut response = document_observation(observed)
        .unwrap_or_else(|| DocumentProblem(DocumentError::Unavailable).into_response());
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
// formal: no decision — Forward the extractor result and discard the unused fingerprint.
fn json_body<T>(body: Result<RequestBody<T>, super::BodyProblem>) -> Result<T, super::BodyProblem> {
    body.and_then(|body| body.into_parts().0)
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
    // formal: core — Project the checked HTTP status and quota limit reasons while preserving the domain's detail. | document_read_rules::document_refusal
    fn into_response(self) -> Response {
        let refusal = refusal_tag(self.0);
        let (status, code) = document_refusal(refusal);
        let status = StatusCode::from_u16(status).expect("reviewed document refusal status");
        let mut body = super::problem_document(status, code, &self.0.to_string(), code);
        let reasons = quota::limit_reasons(refusal);
        if !reasons.is_empty() {
            body["limit_reasons"] = serde_json::json!(reasons);
        }
        super::problem_response(status, body)
    }
}

// formal: no decision — Copy the exact domain refusal tag and its quota flags.
fn refusal_tag(error: DocumentError) -> DocumentRefusal {
    match error {
        DocumentError::AccountDeletionInProgress => DocumentRefusal::AccountDeletionInProgress,
        DocumentError::ShareRecipientUnavailable => DocumentRefusal::ShareRecipientUnavailable,
        DocumentError::InvalidShareRecipient => DocumentRefusal::InvalidShareRecipient,
        DocumentError::RecipientDirectoryUnavailable => {
            DocumentRefusal::RecipientDirectoryUnavailable
        }
        DocumentError::Invalid => DocumentRefusal::Invalid,
        DocumentError::SourceTooLarge => DocumentRefusal::SourceTooLarge,
        DocumentError::NotFound => DocumentRefusal::NotFound,
        DocumentError::Conflict => DocumentRefusal::Conflict,
        DocumentError::IdempotencyConflict => DocumentRefusal::IdempotencyConflict,
        DocumentError::Capacity => DocumentRefusal::Capacity,
        DocumentError::QuotaExceeded(limits) => DocumentRefusal::QuotaExceeded {
            document_count: limits.document_count,
            retained_bytes: limits.retained_bytes,
            retained_objects: limits.retained_objects,
        },
        DocumentError::Unavailable => DocumentRefusal::Unavailable,
        DocumentError::Corrupt => DocumentRefusal::Corrupt,
    }
}

// formal: core — Convert an observed decode refusal to the document invalid-request problem. | document_read_rules::document_observation
pub(super) fn decoded_query<Q, E>(query: Result<Q, E>) -> Result<Q, DocumentProblem> {
    document_observation(query).ok_or_else(|| DocumentError::Invalid.into())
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
