//! Durable operator targets for image/resource based native warm pools.
use std::sync::Arc;

use async_trait::async_trait;
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post, put},
    Json, Router,
};
use layer2_core::{Caller, Capability};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::{AdminState, CollectionProblem};
use crate::{
    admin_permission_rules::{
        warm_pool_failure, warm_pool_write, WarmPoolFailure as PoolFailureKind, WarmPoolWriteFailure,
    },
    operator_rules::{
        operator_keyed, operator_service, operator_write_status, optional_operator_key,
        OperatorKeyedError, OperatorServiceError,
    },
    AuthenticatedCaller,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WarmPoolRuntime {
    #[default]
    Standard,
    Machine,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ConfigureWarmPoolBody {
    #[serde(default)]
    pub runtime: WarmPoolRuntime,
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub target_replicas: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ResizeWarmPoolBody {
    pub expected_revision: u64,
    pub target_replicas: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReconcileWarmPoolBody {
    pub expected_revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct WarmPoolFailure {
    pub phase: String,
    pub reason: String,
    /// Optional bounded diagnostic subreason for deferrals such as `sandbox_unsettled`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subreason: Option<String>,
    pub observed_at_ms: i64,
    pub retry_after_ms: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct WarmPoolView {
    pub id: String,
    pub revision: u64,
    pub image: String,
    /// Immutable image, resources, home and Pod policy identity.
    pub config_sha256: String,
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub target_replicas: u32,
    /// Target read from the provider for the exact original pool binding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_target_replicas: Option<u32>,
    pub ready_replicas: Option<u32>,
    pub observed: bool,
    pub status: String,
    /// Status of a retiring pool's spare drain, either `pending` or `drained`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retirement_status: Option<String>,
    pub resource_name: Option<String>,
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reconciliation_failure: Option<WarmPoolFailure>,
    /// The deployment-seeded shared desktop pool, resized against `machine_image`.
    #[serde(default)]
    pub machine: bool,
    /// The retained pool still matches its lane's released plan and policy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_runtime: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct WarmPoolList {
    pub items: Vec<WarmPoolView>,
    /// The enabled selection for each runtime, independent of provider readiness.
    #[serde(default)]
    pub default_selectable_pool_id: Option<String>,
    #[serde(default)]
    pub machine_selectable_pool_id: Option<String>,
    pub default_image: String,
    pub default_cpu_millis: u32,
    pub default_memory_mib: u32,
    /// Exact current default configuration; null when it cannot be planned.
    pub default_config_sha256: Option<String>,
    pub available: bool,
    /// Configured shared desktop image; null when this deployment seeds no desktop pool.
    #[serde(default)]
    pub machine_image: Option<String>,
    /// Exact default Desktop configuration, null when it cannot be planned.
    #[serde(default)]
    pub machine_config_sha256: Option<String>,
    /// Inventory-confirmed target IDs for new default-size requests by runtime.
    #[serde(default)]
    pub default_claim_pool_id: Option<String>,
    #[serde(default)]
    pub machine_claim_pool_id: Option<String>,
    /// Inventory-confirmed default pools whose capacity can be reported even when a claim is ineligible.
    #[serde(default)]
    pub default_capacity_pool_id: Option<String>,
    #[serde(default)]
    pub machine_capacity_pool_id: Option<String>,
    /// Registry-verified release labels keyed by the full immutable image.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runtime_versions: Vec<WarmPoolRuntimeVersion>,
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct WarmPoolRuntimeVersion {
    pub image: String,
    pub version: String,
}

/// How an operator write was answered by the idempotency ledger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdminWriteStatus {
    /// A replay of a write whose reconcile already settled.
    Ok200,
    /// A newly admitted write, or a replay of one still executing.
    Accepted202,
}

impl AdminWriteStatus {
    // formal: core — Preserve the admitted-or-unsettled replay status and settled replay status. | operator_rules::operator_write_status
    pub fn status_code(self) -> StatusCode {
        StatusCode::from_u16(operator_write_status(matches!(self, Self::Accepted202)))
            .expect("reviewed operator write status")
    }
}

/// Pre-disable configuration and Ready count from the provider watch at admission.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DisabledWarmPool {
    pub id: String,
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub target_replicas: u32,
    pub ready_replicas: Option<u32>,
}

/// Result of selecting a runtime pool. Replays describe the original selection.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ConfiguredWarmPool {
    #[serde(flatten)]
    pub pool: WarmPoolView,
    pub disabled_pool: Option<DisabledWarmPool>,
}

/// The pool an operator write produced and how the request was answered.
#[derive(Clone, Debug)]
pub struct AdminPoolWriteOutcome {
    pub status: AdminWriteStatus,
    pub pool: WarmPoolView,
    pub disabled_pool: Option<DisabledWarmPool>,
}

impl AdminPoolWriteOutcome {
    pub fn accepted(pool: WarmPoolView) -> Self {
        Self {
            status: AdminWriteStatus::Accepted202,
            pool,
            disabled_pool: None,
        }
    }

    pub fn settled(pool: WarmPoolView) -> Self {
        Self {
            status: AdminWriteStatus::Ok200,
            pool,
            disabled_pool: None,
        }
    }
}

/// Operator write refusals, including the idempotency ledger's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdminWriteError {
    Pool(WarmPoolError),
    /// The Idempotency-Key was already used with a different request.
    IdempotencyKeyReused,
    /// The pool was retired and accepts no further writes.
    Gone,
}

impl From<WarmPoolError> for AdminWriteError {
    fn from(error: WarmPoolError) -> Self {
        Self::Pool(error)
    }
}

impl From<AdminWriteError> for CollectionProblem {
    // formal: core — Retain the exact operation-key conflict, retirement or pool failure. | admin_permission_rules::warm_pool_write
    fn from(error: AdminWriteError) -> Self {
        let reason = match error {
            AdminWriteError::Pool(error) => WarmPoolWriteFailure::Pool(pool_failure(error)),
            AdminWriteError::IdempotencyKeyReused => WarmPoolWriteFailure::IdempotencyKeyReused,
            AdminWriteError::Gone => WarmPoolWriteFailure::Gone,
        };
        Self::from_rule(warm_pool_write(reason))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarmPoolError {
    Forbidden,
    Invalid,
    Conflict,
    Ambiguous,
    NotFound,
    Unavailable,
    ProviderConfigurationDrift,
}

// formal: no decision — Project the exact observed warm-pool error variant.
fn pool_failure(error: WarmPoolError) -> PoolFailureKind {
    match error {
        WarmPoolError::Forbidden => PoolFailureKind::Forbidden,
        WarmPoolError::Invalid => PoolFailureKind::Invalid,
        WarmPoolError::Conflict => PoolFailureKind::Conflict,
        WarmPoolError::Ambiguous => PoolFailureKind::Ambiguous,
        WarmPoolError::NotFound => PoolFailureKind::NotFound,
        WarmPoolError::Unavailable => PoolFailureKind::Unavailable,
        WarmPoolError::ProviderConfigurationDrift => PoolFailureKind::ProviderConfigurationDrift,
    }
}

impl From<WarmPoolError> for CollectionProblem {
    // formal: core — Preserve the checked pool refusal, including ambiguous selection and unavailable configuration. | admin_permission_rules::warm_pool_failure
    fn from(error: WarmPoolError) -> Self {
        Self::from_rule(warm_pool_failure(pool_failure(error)))
    }
}

/// Implementations persist commands before touching provider resources.
#[async_trait]
pub trait WarmPoolAdministration: Send + Sync {
    async fn list(&self, caller: &Caller) -> Result<WarmPoolList, WarmPoolError>;
    /// Answer a create with its replay state.
    async fn configure_outcome(
        &self,
        caller: &Caller,
        key: &str,
        body: ConfigureWarmPoolBody,
    ) -> Result<AdminPoolWriteOutcome, AdminWriteError>;

    /// Answer a resize, optionally keyed, with its replay state.
    async fn resize_outcome(
        &self,
        caller: &Caller,
        key: Option<&str>,
        id: &str,
        body: ResizeWarmPoolBody,
    ) -> Result<AdminPoolWriteOutcome, AdminWriteError>;

    /// Answer a reconcile request, optionally keyed, with its replay state.
    async fn reconcile_outcome(
        &self,
        caller: &Caller,
        key: Option<&str>,
        id: &str,
        body: ReconcileWarmPoolBody,
    ) -> Result<AdminPoolWriteOutcome, AdminWriteError>;
}

/// An optional `Idempotency-Key`; present but malformed is invalid.
// formal: core — Apply the exact operator key grammar to the first header value. | operator_rules::optional_operator_key
fn idempotency_key(headers: &HeaderMap) -> Result<Option<&str>, CollectionProblem> {
    let value = headers.get("Idempotency-Key");
    if !optional_operator_key(value.map(|value| value.as_bytes())) {
        return Err(CollectionProblem::InvalidRequest);
    }
    value
        .map(|value| {
            value
                .to_str()
                .map_err(|_| CollectionProblem::InvalidRequest)
        })
        .transpose()
}

pub(super) fn routes() -> Router<Arc<AdminState>> {
    Router::new()
        .route("/api/v1/admin/warm-pools", get(list).post(configure))
        .route("/api/v1/admin/warm-pools/{id}", put(resize))
        .route("/api/v1/admin/warm-pools/{id}/reconcile", post(reconcile))
}

#[utoipa::path(get, path = "/api/v1/admin/warm-pools", tag = "administration",
    responses((status = 200, body = WarmPoolList), (status = 403, body = crate::rest::ProblemDocument),
        (status = 409, description = "warm_pool_ambiguous: historical pool selections require operator resolution", body = crate::rest::ProblemDocument)))]
// formal: core — Require operator authentication before observing the optional warm-pool service. | operator_rules::operator_service
pub(crate) async fn list(
    State(state): State<Arc<AdminState>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
) -> Result<Json<WarmPoolList>, CollectionProblem> {
    let service = match operator_service(
        caller.require(Capability::ConfigurePlatform),
        state.warm_pools.as_ref(),
    ) {
        Ok(service) => service,
        Err(OperatorServiceError::Authority(error)) => return Err(error.into()),
        Err(OperatorServiceError::Unavailable) => return Err(CollectionProblem::Unavailable),
    };
    Ok(Json(service.list(&caller).await?))
}

#[utoipa::path(post, path = "/api/v1/admin/warm-pools", tag = "administration",
    params(("Idempotency-Key" = String, Header)), request_body = ConfigureWarmPoolBody,
    responses((status = 200, body = ConfiguredWarmPool), (status = 202, body = ConfiguredWarmPool),
        (status = 409, body = crate::rest::ProblemDocument),
        (status = 410, body = crate::rest::ProblemDocument),
        (status = 422, body = crate::rest::ProblemDocument)))]
// formal: core — Apply capability, original key and body, and service precedence before dispatching the warm-pool configure command. | operator_rules::operator_keyed
pub(crate) async fn configure(
    State(state): State<Arc<AdminState>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    headers: HeaderMap,
    body: Result<Json<ConfigureWarmPoolBody>, axum::extract::rejection::JsonRejection>,
) -> Result<(StatusCode, Json<ConfiguredWarmPool>), CollectionProblem> {
    let (key, Json(body), service) = match operator_keyed(
        caller.require(Capability::ConfigurePlatform),
        idempotency_key(&headers).and_then(|key| {
            crate::require_idempotency_key(key).map_err(|_| CollectionProblem::InvalidRequest)
        }),
        body,
        state.warm_pools.as_ref(),
    ) {
        Ok(inputs) => inputs,
        Err(OperatorKeyedError::Authority(error)) => return Err(error.into()),
        Err(OperatorKeyedError::Key(error)) => return Err(error),
        Err(OperatorKeyedError::Body(_)) => return Err(CollectionProblem::InvalidRequest),
        Err(OperatorKeyedError::Unavailable) => return Err(CollectionProblem::Unavailable),
    };
    let outcome = service.configure_outcome(&caller, key, body).await?;
    Ok((
        outcome.status.status_code(),
        Json(ConfiguredWarmPool {
            pool: outcome.pool,
            disabled_pool: outcome.disabled_pool,
        }),
    ))
}

#[utoipa::path(put, path = "/api/v1/admin/warm-pools/{id}", tag = "administration",
    params(("id" = String, Path), ("Idempotency-Key" = Option<String>, Header)),
    request_body = ResizeWarmPoolBody,
    responses((status = 200, body = WarmPoolView), (status = 202, body = WarmPoolView),
        (status = 409, body = crate::rest::ProblemDocument),
        (status = 410, body = crate::rest::ProblemDocument),
        (status = 422, body = crate::rest::ProblemDocument)))]
