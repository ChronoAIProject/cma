//! REST projection of capability-gated runtime settings and durable receipts.

use std::{sync::Arc, time::Instant};

use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection, QueryRejection},
        DefaultBodyLimit, Path, Query, Request, State,
    },
    http::{header, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
    Extension, Json, Router,
};
use cma_runtime_policy::{Projection, Revision};
use layer2_core::{
    resource_access::{CallerContext, CredentialSource},
    runtime_switches::{ChangeCommand, ChangeId, RuntimeSwitchService, SwitchFailure},
    Authorization, Caller, Capability,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    admin_access_rules::{
        runtime_switch_caller, runtime_switch_reader, switch_oversize, switch_receipt_id,
        RuntimeSwitchSource,
    },
    operator_rules::{operator_body, OperatorBodyError},
    rest::{problem_document, problem_response},
    AuthenticatedCaller,
};

mod contract;
pub(in crate::rest) use contract::document;
use contract::{ReceiptView, SettingsView};

pub const SETTINGS_PATH: &str = "/api/v1/admin/settings/runtime-switches";
pub const PROJECTION_PATH: &str = "/api/v1/cmaeg/platform-runtime-switches";
pub const READ_PERMISSION: &str = "platform-runtime:read";

pub fn matches_path(path: &str) -> bool {
    path == PROJECTION_PATH
        || path == SETTINGS_PATH
        || path
            .strip_prefix(SETTINGS_PATH)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

#[derive(Clone)]
pub struct VerifiedRuntimeSwitchReader(());

impl VerifiedRuntimeSwitchReader {
    pub fn new() -> Self {
        Self(())
    }
}

impl Default for VerifiedRuntimeSwitchReader {
    fn default() -> Self {
        Self::new()
    }
}

pub fn router(service: Arc<RuntimeSwitchService>) -> Router {
    Router::new()
        .route(SETTINGS_PATH, get(read).patch(change))
        .route(
            "/api/v1/admin/settings/runtime-switches/changes",
            get(history),
        )
        .route(
            "/api/v1/admin/settings/runtime-switches/changes/{operation_id}",
            get(receipt),
        )
        .route(PROJECTION_PATH, get(projection))
        .layer(DefaultBodyLimit::max(4 * 1024))
        .layer(middleware::from_fn(no_store))
        .with_state(service)
}

pub fn private_response(response: &mut Response) {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
}

async fn no_store(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    private_response(&mut response);
    response
}

// formal: core — Require the same exact subject and capabilities from a retained or independent credential. | admin_access_rules::runtime_switch_caller
fn operator(
    AuthenticatedCaller(caller): AuthenticatedCaller,
    context: Option<Extension<CallerContext>>,
) -> Result<Caller, ApiFailure> {
    let context = context.as_ref().map(|Extension(context)| context);
    let context_grants = context.map(|context| grants(&context.caller.authorization));
    let observed = context
        .zip(context_grants.as_deref())
        .map(|(context, grants)| {
            let source = match context.credential_source {
                CredentialSource::Retained => RuntimeSwitchSource::Retained,
                CredentialSource::Independent { .. } => RuntimeSwitchSource::Independent,
                CredentialSource::Delegated { .. } => RuntimeSwitchSource::Delegated,
                CredentialSource::Binding => RuntimeSwitchSource::Binding,
                CredentialSource::IdentityProxy { .. } => RuntimeSwitchSource::IdentityProxy,
                CredentialSource::RequestBoundRead { .. } => RuntimeSwitchSource::RequestBoundRead,
            };
            (context.caller.subject.as_str(), grants, source)
        });
    if runtime_switch_caller(
        caller.subject.as_str(),
        &grants(&caller.authorization),
        observed,
    ) {
        Ok(caller)
    } else {
        Err(SwitchFailure::Forbidden.into())
    }
}

// formal: no decision — Project every capability into its variant discriminant in set order.
fn grants(authorization: &Authorization) -> Vec<u8> {
    authorization
        .iter()
        .map(|capability| capability as u8)
        .collect()
}

#[utoipa::path(get, path = "/api/v1/admin/settings/runtime-switches", tag = "administration",
    responses((status = 200, body = SettingsView), (status = 401), (status = 403), (status = 503)))]
