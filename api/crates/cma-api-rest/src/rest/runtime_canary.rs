//! Protected operator consent and owner redemption for exact runtime canaries.

use std::sync::Arc;

use async_trait::async_trait;
use axum::{
    extract::{rejection::JsonRejection, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{post, put},
    Extension, Json, Router,
};
use layer2_core::{
    resource_access::CallerContext,
    Caller, Capability, SubjectId,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::{
    idempotency::IdempotencyKey,
    problems::{problem_document, problem_response},
    AgentLifecycleCreateReceipt,
};
use crate::{resource_auth::allows_owner_redemption, AuthenticatedCaller};

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CanaryPolicyRequest {
    pub expected_revision: i64,
    pub open: bool,
}

#[derive(Serialize, ToSchema)]
pub struct CanaryPolicyView {
    pub revision: i64,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CanaryGrantRequest {
    #[schema(value_type = String)]
    pub owner: SubjectId,
    pub release_key: String,
    pub expected_revision: i64,
    pub policy_revision: i64,
    pub consent_sha256: String,
    pub expires_at: String,
}

#[derive(Serialize, ToSchema)]
pub struct CanaryGrantView {
    pub grant_id: String,
    pub revision: i64,
    pub policy_revision: i64,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CanaryRevokeRequest {
    #[schema(value_type = String)]
    pub owner: SubjectId,
    pub release_key: String,
    pub grant_id: String,
    pub expected_revision: i64,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CanaryRedeemRequest {
    pub grant_id: String,
    pub release_key: String,
    pub policy_revision: i64,
    pub name: String,
    pub initial_message: String,
}

mod admission;
mod problem;
#[doc(hidden)]
pub use admission::plan_runtime_operator;
pub use problem::CanaryRefusal;

// formal: core — Obtain the verified ConfigurePlatform decision and the parsed Axum request for the pure plan. | rest::runtime_canary::admission::plan_runtime_operator
pub(super) fn operator_request<T>(
    caller: &Caller,
    body: Result<Json<T>, JsonRejection>,
) -> Result<T, CanaryRefusal> {
    let may_configure = caller.require(Capability::ConfigurePlatform).is_ok();
    plan_runtime_operator(may_configure, body.ok().map(|Json(request)| request))
}

impl IntoResponse for CanaryRefusal {
    // formal: core — Convert the proved HTTP status and render the exact Axum problem response. | rest::runtime_canary::problem::CanaryRefusal::metadata
    fn into_response(self) -> Response {
        let (status, slug, detail, code) = self.metadata();
        let status = StatusCode::from_u16(status).expect("reviewed runtime canary refusal status");
        problem_response(status, problem_document(status, slug, detail, code))
    }
}

#[async_trait]
pub trait RuntimeCanaryService: Send + Sync {
    async fn configure(
        &self,
        request: CanaryPolicyRequest,
    ) -> Result<CanaryPolicyView, CanaryRefusal>;
    async fn grant(&self, request: CanaryGrantRequest) -> Result<CanaryGrantView, CanaryRefusal>;
    async fn revoke(&self, request: CanaryRevokeRequest) -> Result<CanaryGrantView, CanaryRefusal>;
    async fn redeem(
        &self,
        context: &CallerContext,
        key: &str,
        request: CanaryRedeemRequest,
    ) -> Result<AgentLifecycleCreateReceipt, CanaryRefusal>;
}

pub fn runtime_canary_router(service: Arc<dyn RuntimeCanaryService>) -> Router {
    Router::new()
        .route("/api/v1/admin/runtime-canary-policy", put(configure))
        .route("/api/v1/admin/runtime-canary-grants", post(grant))
        .route("/api/v1/admin/runtime-canary-grants/revoke", post(revoke))
        .route("/api/v1/runtime-canary-redemptions", post(redeem))
        .with_state(service)
}

#[utoipa::path(
    put, path = "/api/v1/admin/runtime-canary-policy", tag = "administration", request_body = CanaryPolicyRequest,
    description = "Set canary admission using the latest policy revision. Revision zero creates the first policy.",
    responses(
        (status = 200, body = CanaryPolicyView),
        (status = 403, body = crate::rest::ProblemDocument, content_type = "application/problem+json"),
        (status = 409, body = crate::rest::ProblemDocument, content_type = "application/problem+json"),
        (status = 422, body = crate::rest::ProblemDocument, content_type = "application/problem+json"),
        (status = 503, body = crate::rest::ProblemDocument, content_type = "application/problem+json"),
        (status = 401, body = crate::rest::ProblemDocument, content_type = "application/problem+json"),
    ),
)]
// formal: core — Dispatch the exact authorized Axum request to the runtime service. | rest::runtime_canary::admission::plan_runtime_operator
pub(crate) async fn configure(
    State(service): State<Arc<dyn RuntimeCanaryService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    body: Result<Json<CanaryPolicyRequest>, JsonRejection>,
) -> Result<Json<CanaryPolicyView>, CanaryRefusal> {
    let request = operator_request(&caller, body)?;
    service.configure(request).await.map(Json)
}

#[utoipa::path(
    post, path = "/api/v1/admin/runtime-canary-grants", tag = "administration", request_body = CanaryGrantRequest,
    description = "Issue one time-limited grant for the owner and exact catalog release. Repeat the issuance body to recover its original receipt while the slot is retained. The consent hash records the owner's approval.",
    responses(
        (status = 201, body = CanaryGrantView),
        (status = 403, body = crate::rest::ProblemDocument, content_type = "application/problem+json"),
        (status = 409, body = crate::rest::ProblemDocument, content_type = "application/problem+json"),
        (status = 422, body = crate::rest::ProblemDocument, content_type = "application/problem+json"),
        (status = 503, body = crate::rest::ProblemDocument, content_type = "application/problem+json"),
        (status = 401, body = crate::rest::ProblemDocument, content_type = "application/problem+json"),
    ),
)]
// formal: core — Dispatch the exact authorized Axum request to the runtime service. | rest::runtime_canary::admission::plan_runtime_operator
pub(crate) async fn grant(
    State(service): State<Arc<dyn RuntimeCanaryService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    body: Result<Json<CanaryGrantRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<CanaryGrantView>), CanaryRefusal> {
    let request = operator_request(&caller, body)?;
    let grant = service.grant(request).await?;
    Ok((StatusCode::CREATED, Json(grant)))
}

#[utoipa::path(
    post, path = "/api/v1/admin/runtime-canary-grants/revoke", tag = "administration", request_body = CanaryRevokeRequest,
    description = "Revoke an unconsumed stored grant at the expected revision, including after a catalog change. An accepted redemption keeps running.",
    responses(
        (status = 200, body = CanaryGrantView),
        (status = 403, body = crate::rest::ProblemDocument, content_type = "application/problem+json"),
        (status = 409, body = crate::rest::ProblemDocument, content_type = "application/problem+json"),
        (status = 422, body = crate::rest::ProblemDocument, content_type = "application/problem+json"),
        (status = 503, body = crate::rest::ProblemDocument, content_type = "application/problem+json"),
        (status = 401, body = crate::rest::ProblemDocument, content_type = "application/problem+json"),
    ),
)]
// formal: core — Dispatch the exact authorized Axum request to the runtime service. | rest::runtime_canary::admission::plan_runtime_operator
pub(crate) async fn revoke(
    State(service): State<Arc<dyn RuntimeCanaryService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    body: Result<Json<CanaryRevokeRequest>, JsonRejection>,
) -> Result<Json<CanaryGrantView>, CanaryRefusal> {
    let request = operator_request(&caller, body)?;
    service.revoke(request).await.map(Json)
}

