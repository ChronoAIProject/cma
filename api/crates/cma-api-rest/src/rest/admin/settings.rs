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
    admin_money_failure_rules::{
        settings_body_failure, settings_core_failure, settings_response, SettingsBodyKind,
        SettingsFailure,
    },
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
    Body(u16, &'static str, &'static str, &'static str),
    NotAnOperator,
    Invalid(Option<(String, String)>),
    Conflict,
    BudgetWritesUnavailable,
    Unavailable,
}

impl Failure {
    // formal: core — Project the exact Axum decoding variant and status, then use the checked settings refusal. | admin_money_failure_rules::settings_body_failure
    fn body(error: axum::extract::rejection::JsonRejection) -> Self {
        use axum::extract::rejection::JsonRejection;
        let status = error.status().as_u16();
        let kind = match error {
            JsonRejection::JsonSyntaxError(_) => SettingsBodyKind::Syntax,
            JsonRejection::MissingJsonContentType(_) => SettingsBodyKind::MissingMediaType,
            _ => SettingsBodyKind::Other,
        };
        Self::from_rule(settings_body_failure(kind, status))
    }

    // formal: no decision — Convert the checked refusal field for field.
    fn from_rule(failure: SettingsFailure<(String, String)>) -> Self {
        match failure {
            SettingsFailure::Body(status, slug, detail, code) => {
                Self::Body(status, slug, detail, code)
            }
            SettingsFailure::NotAnOperator => Self::NotAnOperator,
            SettingsFailure::Invalid(field) => Self::Invalid(field),
            SettingsFailure::Conflict => Self::Conflict,
            SettingsFailure::BudgetWritesUnavailable => Self::BudgetWritesUnavailable,
            SettingsFailure::Unavailable => Self::Unavailable,
        }
    }
}

impl From<CoreError> for Failure {
    // formal: core — Select the proved settings failure from the exact domain tag. | admin_money_failure_rules::settings_core_failure
    fn from(error: CoreError) -> Self {
        Self::from_rule(settings_core_failure(super::admin_core_failure(error)))
    }
}

impl IntoResponse for Failure {
    // formal: core — Attach the original confidential field and exact settings problem metadata. | admin_money_failure_rules::settings_response
    fn into_response(self) -> Response {
        let failure = match self {
            Self::Body(status, slug, detail, code) => {
                SettingsFailure::Body(status, slug, detail, code)
            }
            Self::NotAnOperator => SettingsFailure::NotAnOperator,
            Self::Invalid(field) => SettingsFailure::Invalid(field),
            Self::Conflict => SettingsFailure::Conflict,
            Self::BudgetWritesUnavailable => SettingsFailure::BudgetWritesUnavailable,
            Self::Unavailable => SettingsFailure::Unavailable,
        };
        let Some(((status, slug, detail, code), field)) = settings_response(failure) else {
            return NotAnOperator.into_response();
        };
        let status = StatusCode::from_u16(status).expect("reviewed settings failure status");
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
pub(super) fn view<'a>(
    stored: StoredPlatformSettings,
    service: &'a PlatformSettingsService,
    users: &'a Option<Arc<UserDirectory>>,
    caller: &Caller,
) -> impl std::future::Future<Output = SettingsView> + 'a {
    let allowed = caller.require(Capability::ReadActivityLog).is_ok();
    let resolve_names = audit_names(allowed, stored.changes.len());
    async move {
        let names = if resolve_names {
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
}

#[utoipa::path(get, path = "/api/v1/admin/settings", tag = "administration", responses((status = 200, body = SettingsView), (status = 403, body = crate::rest::ProblemDocument)))]
// formal: core — Read settings through the domain authority check and expose the checked audit attribution. | admin_access_rules::audit_names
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
    let (revision, edit) = body.into_edit();
    let stored = service.edit_platform(&caller, revision, edit).await?;
    Ok(Json(view(stored, &service, &users, &caller).await))
}

#[utoipa::path(post, path = "/api/v1/admin/settings/reset", tag = "administration", request_body = ResetRequest, responses((status = 200, body = SettingsView), (status = 409, body = crate::rest::ProblemDocument), (status = 503, body = crate::rest::ProblemDocument)))]
// formal: core — Forward the original revision and fixed defaults to the domain reset, then apply the checked audit visibility. | admin_access_rules::audit_names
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
