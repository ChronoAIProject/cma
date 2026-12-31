//! Inspect the provider against the original retained Sandbox binding.

use std::future::Future;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use layer2_core::sandbox::{Sandbox, SandboxStoreError};
use layer3_adapter::{
    binding_diagnostics::{adapter_outcome, measure, Outcome, Stage},
    AdapterError, RuntimeAdoptionRequest, RuntimeHandle, RuntimeInspection, SandboxAdapter,
};
use sha2::{Digest, Sha256};

use crate::{reconciliation_binding_holds::BindingHolds, runtime_mapping::sandbox_spec};

use super::reconciliation_startup_binding_rules::{
    startup_inspection_generation, startup_inspection_matches,
};

/// Inspect the exact retained binding. Placement and a provider observation
/// are independent evidence. Publication must recheck both.
// formal: blocked — Await provider inspection and the durable refusal port. Exact generation and returned identity use startup_inspection_generation and startup_inspection_matches. | reconciliation_loss::retained_inspection_uses_the_admitted_request_and_refuses_the_foreign_image
pub async fn inspect_retained_binding<F: Future<Output = SandboxStoreError>>(
    adapter: &dyn SandboxAdapter,
    holds: &BindingHolds,
    sandbox: &Sandbox,
    deployment: &str,
    generation: u64,
    binding_error: impl FnOnce(AdapterError) -> F,
) -> Result<Option<RuntimeInspection>, SandboxStoreError> {
    let Some(binding) = sandbox
        .runtime
        .as_ref()
        .filter(|binding| startup_inspection_generation(binding.provision_generation, generation))
    else {
        return Ok(None);
    };
    let request = RuntimeAdoptionRequest::new(
        generation,
        RuntimeHandle::new(binding.runtime_id.clone()),
        sandbox_spec(sandbox, deployment)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
    )
    .with_expected_image(&binding.runtime_version);
    let observed = measure(
        Stage::Adoption,
        adapter.inspect_runtime(&request),
        |result| match result {
            Ok(None) => Outcome::Absent,
            result => adapter_outcome(result),
        },
    )
    .await;
    let inspection = match observed {
        Ok(Some(inspection)) => inspection,
        Ok(None) => return Ok(None),
        Err(error) => return Err(binding_error(error).await),
    };
    let observed = &inspection.observation;
    holds.observe_inventory(sandbox, std::slice::from_ref(observed));
    let expected_image = URL_SAFE_NO_PAD.encode(Sha256::digest(binding.runtime_version.as_bytes()));
    if !startup_inspection_matches(
        (
            sandbox.id.as_str(),
            request.handle.as_str(),
            generation,
            &expected_image,
        ),
        (
            observed.sandbox_id.as_str(),
            observed.handle.as_str(),
            observed.generation,
            &observed.image_sha256,
        ),
        observed.lifecycle.is_running(),
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(Some(inspection))
}
