use super::task_acceptance_shapes::TaskAcceptanceView;
use crate::{AuthenticatedCaller, AuthenticatedResourceCaller, DelegatedCredential};
use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use layer2_core::sandbox::answer_deliverables::*;
use layer2_core::AgentId;
use std::sync::Arc;

#[path = "answer_deliverable_shapes.rs"]
mod shapes;
pub(crate) use shapes::*;

#[derive(utoipa::OpenApi)]
#[openapi(
    paths(describe, list, read_item, download, confirm_task_delivery),
    components(schemas(
        DeliverableResourceView,
        DeliverableReferenceView,
        DeliverableDescriptionView,
        DeliverableStatusView,
        AnswerDeliverableView,
        AnswerDeliverablesView,
        AnswerDeliverableReadingView,
    ))
)]
pub(super) struct AnswerDeliverablesApi;

pub fn answer_deliverables_router(service: Arc<AnswerDeliverableService>) -> Router {
    Router::new()
        .route("/api/v1/agents/{id}/deliverable-references", post(describe))
        .route(
            "/api/v1/agents/{id}/answers/{answer_id}/deliverables",
            get(list),
        )
        .route(
            "/api/v1/agents/{id}/answers/{answer_id}/deliverables/{delivery_id}",
            get(read_item),
        )
        .route(
            "/api/v1/agents/{id}/answers/{answer_id}/deliverables/{delivery_id}/download",
            get(download),
        )
        .route(
            "/api/v1/agents/{id}/answers/{answer_id}/deliverables/{delivery_id}/confirmation",
            post(confirm_task_delivery),
        )
        .layer(axum::middleware::from_fn(private_headers))
        .with_state(service)
}

// formal: core — Use the exact timeout outcome and apply the proved privacy fields in order. | answer_deliverable_rules::deliverable_response
async fn private_headers(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    use crate::answer_deliverable_rules::{deliverable_privacy_headers, deliverable_response};

    let observed = tokio::time::timeout(std::time::Duration::from_secs(30), next.run(request)).await;
    let mut response = deliverable_response(observed)
        .unwrap_or_else(|| problem(DeliverableError::Unavailable));
    for (name, value) in deliverable_privacy_headers() {
        response
            .headers_mut()
            .insert(name, axum::http::HeaderValue::from_static(value));
    }
    response
}

// formal: core — Consider each successfully decoded Prefer field in order and recognize only the exact native media member. | preference::exact_prefer_field_matches
fn prefers_native_media(headers: &HeaderMap) -> bool {
    headers.get_all("prefer").iter().any(|value| {
        value.to_str().is_ok_and(|value| {
            crate::exact_prefer_field_matches(value.as_bytes(), b"cma-native-attachment-media")
        })
    })
}

// formal: core — Preserve the original caller and resource credential with the document token result. | answer_deliverable_rules::deliverable_access_fields
fn access<'a>(
    caller: &'a layer2_core::Caller,
    resource: &'a Option<AuthenticatedResourceCaller>,
    headers: &'a HeaderMap,
) -> Result<DeliverableAccess<'a>, super::documents::DocumentProblem> {
    let resource = resource.as_ref().map(|resource| {
        (
            &resource.context,
            resource.credential.as_ref().map(DelegatedCredential::value),
        )
    });
    let fields = crate::answer_deliverable_rules::deliverable_access_fields(
        caller,
        resource,
        super::documents::share_token(headers),
    )?;
    Ok(DeliverableAccess {
        caller: fields.caller,
        context: fields.context,
        credential: fields.credential,
        document_token: fields.document_token,
    })
}

#[utoipa::path(post, path = "/api/v1/agents/{id}/deliverable-references", tag = "agents",
    params(("id" = String, Path), ("X-CMA-Document-Share-Token" = Option<String>, Header),
        ("Prefer" = Option<String>, Header, description = "Use cma-native-attachment-media to request native media types")),
    request_body = DeliverableResourceView,
    responses((status = 200, body = DeliverableDescriptionView), (status = 401, body = super::ProblemDocument),
        (status = 404, body = super::ProblemDocument), (status = 422, body = super::ProblemDocument), (status = 503, body = super::ProblemDocument)))]