// formal: core — Apply capability, original key and body, and service precedence before dispatching the warm-pool resize command. | operator_rules::operator_keyed
pub(crate) async fn resize(
    State(state): State<Arc<AdminState>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Result<Json<ResizeWarmPoolBody>, axum::extract::rejection::JsonRejection>,
) -> Result<(StatusCode, Json<WarmPoolView>), CollectionProblem> {
    let (key, Json(body), service) = match operator_keyed(
        caller.require(Capability::ConfigurePlatform),
        idempotency_key(&headers),
        body,
        state.warm_pools.as_ref(),
    ) {
        Ok(inputs) => inputs,
        Err(OperatorKeyedError::Authority(error)) => return Err(error.into()),
        Err(OperatorKeyedError::Key(error)) => return Err(error),
        Err(OperatorKeyedError::Body(_)) => return Err(CollectionProblem::InvalidRequest),
        Err(OperatorKeyedError::Unavailable) => return Err(CollectionProblem::Unavailable),
    };
    let outcome = service.resize_outcome(&caller, key, &id, body).await?;
    Ok((outcome.status.status_code(), Json(outcome.pool)))
}

#[utoipa::path(post, path = "/api/v1/admin/warm-pools/{id}/reconcile", tag = "administration",
    params(("id" = String, Path), ("Idempotency-Key" = Option<String>, Header)),
    request_body = ReconcileWarmPoolBody,
    responses((status = 200, body = WarmPoolView), (status = 202, body = WarmPoolView),
        (status = 409, body = crate::rest::ProblemDocument),
        (status = 410, body = crate::rest::ProblemDocument),
        (status = 422, body = crate::rest::ProblemDocument)))]
// formal: core — Apply capability, original key and body, and service precedence before dispatching the warm-pool reconcile command. | operator_rules::operator_keyed
pub(crate) async fn reconcile(
    State(state): State<Arc<AdminState>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Result<Json<ReconcileWarmPoolBody>, axum::extract::rejection::JsonRejection>,
) -> Result<(StatusCode, Json<WarmPoolView>), CollectionProblem> {
    let (key, Json(body), service) = match operator_keyed(
        caller.require(Capability::ConfigurePlatform),
        idempotency_key(&headers),
        body,
        state.warm_pools.as_ref(),
    ) {
        Ok(inputs) => inputs,
        Err(OperatorKeyedError::Authority(error)) => return Err(error.into()),
        Err(OperatorKeyedError::Key(error)) => return Err(error),
        Err(OperatorKeyedError::Body(_)) => return Err(CollectionProblem::InvalidRequest),
        Err(OperatorKeyedError::Unavailable) => return Err(CollectionProblem::Unavailable),
    };
    let outcome = service.reconcile_outcome(&caller, key, &id, body).await?;
    Ok((outcome.status.status_code(), Json(outcome.pool)))
}
