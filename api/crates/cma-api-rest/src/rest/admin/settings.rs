//! Conditional replacement and presence-aware patching of platform settings.

use std::sync::Arc;

use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use layer2_core::{
    Caller, Capability, CoreError, PlatformSettings, PlatformSettingsService,
    StoredPlatformSettings, UserDirectory,
};

mod budget;
mod concurrency;
pub(crate) use concurrency::ConcurrencyBody;

use crate::{
    admin_access_rules::audit_names,
    money_rules::{ConcurrencyReplacement, ReplacementPlan},
    AuthenticatedCaller,
};

use super::NotAnOperator;
use crate::rest::{problem_document, problem_response};

mod body;
mod projection;
pub(crate) mod sandbox_quotas;

use body::SettingsJson;
pub(crate) use body::{
    InactivitySettingsBody, MarketplaceSettingsBody, PatchRequest, PlatformDefaultsBody,
    PlatformLimitsBody, PlatformSettingsBody, ProfileReferenceBody, ReplaceRequest, ResetRequest,
    RetentionSettingsBody, TriggerSettingsBody, UsageReportingSettingsBody,
};
pub(crate) use projection::{CapacitySplit, RuntimeCapacityView, SettingChangeView, SettingsView};

pub(crate) enum Failure {
    Body(StatusCode, &'static str, &'static str, &'static str),
    NotAnOperator,
    Invalid(Option<(String, String)>),
    Conflict,
    BudgetWritesUnavailable,
    Unavailable,
}

impl Failure {
    fn body(error: axum::extract::rejection::JsonRejection) -> Self {
        use axum::extract::rejection::JsonRejection;
        let status = error.status();
        match error {
            JsonRejection::JsonSyntaxError(_) => Self::Body(
                status,
                "malformed-json",
                "The request body is not valid JSON.",
                "malformed_json",
            ),
            JsonRejection::MissingJsonContentType(_) => Self::Body(
                status,
                "unsupported-media-type",
                "The request must use the application/json media type.",
                "unsupported_media_type",
            ),
            _ if status == StatusCode::PAYLOAD_TOO_LARGE => Self::Body(
                status,
                "request-too-large",
                "The request body exceeds what this service accepts.",
                "request_too_large",
            ),
            _ => Self::Invalid(None),
        }
    }
}

impl From<CoreError> for Failure {
    fn from(error: CoreError) -> Self {
        match error {
            CoreError::ModelBudgetWritesUnavailable => Self::BudgetWritesUnavailable,
            CoreError::Forbidden => Self::NotAnOperator,
            CoreError::InvalidRequest(_) | CoreError::InvalidPressurePolicy(_) => {
                Self::Invalid(None)
            }
            CoreError::InvalidState(_) => Self::Conflict,
            _ => Self::Unavailable,
        }
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        if matches!(self, Self::NotAnOperator) {
            return NotAnOperator.into_response();
        }
        let (status, slug, detail, code, field) = match self {
            Self::Body(status, slug, detail, code) => (status, slug, detail, code, None),
            Self::Invalid(field) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid-request",
                "The JSON body does not match the platform settings contract.",
                "invalid_request",
                field,
            ),
            Self::Conflict => (
                StatusCode::CONFLICT,
                "settings-conflict",
                "Platform settings changed before this operation completed.",
                "settings_conflict",
                None,
            ),
            Self::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "settings-unavailable",
                "Platform settings could not be read or changed.",
                "settings_unavailable",
                None,
            ),
            Self::BudgetWritesUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "model-budget-writes-unavailable",
                "Saving spend controls is not available yet.",
                "model_budget_writes_unavailable",
                None,
            ),
            Self::NotAnOperator => unreachable!("handled above"),
        };
        let mut body = problem_document(status, slug, detail, code);
        if let (Some((field, path)), Some(object)) = (field, body.as_object_mut()) {
            object.insert("field".into(), field.into());
            object.insert("path".into(), path.into());
        }
        problem_response(status, body)
    }
}

#[derive(Clone)]
pub(crate) struct SettingsState {
    service: Arc<PlatformSettingsService>,
    users: Option<Arc<UserDirectory>>,
}

pub(super) fn routes<S: Clone + Send + Sync + 'static>(
    service: Arc<PlatformSettingsService>,
    users: Option<Arc<UserDirectory>>,
) -> Router<S> {
    Router::new()
        .route(
            "/api/v1/admin/settings",
            get(read).put(replace).patch(patch),
        )
        .route("/api/v1/admin/settings/reset", post(reset))
        .route(
            "/api/v1/admin/settings/sandbox-quotas/lookup",
            post(sandbox_quotas::lookup_sandbox_quota),
        )
        .route(
            "/api/v1/admin/settings/sandbox-quotas",
            axum::routing::put(sandbox_quotas::change_sandbox_quota),
        )
        .with_state(SettingsState { service, users })
}

