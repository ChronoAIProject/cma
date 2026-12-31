use axum::{
    extract::{Path, Query},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use layer2_core::resource_access::{
    execution::ExecutionError,
    revocations::{ResourceRevocations, RevocationStage, RevocationStatus},
    ResourceAccessService, ResourceSelector, ShareChange, ShareCommand,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use utoipa::ToSchema;

use super::{
    idempotency::{IdempotencyKey, RequestBody},
    resource_access_shapes::*,
    BodyProblem,
};
use crate::{
    release_rules::{
        revocation_admission, revocation_link_allowed, revocation_parts, share_action,
        RevocationAdmissionError, RevocationPartsError, ShareAction,
    },
    revocation_read_rules::{
        revocation_read_query, revocation_read_service, revocation_reference, RevocationReadError,
        RevocationResource,
    },
    AuthenticatedResourceCaller,
};

pub(super) type Revocations = Extension<Arc<dyn ResourceRevocations>>;

#[derive(Serialize, ToSchema)]
pub(crate) struct RevocationReferenceView {
    operation_id: String,
    kind: String,
    id: String,
    share_id: String,
    expected_revision: u64,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct RevocationAwareSuccess<T> {
    #[serde(flatten)]
    value: T,
    /// Original status identity. A successful access change does not prove external effects ended.
    #[serde(skip_serializing_if = "Option::is_none")]
    revocation: Option<RevocationReferenceView>,
}

// formal: core — Retain the original status operation, resource, share identity and revision on a successful change. | revocation_read_rules::revocation_reference
pub(super) fn completed<T: Serialize>(status: &RevocationStatus, value: T) -> Response {
    let reference = revocation_reference(
        match &status.selector {
            ResourceSelector::Agent { agent_id } => RevocationResource::Agent(agent_id.as_str()),
            ResourceSelector::Sandbox { sandbox_id } => {
                RevocationResource::Sandbox(sandbox_id.as_str())
            }
        },
        &status.operation_id,
        &status.share_id,
        status.expected_revision,
    );
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(RevocationAwareSuccess {
            value,
            revocation: Some(RevocationReferenceView {
                operation_id: reference.operation.clone(),
                kind: reference.kind.into(),
                id: reference.identity.into(),
                share_id: reference.share.clone(),
                expected_revision: reference.revision,
            }),
        }),
    )
        .into_response()
}

pub(super) fn routes() -> Router<Arc<ResourceAccessService>> {
    Router::new()
        .route("/api/v1/resource-revocations", post(create))
        .route("/api/v1/resource-revocations/{operation_id}", get(status))
}

/// Install only when composition has verified complete participant coverage.
pub fn resource_access_router_with_revocations(
    access: Arc<ResourceAccessService>,
    revocations: Arc<dyn ResourceRevocations>,
) -> Router {
    super::resource_access::resource_access_router(access).layer(Extension(revocations))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct RevocationBody {
    pub kind: String,
    pub id: String,
    pub share_id: String,
    pub expected_revision: u64,
    pub change: RevocationChange,
}
#[derive(Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum RevocationChange {
    Revoke,
    SetMode { mode: ShareModeView },
}
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct RevocationQuery {
    pub kind: String,
    pub id: String,
}
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RevocationStateView {
    Pending,
    EvidenceReceived,
    Effective,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct RevocationStatusView {
    operation_id: String,
    selector: ResourceSelectorView,
    share_id: String,
    expected_revision: u64,
    state: RevocationStateView,
    participants: u32,
    stopped: u32,
    /// Submitted external effects without a terminal observation. Effective does not imply rollback.
    unresolved_effects: u32,
    deadline_unix_ms: u64,
    /// A missed deadline is an incomplete outcome, never evidence that access was removed.
    deadline_exceeded: bool,
    receipt: Option<ShareReceiptView>,
}
impl From<RevocationStatus> for RevocationStatusView {
    // formal: no decision — Project every status field and the exact stage and receipt tags into their wire fields.
    fn from(value: RevocationStatus) -> Self {
        Self {
            operation_id: value.operation_id,
            selector: value.selector.into(),
            share_id: value.share_id,
            expected_revision: value.expected_revision,
            state: match value.stage {
                RevocationStage::Pending => RevocationStateView::Pending,
                RevocationStage::EvidenceReceived => RevocationStateView::EvidenceReceived,
                RevocationStage::Effective => RevocationStateView::Effective,
            },
            participants: value.participants,
            stopped: value.stopped,
            unresolved_effects: value.unresolved_effects,
            deadline_unix_ms: value.deadline_unix_ms,
            deadline_exceeded: value.deadline_exceeded,
            receipt: value.receipt.map(Into::into),
        }
    }
}

// formal: core — Project the exact execution refusal to the fixed public problem and original-key retry guidance. | refusal_rules::revocation_refusal
pub(super) fn problem(error: ExecutionError) -> Response {
    use crate::refusal_rules::{revocation_refusal, RevocationRefusal};
    let reason = match error {
        ExecutionError::AuthorityChanged => RevocationRefusal::AuthorityChanged,
        ExecutionError::IdempotencyConflict => RevocationRefusal::IdempotencyConflict,
        ExecutionError::Closing { .. } => RevocationRefusal::Closing,
        ExecutionError::Capacity => RevocationRefusal::Capacity,
        ExecutionError::Disabled => RevocationRefusal::Disabled,
        ExecutionError::EvidenceMismatch => RevocationRefusal::EvidenceMismatch,
        ExecutionError::Corrupt => RevocationRefusal::Corrupt,
        ExecutionError::Unknown => RevocationRefusal::Unknown,
        ExecutionError::Unavailable => RevocationRefusal::Unavailable,
        ExecutionError::Protocol(_) => RevocationRefusal::Protocol,
    };
    let (status, slug, detail, code) = revocation_refusal(reason);
    let status = StatusCode::from_u16(status).expect("reviewed revocation status");
    super::problem_response(status, super::problem_document(status, slug, detail, code))
}

// formal: core — Build the status link only if the actual operation identifier meets the hexadecimal format. | release_rules::revocation_link_allowed
pub(super) fn pending(value: &RevocationStatus) -> Response {
    let status = StatusCode::CONFLICT;
    let mut response = super::problem_response(
        status,
        super::problem_document(
            status,
            "resource_revocation_pending",
            "Revocation is pending. Access removal has not been confirmed.",
            "resource_revocation_pending",
        ),
    );
    let (kind, id) = match &value.selector {
        ResourceSelector::Agent { agent_id } => ("agent", agent_id.as_str()),
        ResourceSelector::Sandbox { sandbox_id } => ("sandbox", sandbox_id.as_str()),
    };
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("kind", kind)
        .append_pair("id", id)
        .finish();
    if revocation_link_allowed(value.operation_id.as_bytes()) {
        if let Ok(link) = HeaderValue::from_str(&format!(
            "</api/v1/resource-revocations/{}?{query}>; rel=\"status\"",
            value.operation_id,
        )) {
            response.headers_mut().insert(header::LINK, link);
        }
    }
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[utoipa::path(post, path="/api/v1/resource-revocations", tag="resource-access",
    params(("Idempotency-Key"=String, Header)), request_body=RevocationBody,
    responses((status=202,body=RevocationStatusView),(status=400,body=super::ProblemDocument,content_type="application/problem+json"),(status=401,body=super::ProblemDocument,content_type="application/problem+json"),(status=422,body=super::ProblemDocument,content_type="application/problem+json"),(status=429,body=super::ProblemDocument,content_type="application/problem+json"),(status=404,body=super::ProblemDocument,content_type="application/problem+json"),(status=409,body=super::ProblemDocument,content_type="application/problem+json"),(status=503,body=super::ProblemDocument,content_type="application/problem+json")))]
// formal: core — Preserve body/key refusal order, delegate selector validation, admit the share and revision, and pass the typed change with the original identity. | release_rules::revocation_admission
pub(crate) async fn create(
    revocations: Option<Revocations>,
    caller: AuthenticatedResourceCaller,
    key: IdempotencyKey,
    body: Result<RequestBody<RevocationBody>, BodyProblem>,
) -> Response {
    let (body, key) = match revocation_parts(
        body.and_then(|body| body.into_parts().0),
        key.into_required_value(),
    ) {
        Ok(parts) => parts,
        Err(RevocationPartsError::Body(error)) => return error.into_response(),
        Err(RevocationPartsError::Key(error)) => return error.into_response(),
    };
    let selector = match super::resource_access::selector(&body.kind, body.id) {
        Ok(value) => value,
        Err(error) => return error.into_response(),
    };
    let Extension(service) =
        match revocation_admission(revocations, &body.share_id, body.expected_revision) {
            Ok(service) => service,
            Err(RevocationAdmissionError::Invalid) => {
                return super::resource_access_problem::ResourceProblem(
                    layer2_core::resource_access::ResourceAccessStoreError::Invalid.into(),
                )
                .into_response()
            }
            Err(RevocationAdmissionError::Unavailable) => return problem(ExecutionError::Disabled),
        };
    match service
        .request(
            &caller.context,
            caller.credential.as_ref().map(|c| c.value()),
            ShareCommand {
                selector,
                change: match share_action(
                    body.share_id,
                    match body.change {
                        RevocationChange::Revoke => None,
                        RevocationChange::SetMode { mode } => Some(mode),
                    },
                ) {
                    ShareAction::Revoke(share_id) => ShareChange::Revoke { share_id },
                    ShareAction::SetMode(share_id, mode) => ShareChange::SetMode {
                        share_id,
                        mode: mode.into(),
                    },
                },
                expected_share_revision: Some(body.expected_revision),
                idempotency_key: key,
            },
        )
        .await
    {
        Ok(value) => (
            StatusCode::ACCEPTED,
            [(header::CACHE_CONTROL, "no-store")],
            Json(RevocationStatusView::from(value)),
        )
            .into_response(),
        Err(error) => problem(error),
    }
}

#[utoipa::path(get, path="/api/v1/resource-revocations/{operation_id}", tag="resource-access",
    params(("operation_id"=String, Path),("kind"=String, Query),("id"=String, Query)),
    responses((status=200,body=RevocationStatusView),(status=400,body=super::ProblemDocument,content_type="application/problem+json"),(status=401,body=super::ProblemDocument,content_type="application/problem+json"),(status=404,body=super::ProblemDocument,content_type="application/problem+json"),(status=503,body=super::ProblemDocument,content_type="application/problem+json")))]
// formal: core — Hide a malformed status query, apply selector refusal before service availability, and read the original status coordinates. | revocation_read_rules::revocation_read_service
pub(crate) async fn status(
    revocations: Option<Revocations>,
    caller: AuthenticatedResourceCaller,
    Path(operation): Path<String>,
    query: Result<Query<RevocationQuery>, axum::extract::rejection::QueryRejection>,
) -> Response {
    let Some(Query(query)) = revocation_read_query(query) else {
        return problem(ExecutionError::AuthorityChanged);
    };
    let (selector, Extension(service)) = match revocation_read_service(
        super::resource_access::selector(&query.kind, query.id),
        revocations,
    ) {
        Ok(parts) => parts,
        Err(RevocationReadError::Selector(error)) => return error.into_response(),
        Err(RevocationReadError::Disabled) => return problem(ExecutionError::Disabled),
    };
    match service
        .status(
            &caller.context,
            caller.credential.as_ref().map(|c| c.value()),
            &selector,
            &operation,
        )
        .await
    {
        Ok(value) => (
            [(header::CACHE_CONTROL, "no-store")],
            Json(RevocationStatusView::from(value)),
        )
            .into_response(),
        Err(error) => problem(error),
    }
}

#[derive(utoipa::OpenApi)]
#[openapi(
    paths(create, status),
    components(schemas(
        RevocationBody,
        RevocationChange,
        RevocationStatusView,
        RevocationStateView,
        RevocationQuery,
    ))
)]
struct ApiDoc;
pub(super) fn document() -> utoipa::openapi::OpenApi {
    use utoipa::OpenApi as _;
    ApiDoc::openapi()
}
