//! Bounded owner-authorized binary uploads; file bytes never enter the activity log.
use super::idempotency::IdempotencyKey;
use super::transfer_budget::TransferBudget;
use crate::{
    attachment_upload_rules::{
        attachment_body_complete, attachment_chunk, attachment_declared_length, attachment_failure,
        attachment_header, attachment_media_type, attachment_request_metadata, attachment_upload_body,
        AttachmentBodyRefusal, AttachmentChunk, AttachmentFailure, AttachmentLengthRefusal,
        AttachmentMetadataRefusal, AttachmentReply,
    },
    AuthenticatedCaller, AuthenticatedResourceCaller, DelegatedCredential,
};
use axum::{
    body::{Body, HttpBody},
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use futures_util::StreamExt as _;
use layer2_core::{
    sandbox::agent_attachments::{
        AgentAttachment, AgentAttachmentService, AttachmentError, AttachmentMetadata,
        MAX_ATTACHMENT_BYTES,
    },
    AgentId,
};
use serde::{Deserialize, Serialize};
use std::{sync::Arc, time::Duration};
use utoipa::ToSchema;

pub(crate) struct AttachmentState {
    service: Arc<AgentAttachmentService>,
    uploads: TransferBudget,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AttachmentParams {
    name: String,
}
#[derive(Serialize, ToSchema)]
pub(crate) struct AgentAttachmentView {
    id: String,
    agent_id: String,
    name: String,
    path: String,
    size_bytes: u64,
    media_type: String,
    sha256: String,
}
impl From<AgentAttachment> for AgentAttachmentView {
    fn from(a: AgentAttachment) -> Self {
        Self {
            id: a.id,
            agent_id: a.agent_id.to_string(),
            name: a.name,
            path: a.path,
            size_bytes: a.size_bytes,
            media_type: a.media_type,
            sha256: a.sha256,
        }
    }
}
pub fn agent_attachments_router(service: Arc<AgentAttachmentService>) -> Router {
    Router::new()
        .route("/api/v1/agents/{id}/attachments", post(upload))
        .layer(axum::middleware::from_fn(private_headers))
        .with_state(Arc::new(AttachmentState {
            service,
            uploads: TransferBudget::new(),
        }))
}
async fn private_headers(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let mut response = next.run(request).await;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "private, no-store".parse().unwrap());
    response
        .headers_mut()
        .insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    response
}
#[utoipa::path(post, path = "/api/v1/agents/{id}/attachments", tag = "agents",
    params(("id" = String, Path), ("name" = String, Query), ("Idempotency-Key" = String, Header)),
    request_body(content = String, content_type = "application/octet-stream"),
    responses((status = 201, body = AgentAttachmentView), (status = 400, description = "Invalid upload metadata or incomplete body"), (status = 404, description = "Owner Agent not found"), (status = 409, description = "Agent unavailable or upload conflict"), (status = 413, description = "Maximum 20 MiB per file"), (status = 429, description = "Upload capacity busy"), (status = 503, description = "Runtime upload unavailable")))]
