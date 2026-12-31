//! Owner-only deletion acceptance and privacy-safe progress receipts.
use std::{collections::BTreeMap, sync::Arc};

use axum::{
    extract::{Extension, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use layer2_core::account_deletion::{
    AccountDeletionError, AccountDeletionId, AccountDeletionService, AccountDeletionStatus,
    AccountReadAuthority, ErasureStep, OwnerSessionAuthority, Receipt, StepProgress,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::idempotency::{IdempotencyKey, IdempotencyProblem, RequestBody};
use crate::{
    account_read_evidence,
    deletion_rules::{
        acknowledges_deletion, command_response, deletion_request_parts, CommandPartsError,
        DeletionRequestError,
    },
    AuthMethod, AuthenticatedCaller,
};

pub fn account_deletion_router(service: Arc<AccountDeletionService>) -> Router {
    Router::new()
        .route("/api/v1/account/deletion", get(status).post(request))
        .with_state(service)
        .layer(axum::middleware::map_response(private_no_store))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct DeletionRequest {
    /// Explicit acknowledgement that deletion is irreversible.
    #[schema(required = true, schema_with = acknowledgement_schema)]
    acknowledge: Option<String>,
}

#[derive(Serialize, ToSchema)]
struct DeletionReceipt {
    #[schema(value_type = String)]
    id: AccountDeletionId,
    #[schema(schema_with = status_schema)]
    status: AccountDeletionStatus,
    #[schema(schema_with = step_schema)]
    step: ErasureStep,
    requested_at: String,
    deadline_at: String,
    #[schema(required = true)]
    completed_at: Option<String>,
    steps: Vec<DeletionStepProgress>,
}
#[derive(Serialize, ToSchema)]
struct DeletionStepProgress {
    #[schema(schema_with = step_schema)]
    step: ErasureStep,
    completed_at: String,
    counts: BTreeMap<String, u64>,
}
fn acknowledgement_schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
    utoipa::openapi::schema::ObjectBuilder::new()
        .schema_type(utoipa::openapi::schema::Type::String)
        .enum_values(Some(["irreversible"]))
        .into()
}
fn status_schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
    utoipa::openapi::schema::ObjectBuilder::new()
        .schema_type(utoipa::openapi::schema::Type::String)
        .enum_values(Some(["running", "blocked", "completed"]))
        .into()
}
fn step_schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
    utoipa::openapi::schema::ObjectBuilder::new()
        .schema_type(utoipa::openapi::schema::Type::String)
        .enum_values(Some([
            "inventory",
            "retire_sandboxes",
            "release_homes",
            "erase_records",
            "erase_objects",
            "revoke_credentials",
            "verify_no_residue",
        ]))
        .into()
}
impl From<Receipt> for DeletionReceipt {
    fn from(value: Receipt) -> Self {
        Self {
            id: value.id,
            status: value.status,
            step: value.step,
            requested_at: value.requested_at,
            deadline_at: value.deadline_at,
            completed_at: value.completed_at,
            steps: value
                .steps
                .into_iter()
                .map(
                    |StepProgress {
                         step,
                         completed_at,
                         counts,
                     }| {
                        DeletionStepProgress {
                            step,
                            completed_at,
                            counts,
                        }
                    },
                )
                .collect(),
        }
    }
}

/// Accept irreversible deletion of the verified human caller's own CMA account.
#[utoipa::path(post, path = "/api/v1/account/deletion", tag = "account deletion",
    params(("Idempotency-Key" = String, Header, description = "Keep the original key on retries.")),
    request_body = DeletionRequest,
    responses((status = 202, body = DeletionReceipt,
        headers(("Location" = String), ("Cache-Control" = String))),
        (status = 400), (status = 401), (status = 403), (status = 409),
        (status = 415), (status = 422), (status = 503)))]