pub(crate) async fn describe(
    State(service): State<Arc<AnswerDeliverableService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    Path(agent): Path<String>,
    headers: HeaderMap,
    body: Result<Json<DeliverableResource>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<DeliverableDescription>, Response> {
    let body = body
        .map_err(|error| super::BodyProblem::from(error).into_response())?
        .0;
    let mut description = service
        .describe(
            &access(&caller, &resource, &headers).map_err(IntoResponse::into_response)?,
            &AgentId(agent),
            body,
        )
        .await
        .map_err(problem)?;
    if !prefers_native_media(&headers) {
        description.reference.use_legacy_file_media();
    }
    Ok(Json(description))
}

#[utoipa::path(get, path = "/api/v1/agents/{id}/answers/{answer_id}/deliverables", tag = "agents",
    params(("id" = String, Path), ("answer_id" = String, Path), ("X-CMA-Document-Share-Token" = Option<String>, Header),
        ("Prefer" = Option<String>, Header, description = "Use cma-native-attachment-media to request native media types")),
    responses((status = 200, body = AnswerDeliverablesView), (status = 401, body = super::ProblemDocument),
        (status = 404, body = super::ProblemDocument), (status = 422, body = super::ProblemDocument), (status = 503, body = super::ProblemDocument)))]
pub(crate) async fn list(
    State(service): State<Arc<AnswerDeliverableService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    Path((agent, answer)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Json<AnswerDeliverables>, Response> {
    let mut list = service
        .list(
            &access(&caller, &resource, &headers).map_err(IntoResponse::into_response)?,
            &AgentId(agent),
            sequence(&answer).map_err(problem)?,
        )
        .await
        .map_err(problem)?;
    if !prefers_native_media(&headers) {
        for item in &mut list.items {
            item.reference.use_legacy_file_media();
        }
    }
    Ok(Json(list))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct VerifyParams {
    #[serde(default)]
    verify: bool,
}

#[utoipa::path(get, path = "/api/v1/agents/{id}/answers/{answer_id}/deliverables/{delivery_id}", tag = "agents",
    params(("id" = String, Path), ("answer_id" = String, Path), ("delivery_id" = String, Path),
        ("verify" = Option<bool>, Query), ("X-CMA-Document-Share-Token" = Option<String>, Header),
        ("Prefer" = Option<String>, Header, description = "Use cma-native-attachment-media to request native media types")),
    responses((status = 200, body = AnswerDeliverableReadingView), (status = 401, body = super::ProblemDocument),
        (status = 404, body = super::ProblemDocument), (status = 422, body = super::ProblemDocument), (status = 503, body = super::ProblemDocument)))]
pub(crate) async fn read_item(
    State(service): State<Arc<AnswerDeliverableService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    Path((agent, answer, delivery)): Path<(String, String, String)>,
    query: Result<Query<VerifyParams>, axum::extract::rejection::QueryRejection>,
    headers: HeaderMap,
) -> Result<Json<AnswerDeliverableReading>, Response> {
    let query = query.map_err(|_| problem(DeliverableError::Invalid))?.0;
    let mut reading = service
        .read_item(
            &access(&caller, &resource, &headers).map_err(IntoResponse::into_response)?,
            &AgentId(agent),
            sequence(&answer).map_err(problem)?,
            &delivery,
            query.verify,
        )
        .await
        .map_err(problem)?;
    if !prefers_native_media(&headers) {
        reading.item.reference.use_legacy_file_media();
    }
    Ok(Json(reading))
}

#[utoipa::path(get, path = "/api/v1/agents/{id}/answers/{answer_id}/deliverables/{delivery_id}/download", tag = "agents",
    params(("id" = String, Path), ("answer_id" = String, Path), ("delivery_id" = String, Path), ("X-CMA-Document-Share-Token" = Option<String>, Header),
        ("Prefer" = Option<String>, Header, description = "Use cma-native-attachment-media to request native media types")),
    responses((status = 200, content(
        (Vec<u8> = "application/octet-stream"),
        (Vec<u8> = "text/csv"),
        (Vec<u8> = "application/json"),
        (Vec<u8> = "application/zip"),
        (Vec<u8> = "application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
        (Vec<u8> = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"))),
        (status = 401, body = super::ProblemDocument), (status = 404, body = super::ProblemDocument),
        (status = 409, body = super::ProblemDocument), (status = 422, body = super::ProblemDocument), (status = 503, body = super::ProblemDocument)))]
pub(crate) async fn download(
    State(service): State<Arc<AnswerDeliverableService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    Path((agent, answer, delivery)): Path<(String, String, String)>,
    headers: HeaderMap,
) -> Result<Response, Response> {
    let (reference, bytes) = service
        .download(
            &access(&caller, &resource, &headers).map_err(IntoResponse::into_response)?,
            &AgentId(agent),
            sequence(&answer).map_err(problem)?,
            &delivery,
        )
        .await
        .map_err(problem)?;
    let media_type = match reference.resource {
        DeliverableResource::LiveFile { .. } if prefers_native_media(&headers) => {
            reference.media_type
        }
        _ => "application/octet-stream".to_owned(),
    };
    Ok((
        [
            (header::CONTENT_TYPE, media_type),
            (
                header::CONTENT_DISPOSITION,
                super::agent_filesystem::download_name(&reference.name, &reference.sha256),
            ),
            (header::CONTENT_LENGTH, bytes.len().to_string()),
            (header::ETAG, format!("\"{}\"", reference.sha256)),
        ],
        bytes,
    )
        .into_response())
}

// formal: core — Project the canonical answer sequence into the service's typed refusal. | answer_deliverable_rules::answer_event_sequence
fn sequence(answer: &str) -> Result<u64, DeliverableError> {
    crate::answer_deliverable_rules::answer_event_sequence(answer.as_bytes())
        .ok_or(DeliverableError::Invalid)
}

#[derive(serde::Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct TaskDeliveryConfirmation {
    task_id: String,
}

#[utoipa::path(post, path = "/api/v1/agents/{id}/answers/{answer_id}/deliverables/{delivery_id}/confirmation", tag = "agents",
    params(("id" = String, Path), ("answer_id" = String, Path), ("delivery_id" = String, Path),
        ("X-CMA-Document-Share-Token" = Option<String>, Header)),
    request_body = TaskDeliveryConfirmation,
    responses((status = 200, body = TaskAcceptanceView), (status = 401, body = super::ProblemDocument),
        (status = 404, body = super::ProblemDocument), (status = 422, body = super::ProblemDocument),
        (status = 503, body = super::ProblemDocument)))]