// formal: core — Resolve setting-change names only with audit authority and at least one retained change. | admin_access_rules::audit_names
pub(super) async fn view(
    stored: StoredPlatformSettings,
    service: &PlatformSettingsService,
    users: &Option<Arc<UserDirectory>>,
    caller: &Caller,
) -> SettingsView {
    let allowed = caller.require(Capability::ReadActivityLog).is_ok();
    let names = if audit_names(allowed, stored.changes.len()) {
        let mut subjects: Vec<_> = stored
            .changes
            .values()
            .map(|change| change.actor.clone())
            .collect();
        subjects.sort_by(|a, b| a.0.cmp(&b.0));
        subjects.dedup();
        crate::rest::public_names::resolve(users, &subjects).await
    } else {
        Default::default()
    };
    SettingsView::new(stored, service, allowed, &names)
}

#[utoipa::path(get, path = "/api/v1/admin/settings", tag = "administration", responses((status = 200, body = SettingsView), (status = 403, body = crate::rest::ProblemDocument)))]
pub(crate) async fn read(
    State(SettingsState { service, users }): State<SettingsState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
) -> Result<Json<SettingsView>, Failure> {
    Ok(Json(
        view(service.read(&caller).await?, &service, &users, &caller).await,
    ))
}

#[utoipa::path(put, path = "/api/v1/admin/settings", tag = "administration", request_body = ReplaceRequest, responses((status = 200, body = SettingsView), (status = 409, body = crate::rest::ProblemDocument), (status = 503, body = crate::rest::ProblemDocument)))]
// formal: core — Apply the exact replacement plan and retain only the settings it names. | money_rules::settings_replacement
pub(crate) async fn replace(
    State(SettingsState { service, users }): State<SettingsState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    SettingsJson(body): SettingsJson<ReplaceRequest>,
) -> Result<Json<SettingsView>, Failure> {
    let plan = body.settings.replacement_plan();
    let mut settings: PlatformSettings = body.settings.into();
    let stored = match plan {
        ReplacementPlan::Configure => {
            service
                .configure_platform(&caller, body.expected_revision, &settings)
                .await?
        }
        ReplacementPlan::Edit {
            retain_budget,
            concurrency,
        } => {
            service
                .edit_platform(&caller, body.expected_revision, |current| {
                    if retain_budget {
                        settings.model_budget = current.model_budget.clone();
                    }
                    match concurrency {
                        ConcurrencyReplacement::RetainAll => {
                            settings.concurrency = current.concurrency
                        }
                        ConcurrencyReplacement::RetainAgentOpen => {
                            settings.concurrency.agent_open_concurrency =
                                current.concurrency.agent_open_concurrency;
                        }
                        ConcurrencyReplacement::UseSubmitted => (),
                    }
                    Ok::<_, Failure>(settings)
                })
                .await?
        }
    };
    Ok(Json(view(stored, &service, &users, &caller).await))
}

#[utoipa::path(patch, path = "/api/v1/admin/settings", tag = "administration", request_body = PatchRequest, responses((status = 200, body = SettingsView), (status = 409, body = crate::rest::ProblemDocument), (status = 503, body = crate::rest::ProblemDocument)))]
// formal: core — Submit the decoded patch to the verified field-presence and refusal rules within the platform edit. | money_rules::settings_patch
pub(crate) async fn patch(
    State(SettingsState { service, users }): State<SettingsState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    SettingsJson(body): SettingsJson<PatchRequest>,
) -> Result<Json<SettingsView>, Failure> {
    let stored = service
        .edit_platform(&caller, body.expected_revision, |current| {
            body.apply(current.clone())
        })
        .await?;
    Ok(Json(view(stored, &service, &users, &caller).await))
}

#[utoipa::path(post, path = "/api/v1/admin/settings/reset", tag = "administration", request_body = ResetRequest, responses((status = 200, body = SettingsView), (status = 409, body = crate::rest::ProblemDocument), (status = 503, body = crate::rest::ProblemDocument)))]
pub(crate) async fn reset(
    State(SettingsState { service, users }): State<SettingsState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    SettingsJson(body): SettingsJson<ResetRequest>,
) -> Result<Json<SettingsView>, Failure> {
    Ok(Json(
        view(
            service
                .configure_platform(
                    &caller,
                    body.expected_revision,
                    &PlatformSettings::default(),
                )
                .await?,
            &service,
            &users,
            &caller,
        )
        .await,
    ))
}