pub(crate) async fn upload(
    State(state): State<Arc<AttachmentState>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    Path(id): Path<String>,
    key: IdempotencyKey,
    params: Result<Query<AttachmentParams>, axum::extract::rejection::QueryRejection>,
    request: axum::extract::Request,
) -> Response {
    let (parts, body) = request.into_parts();
    let headers = parts.headers;
    let (key, Query(params)) = match attachment_request_metadata(key.into_required_value(), params) {
        Ok(metadata) => metadata,
        Err(AttachmentMetadataRefusal::Key(error)) => return error.into_response(),
        Err(AttachmentMetadataRefusal::Query) => {
            return AttachmentProblem(AttachmentError::Invalid).into_response();
        }
    };
    let media = match single_header(&headers, header::CONTENT_TYPE) {
        Ok(media) => media,
        Err(error) => return error.into_response(),
    };
    let Some(media) =
        attachment_media_type(media, headers.contains_key(header::CONTENT_ENCODING))
    else {
        return AttachmentProblem(AttachmentError::Invalid).into_response();
    };
    let expected = match single_header(&headers, header::CONTENT_LENGTH) {
        Ok(Some(v)) => match attachment_declared_length(MAX_ATTACHMENT_BYTES, v.parse::<usize>()) {
            Ok(length) => Some(length),
            Err(AttachmentLengthRefusal::TooLarge) => {
                return AttachmentProblem(AttachmentError::TooLarge).into_response();
            }
            Err(AttachmentLengthRefusal::Invalid) => {
                return AttachmentProblem(AttachmentError::Invalid).into_response();
            }
        },
        Ok(None) => body
            .size_hint()
            .exact()
            .and_then(|size| usize::try_from(size).ok()),
        Err(e) => return e.into_response(),
    };
    let admission = match state
        .service
        .admit(
            &caller,
            resource.as_ref().map(|r| &r.context),
            resource
                .as_ref()
                .and_then(|r| r.credential.as_ref())
                .map(DelegatedCredential::value),
            &AgentId(id),
            AttachmentMetadata {
                key: &key,
                name: &params.name,
                media_type: media,
            },
        )
        .await
    {
        Ok(a) => a,
        Err(e) => return AttachmentProblem(e).into_response(),
    };
    let Some(_permit) = state.uploads.acquire(expected, MAX_ATTACHMENT_BYTES).await else {
        return super::problem_response(
            StatusCode::TOO_MANY_REQUESTS,
            super::problem_document(
                StatusCode::TOO_MANY_REQUESTS,
                "attachment_capacity",
                "Uploads are busy. Retry with the same Idempotency-Key.",
                "attachment_capacity",
            ),
        );
    };
    // Deliberately consume Body directly under this route's own hard bound. The
    // global JSON extractor limit stays 2 MiB for every ordinary endpoint.
    let observed = tokio::time::timeout(Duration::from_secs(45), read_body(body, expected)).await;
    let bytes = match attachment_upload_body(observed) {
        Ok(bytes) => bytes,
        Err(AttachmentBodyRefusal::Framing(error)) => return error.into_response(),
        Err(AttachmentBodyRefusal::TimedOut) => {
            return super::problem_response(
                StatusCode::REQUEST_TIMEOUT,
                super::problem_document(
                    StatusCode::REQUEST_TIMEOUT,
                    "attachment_timeout",
                    "Upload body did not complete within 45 seconds.",
                    "attachment_timeout",
                ),
            )
        }
    };
    match state.service.upload(admission, bytes).await {
        Ok(a) => (StatusCode::CREATED, Json(AgentAttachmentView::from(a))).into_response(),
        Err(e) => AttachmentProblem(e).into_response(),
    }
}
// formal: core — Refuse a repeated field before decoding and retain the first observed value. | attachment_upload_rules::attachment_header
fn single_header(
    headers: &HeaderMap,
    name: header::HeaderName,
) -> Result<Option<&str>, AttachmentProblem> {
    let mut values = headers.get_all(name).iter();
    let first = values.next();
    attachment_header(first, values.next().is_some())
        .map_err(|()| AttachmentProblem(AttachmentError::Invalid))?
        .map(|v| {
            v.to_str()
                .map_err(|_| AttachmentProblem(AttachmentError::Invalid))
        })
        .transpose()
}
// formal: core — Apply the chunk limit and exact final byte count before returning the complete attachment body. | attachment_upload_rules::attachment_chunk
async fn read_body(body: Body, expected: Option<usize>) -> Result<Vec<u8>, AttachmentProblem> {
    let mut stream = body.into_data_stream();
    let mut bytes = Vec::with_capacity(expected.unwrap_or(0).min(MAX_ATTACHMENT_BYTES));
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| AttachmentProblem(AttachmentError::Invalid))?;
        match attachment_chunk(MAX_ATTACHMENT_BYTES, expected, bytes.len(), chunk.len()) {
            AttachmentChunk::Accept => {}
            AttachmentChunk::TooLarge => {
                return Err(AttachmentProblem(AttachmentError::TooLarge));
            }
            AttachmentChunk::WrongLength => {
                return Err(AttachmentProblem(AttachmentError::Invalid));
            }
        }
        bytes.extend_from_slice(&chunk);
    }
    if !attachment_body_complete(expected, bytes.len()) {
        return Err(AttachmentProblem(AttachmentError::Invalid));
    }
    Ok(bytes)
}
#[derive(Debug)]
struct AttachmentProblem(AttachmentError);
impl IntoResponse for AttachmentProblem {
    // formal: core — Preserve delegated errors or render the exact attachment problem. | attachment_upload_rules::attachment_failure
    fn into_response(self) -> Response {
        let failure = match self.0 {
            AttachmentError::Access(error) => AttachmentFailure::Access(error),
            AttachmentError::RuntimeCapacity(error) => AttachmentFailure::Capacity(error),
            AttachmentError::Invalid => AttachmentFailure::Invalid,
            AttachmentError::TooLarge => AttachmentFailure::TooLarge,
            AttachmentError::NotReady => AttachmentFailure::NotReady,
            AttachmentError::Unsupported => AttachmentFailure::Unsupported,
            AttachmentError::Conflict => AttachmentFailure::Conflict,
            AttachmentError::Unavailable => AttachmentFailure::Unavailable,
        };
        match attachment_failure(failure) {
            AttachmentReply::Access(error) => {
                super::resource_access_problem::ResourceProblem(error).into_response()
            }
            AttachmentReply::Capacity(error) => super::problems::runtime_capacity(error),
            AttachmentReply::Problem(status, code, detail) => {
                let status = StatusCode::from_u16(status).expect("valid HTTP attachment status");
                super::problem_response(status, super::problem_document(status, code, detail, code))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn binary_body_enforces_actual_size_and_rejects_partial_reads() {
        assert_eq!(
            read_body(Body::from(vec![0, 255, 7]), Some(3))
                .await
                .unwrap(),
            [0, 255, 7]
        );
        assert!(read_body(Body::from("partial"), Some(8)).await.is_err());
        assert!(read_body(Body::from("understated"), Some(1)).await.is_err());
        assert!(
            read_body(Body::from(vec![0; MAX_ATTACHMENT_BYTES + 1]), None)
                .await
                .is_err()
        );
        let stream = futures_util::stream::iter([
            Ok::<_, std::io::Error>(axum::body::Bytes::from_static(b"partial")),
            Err(std::io::Error::other("closed")),
        ]);
        assert!(read_body(Body::from_stream(stream), None).await.is_err());
        assert!(read_body(Body::empty(), Some(0)).await.unwrap().is_empty());
    }
}
