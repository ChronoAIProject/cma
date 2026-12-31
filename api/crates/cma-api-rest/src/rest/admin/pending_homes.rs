//! Explicit, audited counter correction after receipt investigation.
use super::AdminState;
use crate::{
    admin_money_failure_rules::AdmissionSurface,
    money_rules::{spend_admission, SpendAdmissionError},
    AuthenticatedCaller,
};
use axum::{
    extract::{rejection::JsonRejection, State},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use layer2_core::{admission::PendingHomesReconciliation, Capability, CoreError};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use utoipa::{OpenApi, ToSchema};

pub(super) fn routes() -> Router<Arc<AdminState>> {
    Router::new().route(
        "/api/v1/admin/admission/pending-homes/reconcile",
        post(reconcile),
    )
}

#[derive(Serialize, ToSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(super) enum PendingHomesObservationView {
    Disabled,
    CapacityInactive,
    IndexMissing,
    IndexMismatch,
    Unavailable,
    Verified {
        expected_pending_launch_homes: u64,
        pending_launch_homes_drift: i64,
    },
}
impl From<layer2_core::admission::PendingHomesObservation> for PendingHomesObservationView {
    // formal: no decision — Project each observed counter state and the exact expected count and drift fields.
    fn from(value: layer2_core::admission::PendingHomesObservation) -> Self {
        use layer2_core::admission::PendingHomesObservation as Observation;
        match value {
            Observation::Disabled => Self::Disabled,
            Observation::CapacityInactive => Self::CapacityInactive,
            Observation::IndexMissing => Self::IndexMissing,
            Observation::IndexMismatch => Self::IndexMismatch,
            Observation::Unavailable => Self::Unavailable,
            Observation::Verified {
                expected_pending_launch_homes,
                pending_launch_homes_drift,
            } => Self::Verified {
                expected_pending_launch_homes,
                pending_launch_homes_drift,
            },
        }
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct ReconcilePendingHomesRequest {
    /// Nonblank text, at most 512 UTF-8 bytes, with no control characters.
    reason: String,
    /// Counter returned by the operator's most recent observation.
    observed_pending: u64,
    /// Defaults to true. A dry run performs no writes or audit inserts.
    #[serde(default = "default_dry_run")]
    #[schema(default = true)]
    dry_run: bool,
}
fn default_dry_run() -> bool {
    true
}

#[derive(Serialize, ToSchema)]
struct PendingHomesReconciliationView {
    previous_pending_launch_homes: u64,
    expected_pending_launch_homes: u64,
    pending_launch_homes: u64,
    dry_run: bool,
    corrected: bool,
}
impl From<PendingHomesReconciliation> for PendingHomesReconciliationView {
    fn from(value: PendingHomesReconciliation) -> Self {
        Self {
            previous_pending_launch_homes: value.previous_pending_launch_homes,
            expected_pending_launch_homes: value.expected_pending_launch_homes,
            pending_launch_homes: value.pending_launch_homes,
            dry_run: value.dry_run,
            corrected: value.corrected,
        }
    }
}

#[utoipa::path(post, path = "/api/v1/admin/admission/pending-homes/reconcile", tag = "administration",
    request_body = ReconcilePendingHomesRequest, responses(
        (status = 200, body = PendingHomesReconciliationView),
        (status = 403, body = crate::rest::ProblemDocument),
        (status = 409, body = crate::rest::ProblemDocument),
        (status = 422, body = crate::rest::ProblemDocument),
        (status = 503, body = crate::rest::ProblemDocument)))]
// formal: core — Apply the checked authority/service/body refusal precedence before submitting the original operator command. | money_rules::spend_admission
async fn reconcile(
    State(state): State<Arc<AdminState>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    body: Result<Json<ReconcilePendingHomesRequest>, JsonRejection>,
) -> Result<Json<PendingHomesReconciliationView>, Failure> {
    let (service, Json(body)) = match spend_admission(
        caller.require(Capability::ConfigurePlatform),
        state.admission_ceilings.as_ref(),
        body,
    ) {
        Ok(inputs) => inputs,
        Err(SpendAdmissionError::Authority(error)) => return Err(error.into()),
        Err(SpendAdmissionError::Unavailable) => {
            return Err(
                CoreError::RuntimeUnavailable("admission ceilings unavailable".into()).into(),
            )
        }
        Err(SpendAdmissionError::InvalidBody) => {
            return Err(CoreError::InvalidRequest("invalid pending home request".into()).into())
        }
    };
    let result = service
        .reconcile_pending_homes(&caller, body.observed_pending, &body.reason, body.dry_run)
        .await?;
    Ok(Json(result.into()))
}
struct Failure(CoreError);
impl From<CoreError> for Failure {
    fn from(value: CoreError) -> Self {
        Self(value)
    }
}
impl IntoResponse for Failure {
    // formal: core — Render the checked pending homes failure and retry guidance. | admin_money_failure_rules::admission_failure
    fn into_response(self) -> Response {
        super::admission_problem(AdmissionSurface::PendingHomes, self.0)
    }
}

#[derive(OpenApi)]
#[openapi(
    paths(reconcile),
    components(schemas(
        ReconcilePendingHomesRequest,
        PendingHomesReconciliationView,
        PendingHomesObservationView
    ))
)]
struct PendingHomesApi;
pub(crate) fn document() -> utoipa::openapi::OpenApi {
    PendingHomesApi::openapi()
}