// formal: core — Carry the exact validated task ID into the confirmation service before admitting any command. | answer_deliverable_rules::delivery_task_identifier
pub(crate) async fn confirm_task_delivery(
    State(service): State<Arc<AnswerDeliverableService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    Path((agent, answer, delivery)): Path<(String, String, String)>,
    headers: HeaderMap,
    body: Result<Json<TaskDeliveryConfirmation>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<TaskAcceptanceView>, Response> {
    let Json(body) = body.map_err(|error| super::BodyProblem::from(error).into_response())?;
    let task_id = crate::answer_deliverable_rules::delivery_task_identifier(body.task_id)
        .ok_or_else(|| problem(DeliverableError::Invalid))?;
    let task = service
        .confirm_task_delivery(
            &access(&caller, &resource, &headers).map_err(IntoResponse::into_response)?,
            &AgentId(agent),
            &layer2_core::ids::AgentCommandId(task_id),
            sequence(&answer).map_err(problem)?,
            &delivery,
        )
        .await
        .map_err(problem)?;
    Ok(Json(task.into()))
}

fn problem(error: DeliverableError) -> Response {
    let (status, code) = match error {
        DeliverableError::Answer(
            layer2_core::sandbox::AgentReadError::AnswerPreparationRequired,
        ) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "answer_preparation_required",
        ),
        DeliverableError::Answer(error) => {
            return super::instance_problem::InstanceProblem::from(error).into_response()
        }
        DeliverableError::Artifact(error) => {
            return super::resource_access_problem::ResourceProblem(error).into_response()
        }
        DeliverableError::Invalid => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_deliverable_reference",
        ),
        DeliverableError::NotFound => (StatusCode::NOT_FOUND, "deliverable_not_found"),
        DeliverableError::Changed => (StatusCode::CONFLICT, "deliverable_changed"),
        DeliverableError::Unavailable => {
            (StatusCode::SERVICE_UNAVAILABLE, "deliverable_unavailable")
        }
        DeliverableError::Document(error) => {
            return super::documents::DocumentProblem::from(error).into_response()
        }
        DeliverableError::File(error) => {
            return super::agent_filesystem::FileProblem::from(error).into_response()
        }
    };
    super::problem_response(
        status,
        super::problem_document(status, code, &error.to_string(), code),
    )
}
