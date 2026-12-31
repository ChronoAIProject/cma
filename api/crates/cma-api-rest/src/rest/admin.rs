//! Capability-gated REST projection of deployment operator controls.

use std::sync::Arc;

use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use layer2_core::sandbox::{OperatorError, SandboxMaintenanceStore, SandboxOperatorService};
use layer2_core::{
    ActivityService, Capability, CoreError, PlatformSettingsService, RuntimeInventory,
    RuntimeStatus, SubjectId,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::{
    admin_money_failure_rules::{
        admission_failure, AdminCoreFailure, AdmissionReply, AdmissionSurface,
    },
    admin_permission_rules::{
        collection_core, collection_operator, collection_response, protected_operator,
        protected_response, CollectionFailure, CollectionReply, OperatorFailure, ProtectedFailure,
        ProtectedResourceKind,
    },
    operator_rules::{operator_service, OperatorServiceError},
    AuthenticatedCaller,
};

use super::{problem_document, problem_response};

mod activity;
pub(super) mod binding_holds;
pub(crate) use activity::{
    __path_activity, __path_activity_actors, activity, activity_actors, ActivityActorView,
    ActivityCoverageView, ActivityPageView, ActivityView,
};

pub(super) mod admission;
pub(super) mod auto_pause;
pub(super) mod ceilings;
mod pending_homes;
pub(super) mod profiles;
pub(super) mod runtime_migration;
pub mod runtime_switches;
pub(super) mod runtime_update;
pub(super) mod sandboxes;
pub(super) mod settings;
pub(super) mod spend;
pub(super) mod triggers;
pub mod warm_pools;

/// Provider-neutral services used by the operator REST surface.
#[derive(Clone)]
pub struct AdminState {
    pub(super) binding_diagnostics:
        Option<Arc<layer2_core::binding_diagnostics::BindingDiagnosticsService>>,
    pub(super) warm_pools: Option<Arc<dyn warm_pools::WarmPoolAdministration>>,
    pub(super) users: Option<Arc<layer2_core::UserDirectory>>,
    pub(super) settings: Arc<PlatformSettingsService>,
    pub(super) sandboxes: Arc<SandboxOperatorService>,
    pub(super) activity: Arc<ActivityService>,
    pub(super) runtime_inventory: Option<Arc<dyn RuntimeInventory>>,
    pub(super) runtime_migrations:
        Option<Arc<layer2_core::sandbox::SandboxCustomRuntimeMigrationService>>,
    pub(super) runtime_activity: Option<Arc<layer2_core::sandbox::RuntimeActivityVerifier>>,
    pub(super) runtime_updates: Option<Arc<layer2_core::sandbox::SandboxRuntimeUpdateService>>,
    pub(super) auto_pause: Option<Arc<layer2_core::sandbox::SandboxAutoPauseService>>,
    pub(super) spend: Option<Arc<layer2_core::budget::PlatformSpendService>>,
    pub(super) admission_ceilings: Option<Arc<layer2_core::admission::AdmissionCeilingsService>>,
    pub(super) admission_control: Option<Arc<layer2_core::admission::AdmissionControlService>>,
}

impl AdminState {
    pub fn new(
        settings: Arc<PlatformSettingsService>,
        sandboxes: Arc<SandboxOperatorService>,
        activity: Arc<ActivityService>,
    ) -> Self {
        Self {
            binding_diagnostics: None,
            users: None,
            warm_pools: None,
            settings,
            sandboxes,
            activity,
            runtime_inventory: None,
            runtime_updates: None,
            auto_pause: None,
            runtime_migrations: None,
            runtime_activity: None,
            spend: None,
            admission_control: None,
            admission_ceilings: None,
        }
    }

    pub fn with_user_directory(mut self, users: Arc<layer2_core::UserDirectory>) -> Self {
        self.users = Some(users);
        self
    }

    pub fn with_binding_diagnostics(
        mut self,
        service: Arc<layer2_core::binding_diagnostics::BindingDiagnosticsService>,
    ) -> Self {
        self.binding_diagnostics = Some(service);
        self
    }

    pub fn with_warm_pools(mut self, service: Arc<dyn warm_pools::WarmPoolAdministration>) -> Self {
        self.warm_pools = Some(service);
        self
    }

    pub fn with_runtime_migrations(
        mut self,
        service: Arc<layer2_core::sandbox::SandboxCustomRuntimeMigrationService>,
        verifier: Option<Arc<layer2_core::sandbox::RuntimeActivityVerifier>>,
    ) -> Self {
        self.runtime_migrations = Some(service);
        self.runtime_activity = verifier;
        self
    }

    pub fn with_runtime_updates(
        mut self,
        service: Arc<layer2_core::sandbox::SandboxRuntimeUpdateService>,
    ) -> Self {
        self.runtime_updates = Some(service);
        self
    }

    /// Supply the provider observation port when this deployment has one.
    pub fn with_runtime_inventory(mut self, inventory: Arc<dyn RuntimeInventory>) -> Self {
        self.runtime_inventory = Some(inventory);
        self
    }

    pub fn with_maintenance(mut self, maintenance: Arc<dyn SandboxMaintenanceStore>) -> Self {
        self.auto_pause = Some(Arc::new(
            layer2_core::sandbox::SandboxAutoPauseService::new(
                self.settings.clone(),
                maintenance,
                self.activity.clone(),
            ),
        ));
        self
    }

    pub fn with_platform_spend(
        mut self,
        service: Arc<layer2_core::budget::PlatformSpendService>,
    ) -> Self {
        self.spend = Some(service);
        self
    }
}

/// Compose every route beneath the deliberately isolated admin path segment.
pub fn router(state: AdminState) -> Router {
    let diagnostics = if state.binding_diagnostics.is_some() {
        Router::new().route(
            "/api/v1/admin/runtime-binding-holds",
            get(binding_holds::read),
        )
    } else {
        Router::new()
    };
    Router::new()
        .merge(diagnostics)
        .merge(settings::routes(
            state.settings.clone(),
            state.users.clone(),
        ))
        .merge(spend::routes())
        .merge(admission::routes())
        .merge(auto_pause::routes())
        .merge(sandboxes::routes())
        .merge(runtime_update::routes())
        .merge(runtime_migration::routes())
        .merge(profiles::routes())
        .merge(triggers::routes())
        .merge(warm_pools::routes())
        .route("/api/v1/admin/runtime-inventory", get(runtime_inventory))
        .route("/api/v1/admin/activity", get(activity))
        .route("/api/v1/admin/activity/actors", get(activity_actors))
        .with_state(Arc::new(state))
}

/// Platform settings with their usual caller, revision and write checks.
pub fn platform_settings_router(settings: Arc<layer2_core::PlatformSettingsService>) -> Router {
    settings::routes(settings, None)
}

// formal: no decision — Retain the exact core error tag and the only user-visible payload.
fn admin_core_failure(error: CoreError) -> AdminCoreFailure<String> {
    match error {
        CoreError::AdmissionPaused => AdminCoreFailure::AdmissionPaused,
        CoreError::AdmissionControlWritesUnavailable => {
            AdminCoreFailure::AdmissionControlWritesUnavailable
        }
        CoreError::AdmissionCeilingsWritesUnavailable => {
            AdminCoreFailure::AdmissionCeilingsWritesUnavailable
        }
        CoreError::ModelBudgetWritesUnavailable => AdminCoreFailure::ModelBudgetWritesUnavailable,
        CoreError::Forbidden => AdminCoreFailure::Forbidden,
        CoreError::InvalidRequest(detail) => AdminCoreFailure::InvalidRequest(detail),
        CoreError::InvalidPressurePolicy(_) => AdminCoreFailure::InvalidPressurePolicy,
        CoreError::InvalidState(_) => AdminCoreFailure::InvalidState,
        CoreError::ServiceNotGranted(_) => AdminCoreFailure::ServiceNotGranted,
        CoreError::AdmissionCapacity(_)
        | CoreError::RuntimeUnavailable(_)
        | CoreError::RuntimeRefused(_)
        | CoreError::ServiceCatalogUnavailable(_)
        | CoreError::SkillCatalogUnavailable(_) => AdminCoreFailure::Other,
    }
}

// formal: core — Render the checked operator admission failure and its exact optional retry delay. | admin_money_failure_rules::admission_failure
fn admission_problem(surface: AdmissionSurface, error: CoreError) -> Response {
    match admission_failure(surface, admin_core_failure(error)) {
        AdmissionReply::NotAnOperator => NotAnOperator.into_response(),
        AdmissionReply::ControlWritesUnavailable => super::admission_problem::writes_unavailable(),
        AdmissionReply::Problem((status, slug, detail, code), retry) => {
            let status = StatusCode::from_u16(status).expect("reviewed admission failure status");
            let mut response =
                problem_response(status, problem_document(status, slug, detail, code));
            if let Some(seconds) = retry {
                response.headers_mut().insert(
                    axum::http::header::RETRY_AFTER,
                    axum::http::HeaderValue::from(seconds),
                );
            }
            response
        }
    }
}

pub(super) struct NotAnOperator;

impl IntoResponse for NotAnOperator {
    fn into_response(self) -> Response {
        let status = StatusCode::FORBIDDEN;
        problem_response(
            status,
            problem_document(
                status,
                "not-an-operator",
                "This operation requires an operator capability this caller does not hold.",
                "forbidden",
            ),
        )
    }
}

pub(crate) enum CollectionProblem {
    AdmissionPaused,
    AdmissionWritesUnavailable,
    NotAnOperator,
    InvalidRequest,
    Conflict,
    WarmPoolAmbiguous,
    NotFound,
    Unavailable,
    /// An Idempotency-Key replayed with a different request.
    IdempotencyKeyReused,
    /// A retired warm pool refuses further writes.
    Gone,
}

impl CollectionProblem {
    // formal: no decision — Convert the checked collection refusal to the corresponding route problem.
    fn from_rule(reason: CollectionFailure) -> Self {
        match reason {
            CollectionFailure::AdmissionPaused => Self::AdmissionPaused,
            CollectionFailure::AdmissionWritesUnavailable => Self::AdmissionWritesUnavailable,
            CollectionFailure::NotAnOperator => Self::NotAnOperator,
            CollectionFailure::InvalidRequest => Self::InvalidRequest,
            CollectionFailure::Conflict => Self::Conflict,
            CollectionFailure::WarmPoolAmbiguous => Self::WarmPoolAmbiguous,
            CollectionFailure::NotFound => Self::NotFound,
            CollectionFailure::Unavailable => Self::Unavailable,
            CollectionFailure::IdempotencyKeyReused => Self::IdempotencyKeyReused,
            CollectionFailure::Gone => Self::Gone,
        }
    }
}

impl From<CoreError> for CollectionProblem {
    // formal: core — Apply the checked collection refusal to the actual domain error. | admin_permission_rules::collection_core
    fn from(error: CoreError) -> Self {
        Self::from_rule(collection_core(admin_core_failure(error)))
    }
}

// formal: no decision — Project each domain operator error to its exact variant.
fn operator_failure(error: OperatorError) -> OperatorFailure {
    match error {
        OperatorError::Forbidden => OperatorFailure::Forbidden,
        OperatorError::NotFound => OperatorFailure::NotFound,
        OperatorError::InvalidRequest(_) => OperatorFailure::InvalidRequest,
        OperatorError::InvalidState(_) => OperatorFailure::InvalidState,
        OperatorError::ProtectedProfile => OperatorFailure::ProtectedProfile,
        OperatorError::Unavailable(_) => OperatorFailure::Unavailable,
    }
}

impl CollectionProblem {
    // formal: core — Apply the checked operator-to-collection refusal. | admin_permission_rules::collection_operator
    fn operator(error: OperatorError) -> Self {
        Self::from_rule(collection_operator(operator_failure(error)))
    }
}

impl From<OperatorError> for CollectionProblem {
    // formal: core — Apply the checked operator-to-collection refusal. | admin_permission_rules::collection_operator
    fn from(error: OperatorError) -> Self {
        Self::operator(error)
    }
}

impl IntoResponse for CollectionProblem {
    // formal: core — Render the exact public refusal or its original common projection. | admin_permission_rules::collection_response
    fn into_response(self) -> Response {
        let reason = match self {
            Self::AdmissionPaused => CollectionFailure::AdmissionPaused,
            Self::AdmissionWritesUnavailable => CollectionFailure::AdmissionWritesUnavailable,
            Self::NotAnOperator => CollectionFailure::NotAnOperator,
            Self::InvalidRequest => CollectionFailure::InvalidRequest,
            Self::Conflict => CollectionFailure::Conflict,
            Self::WarmPoolAmbiguous => CollectionFailure::WarmPoolAmbiguous,
            Self::NotFound => CollectionFailure::NotFound,
            Self::Unavailable => CollectionFailure::Unavailable,
            Self::IdempotencyKeyReused => CollectionFailure::IdempotencyKeyReused,
            Self::Gone => CollectionFailure::Gone,
        };
        match collection_response(reason) {
            CollectionReply::NotAnOperator => NotAnOperator.into_response(),
            CollectionReply::AdmissionPaused => super::admission_problem::paused(),
            CollectionReply::AdmissionWritesUnavailable => {
                super::admission_problem::writes_unavailable()
            }
            CollectionReply::Problem((status, slug, detail, code)) => {
                let status =
                    StatusCode::from_u16(status).expect("reviewed collection refusal status");
                problem_response(status, problem_document(status, slug, detail, code))
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum ProtectedKind {
    Sandbox,
    Profile,
}

pub(crate) enum ProtectedProblem {
    Hidden(ProtectedKind),
    InvalidRequest,
    Conflict,
    ProtectedProfile,
    Unavailable,
}

impl ProtectedProblem {
    pub(super) fn sandbox(error: OperatorError) -> Self {
        Self::from_operator(error, ProtectedKind::Sandbox)
    }

    pub(super) fn profile(error: OperatorError) -> Self {
        Self::from_operator(error, ProtectedKind::Profile)
    }

    // formal: core — Hide forbidden or absent resources without changing the requested resource kind. | admin_permission_rules::protected_operator
    fn from_operator(error: OperatorError, kind: ProtectedKind) -> Self {
        let kind = match kind {
            ProtectedKind::Sandbox => ProtectedResourceKind::Sandbox,
            ProtectedKind::Profile => ProtectedResourceKind::Profile,
        };
        match protected_operator(operator_failure(error), kind) {
            ProtectedFailure::Hidden(ProtectedResourceKind::Sandbox) => {
                Self::Hidden(ProtectedKind::Sandbox)
            }
            ProtectedFailure::Hidden(ProtectedResourceKind::Profile) => {
                Self::Hidden(ProtectedKind::Profile)
            }
            ProtectedFailure::InvalidRequest => Self::InvalidRequest,
            ProtectedFailure::Conflict => Self::Conflict,
            ProtectedFailure::ProtectedProfile => Self::ProtectedProfile,
            ProtectedFailure::Unavailable => Self::Unavailable,
        }
    }
}

impl IntoResponse for ProtectedProblem {
    // formal: core — Preserve the hidden-resource response and exact other refusal metadata. | admin_permission_rules::protected_response
    fn into_response(self) -> Response {
        let failure = match self {
            Self::Hidden(ProtectedKind::Sandbox) => {
                ProtectedFailure::Hidden(ProtectedResourceKind::Sandbox)
            }
            Self::Hidden(ProtectedKind::Profile) => {
                ProtectedFailure::Hidden(ProtectedResourceKind::Profile)
            }
            Self::InvalidRequest => ProtectedFailure::InvalidRequest,
            Self::Conflict => ProtectedFailure::Conflict,
            Self::ProtectedProfile => ProtectedFailure::ProtectedProfile,
            Self::Unavailable => ProtectedFailure::Unavailable,
        };
        let (status, slug, detail, code) = protected_response(failure);
        let status = StatusCode::from_u16(status).expect("reviewed protected refusal status");
        problem_response(status, problem_document(status, slug, detail, code))
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct RuntimeEntryView {
    runtime_id: String,
    generation: u64,
    owner_reference: Option<String>,
    status: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct RuntimeInventoryView {
    observed_at: String,
    runtimes: Vec<RuntimeEntryView>,
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/runtime-inventory",
    tag = "administration",
    responses(
        (status = 200, body = RuntimeInventoryView),
        (status = 403, body = crate::rest::ProblemDocument),
        (status = 503, body = crate::rest::ProblemDocument)
    )
)]
// formal: core — Require inventory authority before choosing the configured provider observer. | operator_rules::operator_service
pub(crate) async fn runtime_inventory(
    State(state): State<Arc<AdminState>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
) -> Result<Json<RuntimeInventoryView>, CollectionProblem> {
    let source = operator_service(
        caller.require(Capability::ReadRuntimeInventory),
        state.runtime_inventory.as_ref(),
    )
    .map_err(|error| match error {
        OperatorServiceError::Authority(error) => error.into(),
        OperatorServiceError::Unavailable => CollectionProblem::Unavailable,
    })?;
    let inventory = source
        .snapshot()
        .await
        .map_err(|_| CollectionProblem::Unavailable)?;
    inventory
        .validate()
        .map_err(|_| CollectionProblem::Unavailable)?;
    Ok(Json(RuntimeInventoryView {
        observed_at: inventory.observed_at,
        runtimes: inventory
            .runtimes
            .into_iter()
            .map(|runtime| RuntimeEntryView {
                runtime_id: runtime.runtime_id,
                generation: runtime.generation,
                owner_reference: runtime.owner_reference,
                status: match runtime.status {
                    RuntimeStatus::Starting => "starting",
                    RuntimeStatus::Ready => "ready",
                    RuntimeStatus::Unavailable => "unavailable",
                }
                .into(),
            })
            .collect(),
    }))
}

#[cfg(test)]
#[path = "admin_tests.rs"]
pub(super) mod tests;
