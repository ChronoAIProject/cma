use super::super::conversation_json::json;
use super::*;
use crate::document_read_rules::{
    document_read_inputs, document_revision_cursor, DocumentReadInputError,
};
use axum::extract::{Path, Query};
use layer2_core::document_artifacts as core;
use serde::Deserialize;

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct PageParams {
    limit: Option<u16>,
    cursor: Option<String>,
}
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct SourceParams {
    revision: Option<u64>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecipientQuery {
    q: String,
}

#[utoipa::path(get,path="/api/v1/documents",tag="documents",params(("limit"=Option<u16>,Query),("cursor"=Option<String>,Query),("scope"=Option<String>,Query),("q"=Option<String>,Query)),responses((status=200,body=DocumentPage),(status=400,description="Invalid document request, JSON or idempotency key",body=super::super::ProblemDocument,content_type="application/problem+json"),(status=401,description="Authenticated subject required",body=super::super::ProblemDocument,content_type="application/problem+json"),(status=404,description="Document unavailable to this caller",body=super::super::ProblemDocument,content_type="application/problem+json"),(status=503,description="Document storage unavailable",body=super::super::ProblemDocument,content_type="application/problem+json")))]
// formal: core — Preserve the exact decoded document query or refuse before reading. | document_read_rules::document_observation
pub(crate) async fn list(
    State(service): State<Arc<DocumentService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    query: Result<Query<core::DocumentQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Response, DocumentProblem> {
    let Query(query) = decoded_query(query)?;
    Ok(json(service.list(&caller, &query).await?))
}
#[utoipa::path(get,path="/api/v1/documents/{id}",tag="documents",params(("id"=String,Path),("X-CMA-Document-Share-Token"=Option<String>,Header)),responses((status=200,body=DocumentView),(status=400,description="Invalid document request, JSON or idempotency key",body=super::super::ProblemDocument,content_type="application/problem+json"),(status=401,description="Authenticated subject required",body=super::super::ProblemDocument,content_type="application/problem+json"),(status=404,description="Document unavailable to this caller",body=super::super::ProblemDocument,content_type="application/problem+json"),(status=503,description="Document storage unavailable",body=super::super::ProblemDocument,content_type="application/problem+json")))]
// formal: core — Apply the exact optional token before submitting the document read. | deletion_rules::document_token_allowed
pub(crate) async fn read(
    State(service): State<Arc<DocumentService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<core::DocumentView>, DocumentProblem> {
    Ok(Json(
        service.read(&caller, &id, share_token(&headers)?).await?,
    ))
}
#[utoipa::path(get,path="/api/v1/documents/{id}/source",tag="documents",params(("id"=String,Path),("revision"=Option<u64>,Query),("X-CMA-Document-Share-Token"=Option<String>,Header)),responses((status=200,body=DocumentSource),(status=400,description="Invalid document request, JSON or idempotency key",body=super::super::ProblemDocument,content_type="application/problem+json"),(status=401,description="Authenticated subject required",body=super::super::ProblemDocument,content_type="application/problem+json"),(status=404,description="Document unavailable to this caller",body=super::super::ProblemDocument,content_type="application/problem+json"),(status=503,description="Document storage unavailable",body=super::super::ProblemDocument,content_type="application/problem+json")))]
// formal: core — Apply query decoder refusal before token refusal and retain both admitted values. | document_read_rules::document_read_inputs
pub(crate) async fn source(
    State(service): State<Arc<DocumentService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
    headers: HeaderMap,
    query: Result<Query<SourceParams>, axum::extract::rejection::QueryRejection>,
) -> Result<Json<core::DocumentSource>, DocumentProblem> {
    let (Query(query), token) = query_and_token(query, &headers)?;
    Ok(Json(
        service.source(&caller, &id, token, query.revision).await?,
    ))
}
#[utoipa::path(get,path="/api/v1/documents/{id}/revisions",tag="documents",params(("id"=String,Path),("limit"=Option<u16>,Query),("cursor"=Option<String>,Query),("X-CMA-Document-Share-Token"=Option<String>,Header)),responses((status=200,body=DocumentRevisionPage),(status=400,description="Invalid document request, JSON or idempotency key",body=super::super::ProblemDocument,content_type="application/problem+json"),(status=401,description="Authenticated subject required",body=super::super::ProblemDocument,content_type="application/problem+json"),(status=404,description="Document unavailable to this caller",body=super::super::ProblemDocument,content_type="application/problem+json"),(status=503,description="Document storage unavailable",body=super::super::ProblemDocument,content_type="application/problem+json")))]
// formal: core — Preserve the numeric cursor before token validation and use the legacy absent limit. | document_read_rules::document_revision_cursor
pub(crate) async fn revisions(
    State(service): State<Arc<DocumentService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
    headers: HeaderMap,
    query: Result<Query<PageParams>, axum::extract::rejection::QueryRejection>,
) -> Result<Response, DocumentProblem> {
    let Query(query) = decoded_query(query)?;
    let after = document_revision_cursor(query.cursor.as_ref().map(|value| value.parse::<u64>()))
        .ok_or(DocumentProblem(DocumentError::Invalid))?;
    Ok(json(
        service
            .revisions(
                &caller,
                &id,
                share_token(&headers)?,
                after,
                crate::page_limit(query.limit, 25),
            )
            .await?,
    ))
}
#[utoipa::path(get,path="/api/v1/documents/{id}/shares",tag="documents",params(("id"=String,Path)),responses((status=200,body=[DocumentShare]),(status=401,description="Authenticated subject required",body=super::super::ProblemDocument,content_type="application/problem+json"),(status=404,description="Document unavailable to this caller",body=super::super::ProblemDocument,content_type="application/problem+json"),(status=503,description="Document storage unavailable",body=super::super::ProblemDocument,content_type="application/problem+json")))]
// formal: core — Preserve the original document share result or exact domain refusal. | deletion_rules::command_response
pub(crate) async fn shares(
    State(service): State<Arc<DocumentService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
) -> Result<Response, DocumentProblem> {
    let (_, shares) =
        command_response(service.shares(&caller, &id).await, StatusCode::OK.as_u16())?;
    Ok(json(shares))
}
/// Resolve an exact subject first. Other searches return a bounded list of matches.
#[utoipa::path(
    get,
    path = "/api/v1/documents/{id}/share-recipients",
    tag = "documents",
    params(("id" = String, Path), ("q" = String, Query)),
    responses(
        (status = 200, body = [DocumentShareRecipient]),
        (status = 400, description = "Invalid search query", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 401, description = "Authenticated subject required", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 403, description = "Owner account deletion is in progress", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 404, description = "Document unavailable to this caller", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 503, description = "Document storage or recipient directory unavailable", body = super::super::ProblemDocument, content_type = "application/problem+json")
    )
)]
// formal: core — Require the exact decoded recipient query before reading directory data. | document_read_rules::document_observation
pub(crate) async fn share_recipients(
    State(service): State<Arc<DocumentService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
    query: Result<Query<RecipientQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Response, DocumentProblem> {
    let Query(query) = decoded_query(query)?;
    Ok(json(
        service.share_recipients(&caller, &id, &query.q).await?,
    ))
}
#[utoipa::path(get,path="/api/v1/documents/{id}/share-links",tag="documents",params(("id"=String,Path)),responses((status=200,body=[DocumentLink]),(status=401,description="Authenticated subject required",body=super::super::ProblemDocument,content_type="application/problem+json"),(status=404,description="Document unavailable to this caller",body=super::super::ProblemDocument,content_type="application/problem+json"),(status=503,description="Document storage unavailable",body=super::super::ProblemDocument,content_type="application/problem+json")))]
// formal: core — Preserve the original document link result or exact domain refusal. | deletion_rules::command_response
pub(crate) async fn links(
    State(service): State<Arc<DocumentService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
) -> Result<Response, DocumentProblem> {
    let (_, links) = command_response(service.links(&caller, &id).await, StatusCode::OK.as_u16())?;
    Ok(json(links))
}
#[utoipa::path(get,path="/api/v1/documents/{id}/comments",tag="documents",params(("id"=String,Path),("limit"=Option<u16>,Query),("cursor"=Option<String>,Query),("X-CMA-Document-Share-Token"=Option<String>,Header)),responses((status=200,body=DocumentCommentPage),(status=400,description="Invalid document request, JSON or idempotency key",body=super::super::ProblemDocument,content_type="application/problem+json"),(status=401,description="Authenticated subject required",body=super::super::ProblemDocument,content_type="application/problem+json"),(status=404,description="Document unavailable to this caller",body=super::super::ProblemDocument,content_type="application/problem+json"),(status=503,description="Document storage unavailable",body=super::super::ProblemDocument,content_type="application/problem+json")))]
// formal: core — Apply query decoder refusal before token refusal and preserve both supplied values. | document_read_rules::document_read_inputs
pub(crate) async fn comments(
    State(service): State<Arc<DocumentService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
    headers: HeaderMap,
    query: Result<Query<PageParams>, axum::extract::rejection::QueryRejection>,
) -> Result<Response, DocumentProblem> {
    let (Query(query), token) = query_and_token(query, &headers)?;
    Ok(json(
        service
            .comments(
                &caller,
                &id,
                token,
                query.cursor.as_deref(),
                crate::page_limit(query.limit, 25),
            )
            .await?,
    ))
}

// formal: core — Render the first decoder or token refusal without disclosing document data. | document_read_rules::document_read_inputs
fn query_and_token<Q, E>(
    query: Result<Q, E>,
    headers: &HeaderMap,
) -> Result<(Q, Option<&str>), DocumentProblem> {
    match document_read_inputs(query, share_token(headers)) {
        Ok(inputs) => Ok(inputs),
        Err(DocumentReadInputError::Query(_)) => Err(DocumentError::Invalid.into()),
        Err(DocumentReadInputError::Token(error)) => Err(error),
    }
}