#[utoipa::path(
    post, path = "/api/v1/runtime-canary-redemptions", tag = "agents", request_body = CanaryRedeemRequest,
    description = "Redeem a grant for the authenticated owner. On an uncertain response, retry the same body and key to recover the original operation.",
    params(("Idempotency-Key" = String, Header, description = "Replay key for this owner's consent")),
    responses(
        (status = 400, body = crate::rest::ProblemDocument, content_type = "application/problem+json"),
        (status = 202, body = AgentLifecycleCreateReceipt),
        (status = 403, body = crate::rest::ProblemDocument, content_type = "application/problem+json"),
        (status = 409, body = crate::rest::ProblemDocument, content_type = "application/problem+json"),
        (status = 422, body = crate::rest::ProblemDocument, content_type = "application/problem+json"),
        (status = 503, body = crate::rest::ProblemDocument, content_type = "application/problem+json"),
        (status = 401, body = crate::rest::ProblemDocument, content_type = "application/problem+json"),
    ),
)]
// formal: core — Resolve Axum credentials and require route capabilities before the proved owner gate and service call. | request_rules::owner_redemption_allowed
pub(super) async fn redeem(
    State(service): State<Arc<dyn RuntimeCanaryService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    context: Option<Extension<CallerContext>>,
    key: IdempotencyKey,
    body: Result<Json<CanaryRedeemRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<AgentLifecycleCreateReceipt>), Response> {
    caller
        .require(Capability::UseOwnSandboxes)
        .map_err(|_| CanaryRefusal::Forbidden.into_response())?;
    caller
        .require(Capability::CreateSandbox)
        .map_err(|_| CanaryRefusal::Forbidden.into_response())?;
    let Extension(context) = context.ok_or_else(|| CanaryRefusal::Forbidden.into_response())?;
    if !allows_owner_redemption(&context, &caller) {
        return Err(CanaryRefusal::Forbidden.into_response());
    }
    let key = key
        .into_required_value()
        .map_err(IntoResponse::into_response)?;
    let Json(request) = body.map_err(|_| CanaryRefusal::Invalid.into_response())?;
    let receipt = service
        .redeem(&context, &key, request)
        .await
        .map_err(IntoResponse::into_response)?;
    Ok((StatusCode::ACCEPTED, Json(receipt)))
}

pub(super) fn document() -> utoipa::openapi::OpenApi {
    use utoipa::OpenApi as _;

    #[derive(utoipa::OpenApi)]
    #[openapi(paths(configure, grant, revoke, redeem))]
    struct RuntimeCanaryApi;

    RuntimeCanaryApi::openapi()
}
