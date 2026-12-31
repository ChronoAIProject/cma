use std::{collections::BTreeSet, sync::Arc, time::Duration};

use axum::{
    extract::State,
    http::{header, StatusCode},
    response::{IntoResponse, Response},
};
use layer2_core::binding_diagnostics::{
    AdapterFailureClass, BindingDiagnosticsError, BindingHold, BindingHoldOverview, HoldPhase,
    HoldReason,
};
use serde::Serialize;
use utoipa::ToSchema;

use super::AdminState;
use crate::{
    admin_permission_rules::{
        binding_name_allowed, binding_observation, binding_size_allowed,
        operator_observation_source, BindingFailure, BindingObservation, OperatorObservationSource,
    },
    AuthenticatedCaller,
};

#[derive(Serialize, ToSchema)]
pub struct BindingHoldView {
    sandbox_id: String,
    owner: String,
    owner_name: Option<String>,
    #[schema(value_type = String)]
    reason: HoldReason,
    #[schema(value_type = String)]
    phase: HoldPhase,
    first_held_at: String,
    attempts: u32,
    retry_not_before: Option<String>,
    #[schema(value_type = Option<String>)]
    adapter_error_class: Option<AdapterFailureClass>,
}

#[derive(Serialize, ToSchema)]
pub struct BindingHoldSampleView {
    observed_at: String,
    truncated: bool,
    holds: Vec<BindingHoldView>,
}

#[derive(Serialize, ToSchema)]
pub struct BindingHoldReportView {
    reporter: String,
    sample: BindingHoldSampleView,
}

/// Registered processes are an observation boundary, not a deployment census.
#[derive(Serialize, ToSchema)]
pub struct BindingHoldOverviewView {
    observed_at: String,
    observed_sandboxes: usize,
    registered_reporters: usize,
    unavailable_reporters: usize,
    truncated: bool,
    reports: Vec<BindingHoldReportView>,
}

#[utoipa::path(get, path = "/api/v1/admin/runtime-binding-holds", tag = "administration",
    responses((status = 200, body = BindingHoldOverviewView),
              (status = 403, body = crate::rest::ProblemDocument),
              (status = 404, description = "Diagnostics are disabled"),
              (status = 503, body = crate::rest::ProblemDocument)))]
// formal: core — Preserve bounded, authorized observation bytes and map source refusal before publishing the private response. | admin_permission_rules::binding_observation
pub(crate) async fn read(
    State(state): State<Arc<AdminState>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
) -> Response {
    let service = match operator_observation_source(state.binding_diagnostics.as_ref()) {
        OperatorObservationSource::Available(service) => service,
        OperatorObservationSource::Unavailable => return StatusCode::NOT_FOUND.into_response(),
    };
    let result = tokio::time::timeout(Duration::from_secs(7), async {
        let value = service.read(&caller).await?;
        let owners: Vec<_> = value
            .reports
            .iter()
            .flat_map(|report| report.sample.holds.iter().map(|hold| hold.owner.clone()))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .take(200)
            .collect();
        let names = tokio::time::timeout(
            Duration::from_secs(1),
            super::super::public_names::resolve(&state.users, &owners),
        )
        .await
        .unwrap_or_default();
        let bytes = serde_json::to_vec(&view(value, &names))
            .map_err(|_| BindingDiagnosticsError::Unavailable)?;
        if !binding_size_allowed(bytes.len()) {
            return Err(BindingDiagnosticsError::Unavailable);
        }
        Ok::<_, BindingDiagnosticsError>(bytes)
    })
    .await;
    let observed = result.map(|value| {
        value.map_err(|error| match error {
            BindingDiagnosticsError::Forbidden => BindingFailure::Forbidden,
            BindingDiagnosticsError::Unavailable => BindingFailure::Unavailable,
        })
    });
    let mut response = match binding_observation(observed) {
        BindingObservation::Completed(bytes) => {
            ([(header::CONTENT_TYPE, "application/json")], bytes).into_response()
        }
        BindingObservation::Forbidden => super::NotAnOperator.into_response(),
        BindingObservation::Unavailable => super::super::problem_response(
            StatusCode::SERVICE_UNAVAILABLE,
            super::super::problem_document(
                StatusCode::SERVICE_UNAVAILABLE,
                "binding-observation-unavailable",
                "Runtime binding observations could not be read.",
                "binding_observation_unavailable",
            ),
        ),
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "private, no-store".parse().unwrap());
    response
}

// formal: core — Preserve the original reports and apply the checked public name projection for each hold. | admin_permission_rules::binding_name_allowed
fn view(
    value: BindingHoldOverview,
    names: &std::collections::BTreeMap<String, String>,
) -> BindingHoldOverviewView {
    BindingHoldOverviewView {
        observed_at: value.observed_at,
        observed_sandboxes: value.observed_sandboxes,
        registered_reporters: value.registered_reporters,
        unavailable_reporters: value.unavailable_reporters,
        truncated: value.truncated,
        reports: value
            .reports
            .into_iter()
            .map(|report| BindingHoldReportView {
                reporter: report.reporter,
                sample: BindingHoldSampleView {
                    observed_at: report.sample.observed_at,
                    truncated: report.sample.truncated,
                    holds: report
                        .sample
                        .holds
                        .into_iter()
                        .map(|hold| hold_view(hold, names))
                        .collect(),
                },
            })
            .collect(),
    }
}

// formal: core — Apply the exact bounded public name filter to the name observed for the original owner. | admin_permission_rules::binding_name_allowed
fn hold_view(
    hold: BindingHold,
    names: &std::collections::BTreeMap<String, String>,
) -> BindingHoldView {
    BindingHoldView {
        owner_name: names
            .get(hold.owner.as_str())
            .filter(|name| binding_name_allowed(name))
            .cloned(),
        sandbox_id: hold.sandbox_id.0,
        owner: hold.owner.0,
        reason: hold.reason,
        phase: hold.phase,
        first_held_at: hold.first_held_at,
        attempts: hold.attempts,
        retry_not_before: hold.retry_not_before,
        adapter_error_class: hold.adapter_error_class,
    }
}