// formal: core — Project validated request inputs, apply deletion admission precedence, then the proved acknowledgement and response rules. | deletion_rules::deletion_request_parts
async fn request(
    State(service): State<Arc<AccountDeletionService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    method: Option<Extension<AuthMethod>>,
    authority: Option<Extension<OwnerSessionAuthority>>,
    key: IdempotencyKey,
    body: RequestBody<DeletionRequest>,
) -> Response {
    let (key, body) = match deletion_request_parts(
        method.is_some(),
        key.into_required_value(),
        body.into_parts().0,
    ) {
        Ok(parts) => parts,
        Err(DeletionRequestError::OwnerSessionRequired) => {
            return account_deletion_problem(AccountDeletionError::RequiresOwnerSession);
        }
        Err(DeletionRequestError::Command(CommandPartsError::Key(error))) => {
            return error.into_response()
        }
        Err(DeletionRequestError::Command(CommandPartsError::Body(error))) => {
            return error.into_response()
        }
    };
    let outcome = service
        .request(
            &caller,
            authority.as_ref().map(|Extension(authority)| authority),
            &key,
            acknowledges_deletion(body.acknowledge.as_deref()),
        )
        .await;
    match command_response(outcome, StatusCode::ACCEPTED.as_u16()) {
        Ok((status, receipt)) => (
            StatusCode::from_u16(status).expect("reviewed deletion status"),
            [(header::LOCATION, "/api/v1/account/deletion")],
            Json(DeletionReceipt::from(receipt)),
        )
            .into_response(),
        Err(error) => account_deletion_problem(error),
    }
}

/// Only account GET handlers consume this proof. Binding keys never have
/// personal authority, even if another extension is present.
pub(super) struct AccountReader(pub Option<AccountReadAuthority>);

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for AccountReader {
    type Rejection = std::convert::Infallible;

    // formal: core — Read validated Axum extensions and apply the account evidence precedence rule. | request_rules::account_read_evidence
    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _: &S,
    ) -> Result<Self, Self::Rejection> {
        let extensions = &parts.extensions;
        Ok(Self(
            account_read_evidence(
                extensions.get::<AuthMethod>().is_some(),
                extensions
                    .get::<OwnerSessionAuthority>()
                    .map(|owner| &**owner),
                extensions.get::<AccountReadAuthority>(),
            )
            .cloned(),
        ))
    }
}

/// Read progress even when admission of new deletion requests is disabled.
#[utoipa::path(get, path = "/api/v1/account/deletion", tag = "account deletion",
    responses((status = 200, body = DeletionReceipt), (status = 401),
        (status = 403), (status = 404), (status = 503)))]
// formal: core — Project the exact service result with the read status. | deletion_rules::command_response
async fn status(
    State(service): State<Arc<AccountDeletionService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    AccountReader(authority): AccountReader,
) -> Response {
    match command_response(
        service.status(&caller, authority.as_ref()).await,
        StatusCode::OK.as_u16(),
    ) {
        Ok((status, receipt)) => (
            StatusCode::from_u16(status).expect("reviewed deletion status"),
            Json(DeletionReceipt::from(receipt)),
        )
            .into_response(),
        Err(error) => account_deletion_problem(error),
    }
}

/// Project account deletion refusals consistently at authentication boundaries.
// formal: core — Project the domain refusal tag and render its checked HTTP metadata, delegating invalid keys to the common idempotency problem. | refusal_rules::deletion_refusal
pub fn account_deletion_problem(error: AccountDeletionError) -> Response {
    use crate::refusal_rules::{deletion_refusal, DeletionRefusal};
    let reason = match error {
        AccountDeletionError::RecoveryRequired => DeletionRefusal::RecoveryRequired,
        AccountDeletionError::Unavailable => DeletionRefusal::Unavailable,
        AccountDeletionError::AcknowledgementRequired => DeletionRefusal::AcknowledgementRequired,
        AccountDeletionError::RequiresOwnerSession => DeletionRefusal::RequiresOwnerSession,
        AccountDeletionError::NotFound => DeletionRefusal::NotFound,
        AccountDeletionError::InProgress => DeletionRefusal::InProgress,
        AccountDeletionError::InvalidIdempotencyKey => DeletionRefusal::InvalidIdempotencyKey,
        AccountDeletionError::Invalid => DeletionRefusal::Invalid,
        AccountDeletionError::Conflict => DeletionRefusal::Conflict,
        AccountDeletionError::Store(_) => DeletionRefusal::Store,
        AccountDeletionError::StaleFence => DeletionRefusal::StaleFence,
    };
    let Some((status, slug, detail, code)) = deletion_refusal(reason) else {
        return IdempotencyProblem::Invalid.into_response();
    };
    let status = StatusCode::from_u16(status).expect("reviewed deletion status");
    super::problem_response(status, super::problem_document(status, slug, detail, code))
}

// Include extractor refusals in the privacy policy.
async fn private_no_store(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response
}

#[derive(utoipa::OpenApi)]
#[openapi(
    paths(request, status),
    components(schemas(DeletionRequest, DeletionReceipt, DeletionStepProgress))
)]
struct AccountDeletionApi;

pub(crate) fn document() -> utoipa::openapi::OpenApi {
    use utoipa::OpenApi;
    AccountDeletionApi::openapi()
}
