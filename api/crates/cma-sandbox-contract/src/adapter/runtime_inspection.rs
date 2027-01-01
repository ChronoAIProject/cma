//! Default combined inspection for adapters without a native combined call.
use super::{AdapterError, InspectionAdmission, Result, RuntimeAdoptionRequest, RuntimeInspection, SandboxAdapter, SandboxAdapterTypes};

pub(super) async fn inspect<F: SandboxAdapterTypes, A: SandboxAdapter<F> + ?Sized>(
    adapter: &A,
    request: &RuntimeAdoptionRequest<F>,
) -> Result<Option<RuntimeInspection>> {
    let Some(observation) = adapter.adopt_runtime(request).await? else {
        return Ok(None);
    };
    if observation.handle != request.handle
        || observation.sandbox_id != request.spec.sandbox_id
        || observation.generation != request.generation
        || !observation.lifecycle.is_running()
    {
        return Err(AdapterError::Rejected(
            "provider did not adopt the exact bound runtime".into(),
        ));
    }
    let status = if request.spec.home_volume.is_some() {
        Some(adapter.runtime_status(&request.handle).await?)
    } else {
        None
    };
    Ok(Some(RuntimeInspection {
        observation,
        status,
    }))
}

/// Wait for independent read admission, then inspect through the adapter.
pub(super) async fn inspect_after<F: SandboxAdapterTypes, A: SandboxAdapter<F> + ?Sized>(
    adapter: &A,
    request: &RuntimeAdoptionRequest<F>,
    admission: &InspectionAdmission,
) -> Result<Option<RuntimeInspection>> {
    admission.wait().await?;
    adapter.inspect_runtime(request).await
}