// formal: core — Bind the exact trusted caller before accessing operator switch state. | admin_access_rules::runtime_switch_caller
async fn read(
    State(service): State<Arc<RuntimeSwitchService>>,
    caller: AuthenticatedCaller,
    context: Option<Extension<CallerContext>>,
) -> Result<Json<SettingsView>, ApiFailure> {
    let status = service.read(&operator(caller, context)?).await?;
    Ok(Json(status.into()))
}

#[utoipa::path(patch, path = "/api/v1/admin/settings/runtime-switches", tag = "administration",
    request_body = contract::ChangeRequest,
    responses((status = 200, body = ReceiptView), (status = 401), (status = 403), (status = 409), (status = 413), (status = 422), (status = 503)))]
// formal: core — Apply the context and capability before classifying the observed JSON refusal. | admin_access_rules::switch_oversize
async fn change(
    State(service): State<Arc<RuntimeSwitchService>>,
    caller: AuthenticatedCaller,
    context: Option<Extension<CallerContext>>,
    body: Result<Json<ChangeCommand>, JsonRejection>,
) -> Result<Json<ReceiptView>, ApiFailure> {
    let caller = operator(caller, context)?;
    let Json(command) = match operator_body(caller.require(Capability::ConfigurePlatform), body) {
        Ok(command) => command,
        Err(OperatorBodyError::Authority(_)) => return Err(SwitchFailure::Forbidden.into()),
        Err(OperatorBodyError::Body(error)) => {
            return Err(if switch_oversize(error.status().as_u16()) {
                ApiFailure::Oversize
            } else {
                SwitchFailure::InvalidChange.into()
            })
        }
    };
    let receipt = service.change(&caller, command).await?;
    Ok(Json(ReceiptView::new(
        receipt,
        caller.authorization.allows(Capability::ReadActivityLog),
    )))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EpochQuery {
    epoch: Uuid,
}

#[utoipa::path(get, path = "/api/v1/admin/settings/runtime-switches/changes/{operation_id}", tag = "administration",
    params(("operation_id" = String, Path), ("epoch" = String, Query)),
    responses((status = 200, body = ReceiptView), (status = 401), (status = 403), (status = 404, description = "No confirmed receipt is visible yet"), (status = 422), (status = 503)))]
// formal: core — Bind the trusted caller and retain the exact operation and epoch from the decoded request. | admin_access_rules::switch_receipt_id
async fn receipt(
    State(service): State<Arc<RuntimeSwitchService>>,
    caller: AuthenticatedCaller,
    context: Option<Extension<CallerContext>>,
    operation: Result<Path<Uuid>, PathRejection>,
    epoch: Result<Query<EpochQuery>, QueryRejection>,
) -> Result<Json<ReceiptView>, ApiFailure> {
    let caller = operator(caller, context)?;
    let (Path(operation_id), Query(EpochQuery { epoch })) =
        switch_receipt_id(operation, epoch).ok_or(SwitchFailure::InvalidChange)?;
    let id = ChangeId {
        epoch,
        operation_id,
    };
    let receipt = service
        .receipt(&caller, id)
        .await?
        .ok_or(ApiFailure::Missing(id))?;
    Ok(Json(ReceiptView::new(
        receipt,
        caller.authorization.allows(Capability::ReadActivityLog),
    )))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryQuery {
    epoch: Uuid,
    after_revision: Option<Revision>,
    limit: Option<u32>,
}

#[utoipa::path(get, path = "/api/v1/admin/settings/runtime-switches/changes", tag = "administration",
    params(("epoch" = String, Query), ("after_revision" = Option<String>, Query), ("limit" = Option<u32>, Query)),
    responses((status = 200, body = [ReceiptView]), (status = 401), (status = 403), (status = 422), (status = 503)))]
// formal: core — Bind the trusted caller before admitting the exact history query. | admin_access_rules::runtime_switch_caller
async fn history(
    State(service): State<Arc<RuntimeSwitchService>>,
    caller: AuthenticatedCaller,
    context: Option<Extension<CallerContext>>,
    query: Result<Query<HistoryQuery>, QueryRejection>,
) -> Result<Json<Vec<ReceiptView>>, ApiFailure> {
    let caller = operator(caller, context)?;
    let Query(query) = query.map_err(|_| SwitchFailure::InvalidChange)?;
    let rows = service
        .history(
            &caller,
            query.epoch,
            crate::page_limit(query.after_revision, Revision::ZERO),
            crate::page_limit(query.limit, 50),
        )
        .await?;
    Ok(Json(
        rows.into_iter()
            .map(|row| ReceiptView::new(row, true))
            .collect(),
    ))
}

