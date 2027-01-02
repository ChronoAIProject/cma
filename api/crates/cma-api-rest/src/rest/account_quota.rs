//! Personal quota observations for a verified account.
use std::sync::Arc;

use axum::{
    extract::State,
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use layer2_core::Caller;
use serde::Serialize;
use utoipa::ToSchema;

use super::account_deletion::AccountReader;
use crate::{account_read_matches, AuthenticatedCaller};

#[derive(Serialize, ToSchema)]
pub struct AccountQuota {
    /// Sorted, unique service names for a new Agent using the default Sandbox profile.
    pub sandbox_creation_services: Vec<String>,
    /// Owner Sandbox slots, including charged Sandboxes that are retiring.
    #[schema(required = true)]
    pub sandboxes: Option<SandboxQuota>,
    pub daily_model_budget: DailyModelBudget,
    pub request_rates: RequestRates,
}

#[derive(Serialize, ToSchema)]
pub struct SandboxQuota {
    pub limit: u16,
    pub used: u64,
    pub available: u64,
    pub observed_at: String,
}

#[derive(Serialize, ToSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DailyModelBudget {
    Inactive,
    Unavailable,
    Active {
        /// Configured accounting units for the current window.
        limit_units: u64,
        /// Includes outstanding reservations. Null until the owner ledger exists.
        #[schema(required = true)]
        available_units: Option<u64>,
        reset_at: String,
    },
}

#[derive(Serialize, ToSchema)]
pub struct RequestRates {
    pub default_per_minute: u32,
    pub create_per_minute: u32,
    /// Dedicated rate for Agent input. The set of routes depends on the rollout.
    pub input_per_minute: u32,
    pub response_input_tier: bool,
}

#[async_trait::async_trait]
pub trait AccountQuotaReader: Send + Sync {
    async fn read(&self, caller: &Caller) -> AccountQuota;
}

pub fn router(reader: Arc<dyn AccountQuotaReader>) -> Router {
    Router::new()
        .route("/api/v1/account/quota", get(read))
        .route("/api/v1/nyxid-access", axum::routing::post(nyxid_access))
        .with_state(reader)
        .layer(axum::middleware::map_response(private_no_store))
}

/// Observe the currently signed-in account's applicable limits and daily window.
#[utoipa::path(get, path = "/api/v1/account/quota", tag = "account",
    responses((status = 200, body = AccountQuota), (status = 401), (status = 403)))]
// formal: core — Check exact account identity before invoking the quota reader. | request_rules::account_read_matches
async fn read(
    State(reader): State<Arc<dyn AccountQuotaReader>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    AccountReader(authority): AccountReader,
) -> Response {
    if !account_read_matches(
        caller.subject.as_str(),
        authority
            .as_ref()
            .map(|authority| authority.subject().as_str()),
    ) {
        let status = StatusCode::FORBIDDEN;
        return super::problem_response(
            status,
            super::problem_document(
                status,
                "account-quota-requires-owner-session",
                "Account quota requires a verified personal sign-in.",
                "account_quota_requires_owner_session",
            ),
        );
    }
    Json(reader.read(&caller).await).into_response()
}

async fn private_no_store(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response
}

/// Request-local receipt from the signed session reconciliation.
#[derive(Clone, Copy)]
pub struct AccessReady;

/// When NyxID offers personal access, renew or obtain it for the signed person and wake waiting work.
///
/// When NyxID offers personal access, send an empty body and a fresh signed NyxID identity with an owner session on every call.
#[utoipa::path(post, path = "/api/v1/nyxid-access", tag = "account",
    responses((status = 204, description = "When NyxID offers personal access, this confirms the person has access."),
        (status = 400, body = super::ProblemDocument),
        (status = 401, body = super::ProblemDocument),
        (status = 403, body = super::ProblemDocument),
        (status = 409, body = super::ProblemDocument),
        (status = 503, body = super::ProblemDocument)))]
// formal: core — Render the reconciliation receipt or the session refusal. | access_receipt::access_reply
async fn nyxid_access(ready: Option<axum::Extension<AccessReady>>) -> Response {
    use crate::access_receipt::{access_reply, AccessReply};
    let status = match access_reply(ready.is_some()) {
        AccessReply::NoContent => return StatusCode::NO_CONTENT.into_response(),
        AccessReply::SessionRequired => StatusCode::UNAUTHORIZED,
    };
    super::problem_response(
        status,
        super::problem_document(
            status,
            "nyxid-session-required",
            "A signed personal NyxID session is required.",
            "nyxid_session_required",
        ),
    )
}

#[derive(utoipa::OpenApi)]
#[openapi(paths(read, nyxid_access))]
pub(super) struct AccountQuotaApi;
