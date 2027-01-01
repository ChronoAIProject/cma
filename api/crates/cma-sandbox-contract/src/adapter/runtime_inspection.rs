//! Default combined inspection for adapters without a native combined call.
use super::{AdapterError, InspectionAdmission, Result, RuntimeAdoptionRequest, RuntimeInspection, SandboxAdapter, SandboxAdapterTypes};

use super::default_rules::{inspection_route, InspectionRoute};

// formal: core — Observe exact adoption before reading the optional process status. | Asynchronous provider observation | Propagate the original errors and use the verified identity and status choice before a second provider read. | adapter::default_rules::inspection_route
pub(super) async fn inspect<F: SandboxAdapterTypes, A: SandboxAdapter<F> + ?Sized>(
    adapter: &A,
    request: &RuntimeAdoptionRequest<F>,
) -> Result<Option<RuntimeInspection>> {
    let Some(observation) = adapter.adopt_runtime(request).await? else {
        return Ok(None);
    };
    let status = match inspection_route(
        &request.handle.0,
        (&request.spec.sandbox_id, request.generation),
        &observation.handle.0,
        (&observation.sandbox_id, observation.generation),
        observation.lifecycle.state.as_bytes(),
        request.spec.home_volume.is_some(),
    ) {
        InspectionRoute::Refuse => {
            return Err(AdapterError::Rejected(
                "provider did not adopt the exact bound runtime".into(),
            ));
        }
        InspectionRoute::Observation => None,
        InspectionRoute::ReadStatus => Some(adapter.runtime_status(&request.handle).await?),
    };
    Ok(Some(RuntimeInspection {
        observation,
        status,
    }))
}

/// Wait for independent read admission, then inspect through the adapter.
// formal: blocked — Wait for the exact inspection release before reading the provider. | Tokio watch admission and provider inspection | Propagate a dropped release before making any provider call. | adapter_defaults::inspection_refuses_before_consulting_status
pub(super) async fn inspect_after<F: SandboxAdapterTypes, A: SandboxAdapter<F> + ?Sized>(
    adapter: &A,
    request: &RuntimeAdoptionRequest<F>,
    admission: &InspectionAdmission,
) -> Result<Option<RuntimeInspection>> {
    admission.wait().await?;
    adapter.inspect_runtime(request).await
}