#[utoipa::path(get, path = "/api/v1/cmaeg/platform-runtime-switches", tag = "runtime settings",
    description = "Requires a bearer token for the bound Event Gateway service with the configured audience and current platform-runtime:read permission.",
    responses((status = 200, body = contract::GatewayProjection), (status = 401), (status = 403), (status = 503)))]
// formal: core — Expose the gateway projection only with a verified gateway reader. | admin_access_rules::runtime_switch_reader
async fn projection(
    State(service): State<Arc<RuntimeSwitchService>>,
    reader: Option<Extension<VerifiedRuntimeSwitchReader>>,
) -> Result<Json<Projection>, ApiFailure> {
    if !runtime_switch_reader(reader) {
        return Err(ApiFailure::Unauthenticated);
    }
    Ok(Json(service.event_gateway_projection(Instant::now())?))
}

enum ApiFailure {
    Domain(SwitchFailure),
    Missing(ChangeId),
    Oversize,
    Unauthenticated,
}

impl From<SwitchFailure> for ApiFailure {
    fn from(value: SwitchFailure) -> Self {
        Self::Domain(value)
    }
}

impl IntoResponse for ApiFailure {
    fn into_response(self) -> Response {
        use StatusCode as Status;
        let (status, code, detail, id) = match self {
            Self::Unauthenticated => (
                Status::UNAUTHORIZED,
                "runtime_switch_auth_required",
                "Gateway service authentication is required.",
                None,
            ),
            Self::Oversize => (
                Status::PAYLOAD_TOO_LARGE,
                "runtime_switch_request_too_large",
                "The request exceeds 4096 bytes.",
                None,
            ),
            Self::Missing(id) => (
                Status::NOT_FOUND,
                "runtime_switch_receipt_unconfirmed",
                "No confirmed receipt is visible for this operation.",
                Some(id),
            ),
            Self::Domain(error) => {
                let (status, code, id) = match error {
                    SwitchFailure::Forbidden => {
                        (Status::FORBIDDEN, "runtime_switch_forbidden", None)
                    }
                    SwitchFailure::InvalidChange => (
                        Status::UNPROCESSABLE_ENTITY,
                        "runtime_switch_invalid_change",
                        None,
                    ),
                    SwitchFailure::WritesDisabled => (
                        Status::SERVICE_UNAVAILABLE,
                        "runtime_switch_writes_disabled",
                        None,
                    ),
                    SwitchFailure::Uninitialized => (
                        Status::SERVICE_UNAVAILABLE,
                        "runtime_switch_uninitialized",
                        None,
                    ),
                    SwitchFailure::Malformed => (
                        Status::SERVICE_UNAVAILABLE,
                        "runtime_switch_incompatible",
                        None,
                    ),
                    SwitchFailure::Unavailable => (
                        Status::SERVICE_UNAVAILABLE,
                        "runtime_switch_unavailable",
                        None,
                    ),
                    SwitchFailure::VersionConflict => {
                        (Status::CONFLICT, "runtime_switch_version_conflict", None)
                    }
                    SwitchFailure::OperationConflict => {
                        (Status::CONFLICT, "runtime_switch_operation_conflict", None)
                    }
                    SwitchFailure::Unknown(id) => (
                        Status::SERVICE_UNAVAILABLE,
                        "runtime_switch_outcome_unknown",
                        Some(id),
                    ),
                };
                return respond(status, code, &error.to_string(), id);
            }
        };
        respond(status, code, detail, id)
    }
}

fn respond(status: StatusCode, code: &str, detail: &str, id: Option<ChangeId>) -> Response {
    let mut problem = problem_document(status, &code.replace('_', "-"), detail, code);
    if let Some(id) = id {
        problem["operation_id"] = serde_json::json!(id.operation_id);
        problem["epoch"] = serde_json::json!(id.epoch);
    }
    problem_response(status, problem)
}

#[cfg(test)]
pub(in crate::rest) mod tests;
